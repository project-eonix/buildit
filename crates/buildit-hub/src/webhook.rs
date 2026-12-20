use axum::http::HeaderMap;
use chrono::Utc;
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

/// Check whether `provider` is supported by the webhook receiver.
pub fn is_supported_provider(provider: &str) -> bool {
    matches!(provider, "github" | "gitlab" | "gitea")
}

/// Normalize a Git repository URL for reliable comparison across trailing
/// slashes, optional `.git` suffix, scheme/host casing, and default ports.
pub fn normalize_repo_url(repo_url: &str) -> String {
    let trimmed = repo_url.trim();
    if let Ok(parsed) = reqwest::Url::parse(trimmed)
        && let Some(host) = parsed.host_str()
    {
        let scheme = parsed.scheme().to_ascii_lowercase();
        let host_lc = host.to_ascii_lowercase();
        let port = match (scheme.as_str(), parsed.port()) {
            ("http", Some(80)) | ("https", Some(443)) => None,
            (_, p) => p,
        };
        let path = parsed
            .path()
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .trim_end_matches('/');
        return match port {
            Some(p) => format!("{scheme}://{host_lc}:{p}{path}"),
            None => format!("{scheme}://{host_lc}{path}"),
        };
    }
    trimmed
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .trim_end_matches('/')
        .to_ascii_lowercase()
}

/// Derive a package name from an optional explicit override or the repository URL.
pub fn derive_package_name(repo_url: &str, override_name: Option<&str>) -> String {
    if let Some(explicit) = override_name.map(str::trim).filter(|s| !s.is_empty()) {
        return explicit.to_string();
    }
    normalize_repo_url(repo_url)
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or("pkg")
        .to_string()
}

fn strip_git_ref_prefix(raw: &str) -> &str {
    raw.trim()
        .strip_prefix("refs/heads/")
        .or_else(|| raw.trim().strip_prefix("refs/tags/"))
        .unwrap_or(raw.trim())
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Match a branch/tag ref against a comma-separated list of glob patterns
/// (supports `*` and `?`; empty pattern or `*` matches every non-empty ref).
pub fn branch_matches_pattern(pattern: &str, git_ref: &str) -> bool {
    let normalized_ref = strip_git_ref_prefix(git_ref);
    if normalized_ref.is_empty() {
        return false;
    }
    let trimmed = pattern.trim();
    if trimmed.is_empty() {
        return true;
    }
    trimmed
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .any(|pat| {
            let pat_norm = strip_git_ref_prefix(pat);
            pat_norm == "*" || glob_match(pat_norm, normalized_ref)
        })
}

fn is_zero_sha(sha: &str) -> bool {
    !sha.is_empty() && sha.chars().all(|c| c == '0')
}

fn clean_commit_sha(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && !is_zero_sha(s))
        .map(ToString::to_string)
}

fn sanitize_nvr_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '~') {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(|c| c == '_' || c == '.');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn short_sha(commit_sha: Option<&str>) -> Option<String> {
    commit_sha.map(|s| {
        let end = s.len().min(7);
        s[..end].to_ascii_lowercase()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBuildEvent {
    pub event_kind: String,
    pub git_ref: String,
    pub commit_sha: Option<String>,
    pub is_pr: bool,
    pub is_tag: bool,
    pub pr_number: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebhookEvent {
    Ignored { reason: String },
    Build(ParsedBuildEvent),
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn parse_github_or_gitea_event(event_header: Option<&str>, payload: &Value) -> WebhookEvent {
    let inferred = match event_header {
        Some(ev) => ev.to_ascii_lowercase(),
        None => {
            if payload.get("pull_request").is_some() {
                "pull_request".into()
            } else if payload.get("ref").is_some() {
                "push".into()
            } else {
                "unknown".into()
            }
        }
    };

    match inferred.as_str() {
        "ping" => WebhookEvent::Ignored {
            reason: "ping event".into(),
        },
        "push" => {
            if payload.get("deleted").and_then(Value::as_bool) == Some(true) {
                return WebhookEvent::Ignored {
                    reason: "ref deleted".into(),
                };
            }
            let after_raw = payload.get("after").and_then(Value::as_str);
            if after_raw.is_some_and(is_zero_sha) {
                return WebhookEvent::Ignored {
                    reason: "ref deleted (zero sha)".into(),
                };
            }
            let Some(raw_ref) = payload
                .get("ref")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return WebhookEvent::Ignored {
                    reason: "missing ref in push payload".into(),
                };
            };
            let is_tag = raw_ref.starts_with("refs/tags/");
            let git_ref = strip_git_ref_prefix(raw_ref).to_string();
            if git_ref.is_empty() {
                return WebhookEvent::Ignored {
                    reason: "empty ref in push payload".into(),
                };
            }
            let commit_sha = clean_commit_sha(after_raw).or_else(|| {
                clean_commit_sha(
                    payload
                        .get("head_commit")
                        .and_then(|hc| hc.get("id"))
                        .and_then(Value::as_str),
                )
            });
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: if is_tag { "tag" } else { "push" }.into(),
                git_ref,
                commit_sha,
                is_pr: false,
                is_tag,
                pr_number: None,
            })
        }
        "pull_request" => {
            let action = payload
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(
                action.as_str(),
                "opened" | "synchronize" | "synchronized" | "reopened"
            ) {
                return WebhookEvent::Ignored {
                    reason: format!("ignored pull_request action '{action}'"),
                };
            }
            let pr = payload.get("pull_request");
            let git_ref = pr
                .and_then(|p| p.get("head"))
                .and_then(|h| h.get("ref"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(strip_git_ref_prefix)
                .map(ToString::to_string);
            let Some(git_ref) = git_ref else {
                return WebhookEvent::Ignored {
                    reason: "missing pull_request.head.ref".into(),
                };
            };
            let commit_sha = clean_commit_sha(
                pr.and_then(|p| p.get("head"))
                    .and_then(|h| h.get("sha"))
                    .and_then(Value::as_str),
            );
            let pr_number = payload
                .get("number")
                .and_then(Value::as_u64)
                .or_else(|| pr.and_then(|p| p.get("number")).and_then(Value::as_u64));
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "pull_request".into(),
                git_ref,
                commit_sha,
                is_pr: true,
                is_tag: false,
                pr_number,
            })
        }
        other => WebhookEvent::Ignored {
            reason: format!("unsupported event '{other}'"),
        },
    }
}

fn parse_gitlab_event(event_header: Option<&str>, payload: &Value) -> WebhookEvent {
    let header_lc = event_header.map(|s| s.to_ascii_lowercase());
    let obj_kind = payload
        .get("object_kind")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase());

    let inferred = match (header_lc.as_deref(), obj_kind.as_deref()) {
        (Some("push hook"), _) | (_, Some("push")) => "push",
        (Some("tag push hook"), _) | (_, Some("tag_push")) => "tag_push",
        (Some("merge request hook"), _) | (_, Some("merge_request")) => "merge_request",
        (Some("system hook"), _) | (Some("ping"), _) => "ping",
        (Some(h), _) => h,
        (None, Some(k)) => k,
        (None, None) if payload.get("ref").is_some() => "push",
        _ => "unknown",
    };

    match inferred {
        "ping" => WebhookEvent::Ignored {
            reason: "system/ping event".into(),
        },
        "push" | "tag_push" => {
            let after_raw = payload.get("after").and_then(Value::as_str);
            if after_raw.is_some_and(is_zero_sha) {
                return WebhookEvent::Ignored {
                    reason: "ref deleted (zero sha)".into(),
                };
            }
            let Some(raw_ref) = payload
                .get("ref")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return WebhookEvent::Ignored {
                    reason: "missing ref in push payload".into(),
                };
            };
            let is_tag = inferred == "tag_push" || raw_ref.starts_with("refs/tags/");
            let git_ref = strip_git_ref_prefix(raw_ref).to_string();
            if git_ref.is_empty() {
                return WebhookEvent::Ignored {
                    reason: "empty ref in push payload".into(),
                };
            }
            let commit_sha = clean_commit_sha(after_raw)
                .or_else(|| clean_commit_sha(payload.get("checkout_sha").and_then(Value::as_str)));
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: if is_tag { "tag" } else { "push" }.into(),
                git_ref,
                commit_sha,
                is_pr: false,
                is_tag,
                pr_number: None,
            })
        }
        "merge_request" => {
            let attrs = payload.get("object_attributes");
            let state = attrs
                .and_then(|a| a.get("state"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(state.as_str(), "closed" | "merged") {
                return WebhookEvent::Ignored {
                    reason: format!("ignored merge_request state '{state}'"),
                };
            }
            let action = attrs
                .and_then(|a| a.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            if !action.is_empty() && !matches!(action.as_str(), "open" | "reopen" | "update") {
                return WebhookEvent::Ignored {
                    reason: format!("ignored merge_request action '{action}'"),
                };
            }
            let git_ref = attrs
                .and_then(|a| a.get("source_branch"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(strip_git_ref_prefix)
                .map(ToString::to_string);
            let Some(git_ref) = git_ref else {
                return WebhookEvent::Ignored {
                    reason: "missing object_attributes.source_branch".into(),
                };
            };
            let commit_sha = clean_commit_sha(
                attrs
                    .and_then(|a| a.get("last_commit"))
                    .and_then(|lc| lc.get("id"))
                    .and_then(Value::as_str),
            );
            let pr_number = attrs
                .and_then(|a| a.get("iid"))
                .and_then(Value::as_u64);
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "merge_request".into(),
                git_ref,
                commit_sha,
                is_pr: true,
                is_tag: false,
                pr_number,
            })
        }
        other => WebhookEvent::Ignored {
            reason: format!("unsupported event '{other}'"),
        },
    }
}

/// Parse an incoming webhook delivery into either a build trigger or an ignored event.
pub fn parse_webhook_event(provider: &str, headers: &HeaderMap, payload: &Value) -> WebhookEvent {
    match provider {
        "github" => parse_github_or_gitea_event(header_str(headers, "x-github-event"), payload),
        "gitea" => parse_github_or_gitea_event(header_str(headers, "x-gitea-event"), payload),
        "gitlab" => parse_gitlab_event(header_str(headers, "x-gitlab-event"), payload),
        other => WebhookEvent::Ignored {
            reason: format!("unsupported provider '{other}'"),
        },
    }
}

/// Build an initial collision-free NVR from a webhook event before Stage 2
/// artifacts are available to backfill the exact built package NVR.
pub fn format_webhook_nvr(pkg_name: &str, event: &ParsedBuildEvent, is_scratch: bool) -> String {
    let sha = short_sha(event.commit_sha.as_deref())
        .unwrap_or_else(|| Utc::now().format("%Y%m%dT%H%M%SZ").to_string());

    if event.is_tag {
        let raw_ver = event
            .git_ref
            .strip_prefix('v')
            .filter(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .unwrap_or(&event.git_ref);
        let ver = sanitize_nvr_component(raw_ver);
        if is_scratch {
            format!("{pkg_name}-{ver}.scratch.webhook.{sha}")
        } else {
            format!("{pkg_name}-{ver}")
        }
    } else if event.is_pr {
        let pr_label = event
            .pr_number
            .map(|n| format!("pr-{n}"))
            .unwrap_or_else(|| "pr".to_string());
        if is_scratch {
            format!("{pkg_name}-0.0.0-0.{sha}.scratch.{pr_label}")
        } else {
            format!("{pkg_name}-0.0.0-0.{pr_label}.{sha}")
        }
    } else if is_scratch {
        format!("{pkg_name}-0.0.0-0.{sha}.scratch.webhook")
    } else {
        format!("{pkg_name}-0.0.0-0.{sha}")
    }
}

/// Extract a canonical binary package NVR from an RPM or APK filename.
pub fn parse_nvr_from_artifact_filename(filename: &str) -> Option<(String, String)> {
    let base = filename.rsplit('/').next().unwrap_or(filename);
    let lower = base.to_ascii_lowercase();

    if lower.ends_with(".src.rpm")
        || lower.contains("-debuginfo-")
        || lower.contains("-debugsource-")
        || lower.contains("-dbg-")
    {
        return None;
    }

    if lower.ends_with(".rpm") {
        let without_ext = &base[..base.len() - 4];
        let (nvr, _arch) = without_ext.rsplit_once('.')?;
        let (name_ver, _rel) = nvr.rsplit_once('-')?;
        let (name, _ver) = name_ver.rsplit_once('-')?;
        if name.is_empty() {
            return None;
        }
        return Some((name.to_string(), nvr.to_string()));
    }

    if lower.ends_with(".apk") {
        let nvr = &base[..base.len() - 4];
        let (name_ver, _rel) = nvr.rsplit_once('-')?;
        let (name, _ver) = name_ver.rsplit_once('-')?;
        if name.is_empty() {
            return None;
        }
        return Some((name.to_string(), nvr.to_string()));
    }

    None
}

/// Choose the primary NVR from uploaded artifacts to replace an initial
/// webhook placeholder NVR while preserving any `.scratch.<suffix>` marker.
/// For scratch builds, appends the short commit SHA when not already present
/// so repeated builds of the same version remain distinguishable.
pub fn resolve_nvr_from_artifacts(
    package_name: &str,
    current_nvr: &str,
    is_scratch: bool,
    source_commit: Option<&str>,
    artifact_filenames: &[String],
) -> Option<String> {
    let candidates: Vec<(String, String)> = artifact_filenames
        .iter()
        .filter_map(|f| parse_nvr_from_artifact_filename(f))
        .collect();
    let best = candidates
        .iter()
        .find(|(name, _)| name == package_name)
        .or_else(|| candidates.iter().min_by_key(|(name, _)| name.len()))?;

    let resolved = if is_scratch {
        let sha = short_sha(source_commit);
        if let Some((_, suffix)) = current_nvr.split_once(".scratch.") {
            match sha {
                Some(ref s) if !suffix.split('.').any(|part| part == s) => {
                    format!("{}.scratch.{suffix}.{s}", best.1)
                }
                _ => format!("{}.scratch.{suffix}", best.1),
            }
        } else {
            match sha {
                Some(s) => format!("{}.scratch.webhook.{s}", best.1),
                None => format!("{}.scratch.webhook", best.1),
            }
        }
    } else {
        best.1.clone()
    };

    (resolved != current_nvr).then_some(resolved)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommitStatusState {
    Pending,
    Success,
    Failure,
    Canceled,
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
pub fn build_commit_status_request_for_state(
    provider: &str,
    repo_url: &str,
    api_base_url: Option<&str>,
    commit_sha: &str,
    token: &str,
    status: CommitStatusState,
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
            let state_str = match status {
                CommitStatusState::Pending => "pending",
                CommitStatusState::Success => "success",
                CommitStatusState::Failure => "failure",
                CommitStatusState::Canceled => "error",
            };
            Some(CommitStatusRequest {
                url: format!("{api_base}/repos/{owner}/{repo}/statuses/{commit_sha}"),
                auth_header_name: "Authorization".into(),
                auth_header_value: format!("Bearer {token}"),
                payload: json!({
                    "state": state_str,
                    "context": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        "gitlab" => {
            let api_base = explicit_api.unwrap_or_else(|| format!("{origin}/api/v4"));
            let encoded_project = format!("{owner}/{repo}").replace('/', "%2F");
            let state_str = match status {
                CommitStatusState::Pending => "pending",
                CommitStatusState::Success => "success",
                CommitStatusState::Failure => "failed",
                CommitStatusState::Canceled => "canceled",
            };
            Some(CommitStatusRequest {
                url: format!("{api_base}/projects/{encoded_project}/statuses/{commit_sha}"),
                auth_header_name: "PRIVATE-TOKEN".into(),
                auth_header_value: token.to_string(),
                payload: json!({
                    "state": state_str,
                    "name": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        "gitea" => {
            let api_base = explicit_api.unwrap_or_else(|| format!("{origin}/api/v1"));
            let state_str = match status {
                CommitStatusState::Pending => "pending",
                CommitStatusState::Success => "success",
                CommitStatusState::Failure | CommitStatusState::Canceled => "failure",
            };
            Some(CommitStatusRequest {
                url: format!("{api_base}/repos/{owner}/{repo}/statuses/{commit_sha}"),
                auth_header_name: "Authorization".into(),
                auth_header_value: format!("token {token}"),
                payload: json!({
                    "state": state_str,
                    "context": context,
                    "description": description,
                    "target_url": target_url,
                }),
            })
        }
        _ => None,
    }
}

#[allow(dead_code, clippy::too_many_arguments)]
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
    let status = if succeeded {
        CommitStatusState::Success
    } else {
        CommitStatusState::Failure
    };
    build_commit_status_request_for_state(
        provider,
        repo_url,
        api_base_url,
        commit_sha,
        token,
        status,
        context,
        description,
        target_url,
    )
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
        let code = resp.status();
        let body = resp.text().await.unwrap_or_default();
        let snippet = body.trim();
        if snippet.is_empty() {
            return Err(format!("status write-back failed: HTTP {code}"));
        }
        return Err(format!(
            "status write-back failed: HTTP {code}: {}",
            &snippet[..snippet.len().min(200)]
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers_with(k: &'static str, v: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(k, HeaderValue::from_str(v).unwrap());
        h
    }

    #[test]
    fn hmac_sha256_verification_accepts_valid_and_rejects_tampered() {
        let secret = "buildit-secret";
        let body = br#"{"ref":"refs/heads/main"}"#;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));

        assert!(verify_hmac_sha256(secret, body, &sig));
        assert!(!verify_hmac_sha256(
            secret,
            br#"{"ref":"refs/heads/evil"}"#,
            &sig
        ));
        assert!(!verify_hmac_sha256("wrong", body, &sig));
    }

    #[test]
    fn normalizes_repo_urls_and_derives_package_name() {
        assert_eq!(
            normalize_repo_url("https://GitHub.com/Org/Repo.git/"),
            "https://github.com/Org/Repo"
        );
        assert_eq!(
            normalize_repo_url("https://github.com:443/Org/Repo"),
            "https://github.com/Org/Repo"
        );
        assert_eq!(
            derive_package_name("https://github.com/org/my-repo.git", None),
            "my-repo"
        );
        assert_eq!(
            derive_package_name("https://github.com/org/my-repo.git", Some("custom-pkg")),
            "custom-pkg"
        );
    }

    #[test]
    fn matches_branch_patterns() {
        assert!(branch_matches_pattern("*", "main"));
        assert!(branch_matches_pattern("main", "refs/heads/main"));
        assert!(branch_matches_pattern("main,release/*", "release/44"));
        assert!(branch_matches_pattern("v?.?.*", "v1.2.3"));
        assert!(!branch_matches_pattern("main,release/*", "feature/x"));
        assert!(!branch_matches_pattern("main", ""));
    }

    #[test]
    fn parses_github_events() {
        assert_eq!(
            parse_webhook_event("github", &headers_with("x-github-event", "ping"), &json!({})),
            WebhookEvent::Ignored {
                reason: "ping event".into()
            }
        );

        let deleted = parse_webhook_event(
            "github",
            &headers_with("x-github-event", "push"),
            &json!({"ref": "refs/heads/feat", "deleted": true, "after": "0000000000000000000000000000000000000000"}),
        );
        assert!(matches!(deleted, WebhookEvent::Ignored { .. }));

        let push = parse_webhook_event(
            "github",
            &headers_with("x-github-event", "push"),
            &json!({"ref": "refs/heads/main", "after": "abcdef1234567890"}),
        );
        assert_eq!(
            push,
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "push".into(),
                git_ref: "main".into(),
                commit_sha: Some("abcdef1234567890".into()),
                is_pr: false,
                is_tag: false,
                pr_number: None,
            })
        );

        let pr_closed = parse_webhook_event(
            "github",
            &headers_with("x-github-event", "pull_request"),
            &json!({"action": "closed", "number": 7, "pull_request": {"head": {"ref": "feat", "sha": "1234567"}}}),
        );
        assert!(matches!(pr_closed, WebhookEvent::Ignored { .. }));

        let pr_open = parse_webhook_event(
            "github",
            &headers_with("x-github-event", "pull_request"),
            &json!({"action": "opened", "number": 7, "pull_request": {"head": {"ref": "feat", "sha": "1234567890"}}}),
        );
        assert_eq!(
            pr_open,
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "pull_request".into(),
                git_ref: "feat".into(),
                commit_sha: Some("1234567890".into()),
                is_pr: true,
                is_tag: false,
                pr_number: Some(7),
            })
        );
    }

    #[test]
    fn parses_gitlab_events() {
        let mr = parse_webhook_event(
            "gitlab",
            &headers_with("x-gitlab-event", "Merge Request Hook"),
            &json!({
                "object_kind": "merge_request",
                "object_attributes": {
                    "action": "update",
                    "state": "opened",
                    "iid": 42,
                    "source_branch": "mr-branch",
                    "last_commit": {"id": "deadbeef1234"}
                }
            }),
        );
        assert_eq!(
            mr,
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "merge_request".into(),
                git_ref: "mr-branch".into(),
                commit_sha: Some("deadbeef1234".into()),
                is_pr: true,
                is_tag: false,
                pr_number: Some(42),
            })
        );

        let tag = parse_webhook_event(
            "gitlab",
            &headers_with("x-gitlab-event", "Tag Push Hook"),
            &json!({
                "object_kind": "tag_push",
                "ref": "refs/tags/v0.2.0",
                "after": "cafebabe9999"
            }),
        );
        assert_eq!(
            tag,
            WebhookEvent::Build(ParsedBuildEvent {
                event_kind: "tag".into(),
                git_ref: "v0.2.0".into(),
                commit_sha: Some("cafebabe9999".into()),
                is_pr: false,
                is_tag: true,
                pr_number: None,
            })
        );
    }

    #[test]
    fn formats_webhook_nvrs_and_resolves_from_artifacts() {
        let push = ParsedBuildEvent {
            event_kind: "push".into(),
            git_ref: "main".into(),
            commit_sha: Some("6c312cf9999".into()),
            is_pr: false,
            is_tag: false,
            pr_number: None,
        };
        assert_eq!(
            format_webhook_nvr("samplepkg", &push, true),
            "samplepkg-0.0.0-0.6c312cf.scratch.webhook"
        );
        assert_eq!(format_webhook_nvr("samplepkg", &push, false), "samplepkg-0.0.0-0.6c312cf");

        let pr = ParsedBuildEvent {
            event_kind: "pull_request".into(),
            git_ref: "feat".into(),
            commit_sha: Some("abcdef1234".into()),
            is_pr: true,
            is_tag: false,
            pr_number: Some(12),
        };
        assert_eq!(
            format_webhook_nvr("samplepkg", &pr, true),
            "samplepkg-0.0.0-0.abcdef1.scratch.pr-12"
        );

        let tag = ParsedBuildEvent {
            event_kind: "tag".into(),
            git_ref: "v0.1.0".into(),
            commit_sha: Some("abcdef1234".into()),
            is_pr: false,
            is_tag: true,
            pr_number: None,
        };
        assert_eq!(format_webhook_nvr("samplepkg", &tag, false), "samplepkg-0.1.0");
        assert_eq!(
            format_webhook_nvr("samplepkg", &tag, true),
            "samplepkg-0.1.0.scratch.webhook.abcdef1"
        );

        assert_eq!(
            resolve_nvr_from_artifacts(
                "samplepkg",
                "samplepkg-0.0.0-0.6c312cf.scratch.webhook",
                true,
                Some("6c312cf9999"),
                &[
                    "samplepkg-debuginfo-0.1.0-1.fc44.x86_64.rpm".into(),
                    "samplepkg-0.1.0-1.fc44.src.rpm".into(),
                    "samplepkg-0.1.0-1.fc44.x86_64.rpm".into(),
                ],
            ),
            Some("samplepkg-0.1.0-1.fc44.scratch.webhook.6c312cf".into())
        );

        assert_eq!(
            resolve_nvr_from_artifacts(
                "samplepkg",
                "samplepkg-0.0.0-0.6c312cf",
                false,
                Some("6c312cf9999"),
                &["samplepkg-0.1.0-r0.apk".into()],
            ),
            Some("samplepkg-0.1.0-r0".into())
        );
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
            "https://buildit.example.com/#/builds/1",
        )
        .unwrap();
        assert_eq!(gh.url, "https://api.github.com/repos/org/pkg/statuses/6c312cf");
        assert_eq!(gh.payload["state"], "success");

        let gh_pending = build_commit_status_request_for_state(
            "github",
            "https://github.com/org/pkg.git",
            None,
            "6c312cf",
            "ghp_test",
            CommitStatusState::Pending,
            "buildit/alpine-3.24",
            "Queued",
            "https://buildit.example.com/#/builds/1",
        )
        .unwrap();
        assert_eq!(gh_pending.payload["state"], "pending");

        let ghe = build_commit_status_request(
            "github",
            "https://github.corp.example/team/pkg.git",
            None,
            "1122334",
            "ghp_ent",
            true,
            "buildit/rocky-9",
            "OK",
            "https://buildit.example.com/#/builds/2",
        )
        .unwrap();
        assert_eq!(
            ghe.url,
            "https://github.corp.example/api/v3/repos/team/pkg/statuses/1122334"
        );

        let gl = build_commit_status_request_for_state(
            "gitlab",
            "https://gitlab.corp.example/group/sub/pkg.git",
            None,
            "deadbeef",
            "glpat_test",
            CommitStatusState::Canceled,
            "buildit/fedora-44",
            "Canceled",
            "https://buildit.example.com/#/builds/3",
        )
        .unwrap();
        assert_eq!(
            gl.url,
            "https://gitlab.corp.example/api/v4/projects/group%2Fsub%2Fpkg/statuses/deadbeef"
        );
        assert_eq!(gl.payload["state"], "canceled");

        let gt = build_commit_status_request(
            "gitea",
            "https://git.example.com/team/app.git",
            None,
            "abcdef1",
            "gt_test",
            true,
            "buildit/fedora-44",
            "OK",
            "https://buildit.example.com/#/builds/4",
        )
        .unwrap();
        assert_eq!(
            gt.url,
            "https://git.example.com/api/v1/repos/team/app/statuses/abcdef1"
        );
    }
}
