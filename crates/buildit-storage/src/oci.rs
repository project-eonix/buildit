use reqwest::header::ACCEPT;
use thiserror::Error;
use tracing::debug;

#[derive(Debug, Error)]
pub enum StorageError {
    #[error("http error: {0}")]
    Http(#[from] reqwest::Error),
    #[error("invalid image reference: {0}")]
    InvalidRef(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("storage backend error: {0}")]
    Backend(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedImageRef {
    pub registry: String,
    pub repository: String,
    pub reference: String,
}

/// Parse `<registry>/<repo>:<tag>` or `<registry>/<repo>@sha256:...`.
pub fn parse_image_ref(image_ref: &str) -> Result<ParsedImageRef, StorageError> {
    let (without_ref, reference) = if let Some((l, r)) = image_ref.split_once('@') {
        (l, r.to_string())
    } else if let Some((l, r)) = image_ref.rsplit_once(':') {
        // Guard against port in host without tag (e.g. localhost:5000/foo)
        if r.contains('/') {
            (image_ref, "latest".to_string())
        } else {
            (l, r.to_string())
        }
    } else {
        (image_ref, "latest".to_string())
    };

    let (registry, repository) = without_ref
        .split_once('/')
        .ok_or_else(|| StorageError::InvalidRef(image_ref.to_string()))?;
    if repository.is_empty() {
        return Err(StorageError::InvalidRef(image_ref.to_string()));
    }

    Ok(ParsedImageRef {
        registry: registry.to_string(),
        repository: repository.to_string(),
        reference,
    })
}

/// Lightweight OCI Distribution v2 client used by workers to check whether
/// a base or buildroot image is already cached in the Registry.
#[derive(Clone)]
pub struct OciRegistryClient {
    http: reqwest::Client,
    scheme: String,
}

const MANIFEST_ACCEPT: &str =
    "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
const MANIFEST_LIST_ACCEPT: &str = "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json";

/// Map common distro architecture names to OCI `os/arch` platform hints.
pub fn oci_platform_for_arch(arch: &str) -> Option<&'static str> {
    match arch {
        "x86_64" | "amd64" => Some("linux/amd64"),
        "aarch64" | "arm64" => Some("linux/arm64"),
        "armv7" | "armv7hl" | "armhf" => Some("linux/arm"),
        "riscv64" => Some("linux/riscv64"),
        "ppc64le" => Some("linux/ppc64le"),
        "s390x" => Some("linux/s390x"),
        _ => None,
    }
}

fn parse_platform(platform: Option<&str>) -> Option<(&str, &str)> {
    let raw = platform?.trim();
    let mut parts = raw.split('/');
    let os = parts.next()?.trim();
    let arch = parts.next()?.trim();
    if os.is_empty() || arch.is_empty() {
        return None;
    }
    Some((os, arch))
}

fn sum_manifest_size(val: &serde_json::Value) -> Option<u64> {
    let config_size = val
        .get("config")
        .and_then(|c| c.get("size"))
        .and_then(|s| s.as_u64());
    let layers = val.get("layers").and_then(|l| l.as_array());
    if config_size.is_none() && layers.is_none() {
        return None;
    }
    let layer_sum: u64 = layers
        .into_iter()
        .flatten()
        .filter_map(|l| l.get("size").and_then(|s| s.as_u64()))
        .sum();
    let total = config_size.unwrap_or(0).saturating_add(layer_sum);
    (total > 0).then_some(total)
}

fn is_attestation_entry(entry: &serde_json::Value) -> bool {
    let os = entry
        .get("platform")
        .and_then(|p| p.get("os"))
        .and_then(|v| v.as_str());
    if os == Some("unknown") {
        return true;
    }
    entry
        .get("annotations")
        .and_then(|a| a.get("vnd.docker.reference.type"))
        .and_then(|v| v.as_str())
        == Some("attestation-manifest")
}

fn select_index_digest<'a>(val: &'a serde_json::Value, platform: Option<&str>) -> Option<&'a str> {
    let manifests = val.get("manifests").and_then(|m| m.as_array())?;
    let candidates: Vec<&serde_json::Value> = manifests
        .iter()
        .filter(|e| !is_attestation_entry(e))
        .collect();
    if let Some((want_os, want_arch)) = parse_platform(platform)
        && let Some(matched) = candidates.iter().find(|e| {
            let p = e.get("platform");
            p.and_then(|p| p.get("os")).and_then(|v| v.as_str()) == Some(want_os)
                && p.and_then(|p| p.get("architecture"))
                    .and_then(|v| v.as_str())
                    == Some(want_arch)
        })
    {
        return matched.get("digest").and_then(|d| d.as_str());
    }
    candidates
        .first()
        .and_then(|e| e.get("digest"))
        .and_then(|d| d.as_str())
}

impl OciRegistryClient {
    pub fn new(insecure_http: bool) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .danger_accept_invalid_certs(insecure_http)
                .build()
                .unwrap_or_default(),
            scheme: if insecure_http { "http" } else { "https" }.into(),
        }
    }

    fn schemes_for_registry(&self, registry: &str) -> &'static [&'static str] {
        if self.scheme == "http" {
            // Try HTTP first for local/port-based registries, HTTPS first for domain registries.
            if registry.contains(':') || registry.starts_with("127.") || registry == "localhost" {
                &["http", "https"]
            } else {
                &["https", "http"]
            }
        } else {
            &["https"]
        }
    }

    /// HEAD manifest check returning `Some(digest)` on cache hit, `None` on miss.
    pub async fn head_manifest(&self, image_ref: &str) -> Result<Option<String>, StorageError> {
        let parsed = parse_image_ref(image_ref)?;
        let schemes = self.schemes_for_registry(&parsed.registry);

        let mut last_err = None;
        for scheme in schemes {
            let url = format!(
                "{scheme}://{}/v2/{}/manifests/{}",
                parsed.registry, parsed.repository, parsed.reference
            );
            debug!(url = %url, "probing OCI registry cache");
            match self
                .http
                .head(&url)
                .header(ACCEPT, MANIFEST_ACCEPT)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let digest = resp
                        .headers()
                        .get("docker-content-digest")
                        .and_then(|v| v.to_str().ok())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "present".into());
                    return Ok(Some(digest));
                }
                Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => return Ok(None),
                Ok(_) => continue,
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        if let Some(e) = last_err {
            return Err(StorageError::Http(e));
        }
        Ok(None)
    }

    /// GET manifest JSON and sum `config.size` + `layers[].size` (compressed OCI size).
    ///
    /// Handles OCI image indexes / Docker manifest lists by skipping attestation
    /// entries and resolving the matching platform manifest (or first non-attestation
    /// entry) in a single follow-up GET.
    pub async fn manifest_size_bytes(
        &self,
        image_ref: &str,
        platform: Option<&str>,
    ) -> Result<Option<u64>, StorageError> {
        let parsed = parse_image_ref(image_ref)?;
        let schemes = self.schemes_for_registry(&parsed.registry);

        let mut last_err = None;
        for scheme in schemes {
            let url = format!(
                "{scheme}://{}/v2/{}/manifests/{}",
                parsed.registry, parsed.repository, parsed.reference
            );
            debug!(url = %url, "fetching OCI manifest size");
            match self
                .http
                .get(&url)
                .header(ACCEPT, MANIFEST_LIST_ACCEPT)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {
                    let val: serde_json::Value = resp.json().await?;
                    if let Some(sz) = sum_manifest_size(&val) {
                        return Ok(Some(sz));
                    }
                    let Some(digest) = select_index_digest(&val, platform) else {
                        return Ok(None);
                    };
                    let child_url = format!(
                        "{scheme}://{}/v2/{}/manifests/{}",
                        parsed.registry, parsed.repository, digest
                    );
                    let child_resp = self
                        .http
                        .get(&child_url)
                        .header(ACCEPT, MANIFEST_ACCEPT)
                        .send()
                        .await?;
                    if !child_resp.status().is_success() {
                        return Ok(None);
                    }
                    let child_val: serde_json::Value = child_resp.json().await?;
                    return Ok(sum_manifest_size(&child_val));
                }
                Ok(resp) if resp.status() == reqwest::StatusCode::NOT_FOUND => return Ok(None),
                Ok(_) => continue,
                Err(e) => {
                    last_err = Some(e);
                }
            }
        }
        if let Some(e) = last_err {
            return Err(StorageError::Http(e));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    async fn spawn_mock_registry(routes: HashMap<String, (u16, String)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let routes = Arc::new(routes);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let routes = Arc::clone(&routes);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = match sock.read(&mut buf).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, body) = routes
                        .get(path)
                        .cloned()
                        .unwrap_or((404, "{}".to_string()));
                    let reason = if status == 200 { "OK" } else { "Not Found" };
                    let resp = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });
        addr.to_string()
    }

    #[tokio::test]
    async fn manifest_size_sums_config_and_layers() {
        let routes = HashMap::from([(
            "/v2/buildit-env/alpine/manifests/base-1".to_string(),
            (
                200,
                serde_json::json!({
                    "schemaVersion": 2,
                    "config": { "size": 1200 },
                    "layers": [{ "size": 10000 }, { "size": 5000 }]
                })
                .to_string(),
            ),
        )]);
        let addr = spawn_mock_registry(routes).await;
        let client = OciRegistryClient::new(true);
        let sz = client
            .manifest_size_bytes(&format!("{addr}/buildit-env/alpine:base-1"), None)
            .await
            .unwrap();
        assert_eq!(sz, Some(16_200));
    }

    #[tokio::test]
    async fn manifest_size_resolves_oci_index_skipping_attestation() {
        let routes = HashMap::from([
            (
                "/v2/buildit-env/fedora/manifests/env-1".to_string(),
                (
                    200,
                    serde_json::json!({
                        "schemaVersion": 2,
                        "manifests": [
                            {
                                "digest": "sha256:attest",
                                "platform": { "os": "unknown", "architecture": "unknown" },
                                "annotations": { "vnd.docker.reference.type": "attestation-manifest" }
                            },
                            {
                                "digest": "sha256:arm64",
                                "platform": { "os": "linux", "architecture": "arm64" }
                            },
                            {
                                "digest": "sha256:amd64",
                                "platform": { "os": "linux", "architecture": "amd64" }
                            }
                        ]
                    })
                    .to_string(),
                ),
            ),
            (
                "/v2/buildit-env/fedora/manifests/sha256:arm64".to_string(),
                (
                    200,
                    serde_json::json!({
                        "config": { "size": 500 },
                        "layers": [{ "size": 2000 }]
                    })
                    .to_string(),
                ),
            ),
            (
                "/v2/buildit-env/fedora/manifests/sha256:amd64".to_string(),
                (
                    200,
                    serde_json::json!({
                        "config": { "size": 600 },
                        "layers": [{ "size": 3000 }, { "size": 400 }]
                    })
                    .to_string(),
                ),
            ),
        ]);
        let addr = spawn_mock_registry(routes).await;
        let client = OciRegistryClient::new(true);
        let amd = client
            .manifest_size_bytes(
                &format!("{addr}/buildit-env/fedora:env-1"),
                Some("linux/amd64"),
            )
            .await
            .unwrap();
        assert_eq!(amd, Some(4_000));

        // No platform specified picks first non-attestation entry (arm64).
        let first = client
            .manifest_size_bytes(&format!("{addr}/buildit-env/fedora:env-1"), None)
            .await
            .unwrap();
        assert_eq!(first, Some(2_500));
    }

    #[tokio::test]
    async fn manifest_size_returns_none_on_404() {
        let addr = spawn_mock_registry(HashMap::new()).await;
        let client = OciRegistryClient::new(true);
        let sz = client
            .manifest_size_bytes(&format!("{addr}/buildit-env/missing:tag"), None)
            .await
            .unwrap();
        assert_eq!(sz, None);
    }
}
