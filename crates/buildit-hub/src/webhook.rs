use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

const HUB_USER_AGENT: &str = concat!("buildit-hub/", env!("CARGO_PKG_VERSION"));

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

fn parse_repo_origin_and_path(repo_url: &str) -> Option<(String, String, String, String)> {
    let parsed = reqwest::Url::parse(repo_url).ok()?;
    let host = parsed.host_str()?;
    let origin = match parsed.port() {
        Some(p) => format!("{}://{host}:{p}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    let clean_path = parsed
        .path()
        .trim_matches('/')
        .trim_end_matches(".git");
    let parts: Vec<&str> = clean_path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        return None;
    }
    let repo = parts[parts.len() - 1].to_string();
    let owner = parts[..parts.len() - 1].join("/");
    Some((origin, host.to_ascii_lowercase(), owner, repo))
}

/// Build the HTTP request spec for writing back a commit/PR status check to
/// GitHub (including GitHub Enterprise), GitLab (including self-hosted), or Gitea.
#[allow(clippy::too_many_arguments)]
pub fn build_commit_status_request(
    provider: &str,
    repo_url: &str,
    api_base_url: Option<&str>,
    commit_sha: &str,
    token: &str,
    succeeded: bool,
    context: &str,
    description: &str,
    target_url: &str,
) -> Option<CommitStatusRequest> {
    let (origin, host, owner, repo) = parse_repo_origin_and_path(repo_url)?;
    let explicit_api = api_base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string());

    match provider {
        "github" => {
            let api_base = explicit_api.unwrap_or_else(|| {
                if host == "github.com" {
                    "https://api.github.com".to_string()
                } else {
                    format!("{origin}/api/v3")
                }
            });
            Some(CommitStatusRequest {
                url: format!("{api_base}/repos/{owner}/{repo}/statuses/{commit_sha}"),
                auth_header_name: "Authorization".into(),
                auth_header_value: format!("Bearer {token}"),
                payload: json!({
                    "state": if succeeded { "success" } else { "failure" },
                    "context": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        "gitlab" => {
            let api_base = explicit_api.unwrap_or_else(|| format!("{origin}/api/v4"));
            let encoded_project = format!("{owner}/{repo}").replace('/', "%2F");
            Some(CommitStatusRequest {
                url: format!("{api_base}/projects/{encoded_project}/statuses/{commit_sha}"),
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
            let api_base = explicit_api.unwrap_or_else(|| format!("{origin}/api/v1"));
            Some(CommitStatusRequest {
                url: format!("{api_base}/repos/{owner}/{repo}/statuses/{commit_sha}"),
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
        HUB_USER_AGENT,
    );
    let resp = client
        .post(&req.url)
        .header("User-Agent", HUB_USER_AGENT)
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
    fn builds_commit_status_requests_for_public_and_self_hosted_vcs() {
        let gh = build_commit_status_request(
            "github",
            "https://github.com/org/pkg.git",
            None,
            "6c312cf",
            "ghp_test",
            true,
            "buildit/alpine-3.24",
            "Build succeeded",
            "https://buildit.example.com/builds/1",
        )
        .unwrap();
        assert_eq!(gh.url, "https://api.github.com/repos/org/pkg/statuses/6c312cf");
        assert_eq!(gh.payload["state"], "success");

        let ghe = build_commit_status_request(
            "github",
            "https://github.corp.example/team/pkg.git",
            None,
            "1122334",
            "ghp_ent",
            true,
            "buildit/rocky-9",
            "OK",
            "https://buildit.example.com/builds/2",
        )
        .unwrap();
        assert_eq!(
            ghe.url,
            "https://github.corp.example/api/v3/repos/team/pkg/statuses/1122334"
        );

        let gl = build_commit_status_request(
            "gitlab",
            "https://gitlab.corp.example/group/sub/pkg.git",
            None,
            "deadbeef",
            "glpat_test",
            false,
            "buildit/fedora-44",
            "Build failed",
            "https://buildit.example.com/builds/3",
        )
        .unwrap();
        assert_eq!(
            gl.url,
            "https://gitlab.corp.example/api/v4/projects/group%2Fsub%2Fpkg/statuses/deadbeef"
        );
        assert_eq!(gl.payload["state"], "failed");

        let gt = build_commit_status_request(
            "gitea",
            "https://git.example.com/team/app.git",
            None,
            "abcdef1",
            "gt_test",
            true,
            "buildit/fedora-44",
            "OK",
            "https://buildit.example.com/builds/4",
        )
        .unwrap();
        assert_eq!(
            gt.url,
            "https://git.example.com/api/v1/repos/team/app/statuses/abcdef1"
        );
    }
}
