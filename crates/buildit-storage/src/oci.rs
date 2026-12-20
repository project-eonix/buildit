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

    /// HEAD manifest check returning `Some(digest)` on cache hit, `None` on miss.
    pub async fn head_manifest(&self, image_ref: &str) -> Result<Option<String>, StorageError> {
        let parsed = parse_image_ref(image_ref)?;
        let schemes: &[&str] = if self.scheme == "http" {
            // Try HTTP first for local/port-based registries, HTTPS first for domain registries.
            if parsed.registry.contains(':') || parsed.registry.starts_with("127.") || parsed.registry == "localhost" {
                &["http", "https"]
            } else {
                &["https", "http"]
            }
        } else {
            &["https"]
        };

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
                .header(
                    ACCEPT,
                    "application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json",
                )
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
}
