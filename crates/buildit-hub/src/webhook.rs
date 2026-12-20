use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// Verify GitHub (`X-Hub-Signature-256: sha256=...`) or Gitea HMAC-SHA256 webhook signature.
pub fn verify_hmac_sha256(secret: &str, payload: &[u8], signature_header: &str) -> bool {
    let sig_hex = signature_header
        .strip_prefix("sha256=")
        .unwrap_or(signature_header)
        .trim();
    let Ok(provided) = hex::decode(sig_hex) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(payload);
    let expected = mac.finalize().into_bytes();
    expected.as_slice().ct_eq(provided.as_slice()).into()
}

/// Verify GitLab (`X-Gitlab-Token`) shared secret with constant-time comparison.
pub fn verify_shared_token(expected: &str, provided: &str) -> bool {
    expected.as_bytes().ct_eq(provided.as_bytes()).into()
}

#[derive(Debug, Clone)]
pub struct CommitStatusRequest {
    pub url: String,
    pub auth_header_name: String,
    pub auth_header_value: String,
    pub payload: Value,
}

/// Build the HTTP request spec for writing back a commit/PR status check to
/// GitHub, GitLab, or Gitea.
pub fn build_commit_status_request(
    provider: &str,
    repo_url: &str,
    commit_sha: &str,
    token: &str,
    succeeded: bool,
    context: &str,
    description: &str,
    target_url: &str,
) -> Option<CommitStatusRequest> {
    let trimmed = repo_url.trim_end_matches('/').trim_end_matches(".git");
    let parts: Vec<&str> = trimmed.split('/').collect();
    if parts.len() < 2 {
        return None;
    }
    let repo = parts[parts.len() - 1];
    let owner = parts[parts.len() - 2];

    match provider {
        "github" => Some(CommitStatusRequest {
            url: format!("https://api.github.com/repos/{owner}/{repo}/statuses/{commit_sha}"),
            auth_header_name: "Authorization".into(),
            auth_header_value: format!("Bearer {token}"),
            payload: json!({
                "state": if succeeded { "success" } else { "failure" },
                "context": context,
                "description": description,
                "target_url": target_url,
            }),
        }),
        "gitlab" => {
            let encoded_project = format!("{owner}%2F{repo}");
            Some(CommitStatusRequest {
                url: format!(
                    "https://gitlab.com/api/v4/projects/{encoded_project}/statuses/{commit_sha}"
                ),
                auth_header_name: "PRIVATE-TOKEN".into(),
                auth_header_value: token.to_string(),
                payload: json!({
                    "state": if succeeded { "success" } else { "failed" },
                    "name": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        "gitea" => {
            let base = trimmed
                .strip_suffix(&format!("/{owner}/{repo}"))
                .unwrap_or("https://gitea.local");
            Some(CommitStatusRequest {
                url: format!("{base}/api/v1/repos/{owner}/{repo}/statuses/{commit_sha}"),
                auth_header_name: "Authorization".into(),
                auth_header_value: format!("token {token}"),
                payload: json!({
                    "state": if succeeded { "success" } else { "failure" },
                    "context": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        _ => None,
    }
}

/// Send commit/PR status write-back asynchronously.
pub async fn send_commit_status(
    req: CommitStatusRequest,
    proxy: &buildit_core::ProxyConfig,
) -> Result<(), String> {
    let client = crate::state::build_outbound_http_client(
        proxy,
        std::time::Duration::from_secs(15),
        "buildit-hub/0.1.0",
    );
    let resp = client
        .post(&req.url)
        .header("User-Agent", "buildit-hub/0.1.0")
        .header(&req.auth_header_name, &req.auth_header_value)
        .json(&req.payload)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("status write-back failed: HTTP {}", resp.status()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_verification_accepts_valid_and_rejects_tampered() {
        let secret = "buildit-secret";
        let body = br#"{"ref":"refs/heads/main"}"#;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));

        assert!(verify_hmac_sha256(secret, body, &sig));
        assert!(!verify_hmac_sha256(secret, br#"{"ref":"refs/heads/evil"}"#, &sig));
        assert!(!verify_hmac_sha256("wrong", body, &sig));
    }

    #[test]
    fn builds_commit_status_requests_for_github_gitlab_and_gitea() {
        let gh = build_commit_status_request(
            "github",
            "https://git.example.com/org/samplepkg.git",
            "6c312cf",
            "ghp_test",
            true,
            "buildit/alpine-3.24",
            "Build succeeded",
            "http://localhost:8080/builds/1",
        )
        .unwrap();
        assert_eq!(
            gh.url,
            "https://api.github.com/repos/org/samplepkg/statuses/6c312cf"
        );
        assert_eq!(gh.payload["state"], "success");

        let gl = build_commit_status_request(
            "gitlab",
            "https://gitlab.com/org/pkg",
            "deadbeef",
            "glpat_test",
            false,
            "buildit/fedora-44",
            "Build failed",
            "http://localhost:8080/builds/2",
        )
        .unwrap();
        assert!(gl.url.contains("org%2Fpkg/statuses/deadbeef"));
        assert_eq!(gl.payload["state"], "failed");

        let gt = build_commit_status_request(
            "gitea",
            "https://git.example.com/team/app.git",
            "abcdef1",
            "gt_test",
            true,
            "buildit/fedora-44",
            "OK",
            "http://localhost:8080/builds/3",
        )
        .unwrap();
        assert_eq!(
            gt.url,
            "https://git.example.com/api/v1/repos/team/app/statuses/abcdef1"
        );
    }
}
