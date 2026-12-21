use std::path::PathBuf;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use reqwest::Method;
use sha2::{Digest, Sha256};

use crate::artifact::{ArtifactStore, S3Config, StoredObjectMeta};
use crate::oci::StorageError;

type HmacSha256 = Hmac<Sha256>;

/// S3 / MinIO compatible `ArtifactStore` using AWS Signature Version 4 (path-style).
#[derive(Debug, Clone)]
pub struct S3ArtifactStore {
    client: reqwest::Client,
    endpoint: String,
    bucket: String,
    region: String,
    access_key: String,
    secret_key: String,
}

impl S3ArtifactStore {
    pub fn new(
        endpoint: impl Into<String>,
        bucket: impl Into<String>,
        region: impl Into<String>,
        access_key: impl Into<String>,
        secret_key: impl Into<String>,
    ) -> Self {
        Self {
            client: reqwest::Client::new(),
            endpoint: endpoint.into().trim_end_matches('/').to_string(),
            bucket: bucket.into(),
            region: region.into(),
            access_key: access_key.into(),
            secret_key: secret_key.into(),
        }
    }

    pub fn from_config(cfg: &S3Config) -> Result<Self, StorageError> {
        let access_key = std::env::var(&cfg.access_key_env).map_err(|_| {
            StorageError::Backend(format!("missing env var {}", cfg.access_key_env))
        })?;
        let secret_key = std::env::var(&cfg.secret_key_env).map_err(|_| {
            StorageError::Backend(format!("missing env var {}", cfg.secret_key_env))
        })?;
        Ok(Self::new(
            cfg.endpoint.clone(),
            cfg.bucket.clone(),
            cfg.region.clone(),
            access_key,
            secret_key,
        ))
    }

    fn validate_key(key: &str) -> Result<String, StorageError> {
        let trimmed = key.trim_start_matches('/');
        if trimmed.is_empty() || trimmed.split('/').any(|seg| seg == "..") {
            return Err(StorageError::InvalidPath(format!("unsafe s3 key '{key}'")));
        }
        Ok(trimmed.to_string())
    }

    fn host_header(&self) -> Result<String, StorageError> {
        let parsed = reqwest::Url::parse(&self.endpoint)
            .map_err(|e| StorageError::Backend(format!("invalid s3 endpoint: {e}")))?;
        let host = parsed
            .host_str()
            .ok_or_else(|| StorageError::Backend("s3 endpoint missing host".into()))?;
        Ok(match parsed.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.to_string(),
        })
    }

    /// Create the configured bucket if it does not already exist.
    pub async fn ensure_bucket(&self) -> Result<(), StorageError> {
        let resp = self
            .send_signed(Method::HEAD, &format!("/{}", self.bucket), &[], b"")
            .await?;
        if resp.status().is_success() {
            return Ok(());
        }
        let create = self
            .send_signed(Method::PUT, &format!("/{}", self.bucket), &[], b"")
            .await?;
        if create.status().is_success() || create.status().as_u16() == 409 {
            Ok(())
        } else {
            let status = create.status();
            let text = create.text().await.unwrap_or_default();
            Err(StorageError::Backend(format!(
                "failed to create bucket '{}': HTTP {status} {text}",
                self.bucket
            )))
        }
    }

    async fn send_signed(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        payload: &[u8],
    ) -> Result<reqwest::Response, StorageError> {
        let now = Utc::now();
        let host = self.host_header()?;
        let (amz_date, payload_hash, auth_header) =
            self.sign_v4(method.as_str(), path, query, payload, &host, now);

        let mut url = format!("{}{}", self.endpoint, encode_uri_path(path));
        if !query.is_empty() {
            url.push('?');
            url.push_str(&canonical_query(query));
        }

        let resp = self
            .client
            .request(method, url)
            .header("host", host)
            .header("x-amz-date", amz_date)
            .header("x-amz-content-sha256", payload_hash)
            .header("authorization", auth_header)
            .body(payload.to_vec())
            .send()
            .await?;
        Ok(resp)
    }

    /// Compute AWS Signature Version 4 headers (`x-amz-date`, `x-amz-content-sha256`, `Authorization`).
    pub(crate) fn sign_v4(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        payload: &[u8],
        host: &str,
        now: DateTime<Utc>,
    ) -> (String, String, String) {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date_stamp = now.format("%Y%m%d").to_string();
        let payload_hash = hex::encode(Sha256::digest(payload));

        let canonical_uri = encode_uri_path(path);
        let canonical_qs = canonical_query(query);
        let canonical_headers =
            format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\n");
        let signed_headers = "host;x-amz-content-sha256;x-amz-date";

        let canonical_request = format!(
            "{method}\n{canonical_uri}\n{canonical_qs}\n{canonical_headers}\n{signed_headers}\n{payload_hash}"
        );
        let canonical_request_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));

        let credential_scope = format!("{date_stamp}/{}/s3/aws4_request", self.region);
        let string_to_sign =
            format!("AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{canonical_request_hash}");

        let k_date = hmac_sha256(format!("AWS4{}", self.secret_key).as_bytes(), date_stamp.as_bytes());
        let k_region = hmac_sha256(&k_date, self.region.as_bytes());
        let k_service = hmac_sha256(&k_region, b"s3");
        let k_signing = hmac_sha256(&k_service, b"aws4_request");
        let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));

        let auth = format!(
            "AWS4-HMAC-SHA256 Credential={}/{credential_scope}, SignedHeaders={signed_headers}, Signature={signature}",
            self.access_key
        );
        (amz_date, payload_hash, auth)
    }
}

#[async_trait]
impl ArtifactStore for S3ArtifactStore {
    async fn put_bytes(&self, key: &str, bytes: &[u8]) -> Result<StoredObjectMeta, StorageError> {
        let clean = Self::validate_key(key)?;
        let path = format!("/{}/{}", self.bucket, clean);
        let resp = self.send_signed(Method::PUT, &path, &[], bytes).await?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(StorageError::Backend(format!(
                "s3 put '{clean}' failed: HTTP {status} {text}"
            )));
        }
        let sha256 = hex::encode(Sha256::digest(bytes));
        Ok(StoredObjectMeta {
            key: clean,
            size_bytes: bytes.len() as u64,
            sha256,
        })
    }

    async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        let clean = Self::validate_key(key)?;
        let path = format!("/{}/{}", self.bucket, clean);
        let resp = self.send_signed(Method::GET, &path, &[], b"").await?;
        if !resp.status().is_success() {
            let status = resp.status();
            return Err(StorageError::Backend(format!(
                "s3 get '{clean}' failed: HTTP {status}"
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let clean = Self::validate_key(key)?;
        let path = format!("/{}/{}", self.bucket, clean);
        let resp = self.send_signed(Method::HEAD, &path, &[], b"").await?;
        Ok(resp.status().is_success())
    }

    async fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        let clean = prefix.trim_start_matches('/');
        let path = format!("/{}", self.bucket);
        let mut keys = Vec::new();
        let mut continuation: Option<String> = None;
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", clean)];
            if let Some(tok) = continuation.as_deref() {
                query.push(("continuation-token", tok));
            }
            let resp = self.send_signed(Method::GET, &path, &query, b"").await?;
            if !resp.status().is_success() {
                let status = resp.status();
                let text = resp.text().await.unwrap_or_default();
                return Err(StorageError::Backend(format!(
                    "s3 list '{clean}' failed: HTTP {status} {text}"
                )));
            }
            let xml = resp.text().await?;
            keys.extend(parse_s3_list_keys(&xml));
            if let Some(next) = parse_s3_next_continuation_token(&xml) {
                continuation = Some(next);
            } else {
                break;
            }
        }
        keys.sort();
        keys.dedup();
        Ok(keys)
    }

    fn resolve_local_path(&self, _key: &str) -> Option<PathBuf> {
        None
    }
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC can take key of any size");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn aws_uri_encode(input: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved || (!encode_slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn encode_uri_path(path: &str) -> String {
    aws_uri_encode(path, false)
}

fn canonical_query(params: &[(&str, &str)]) -> String {
    let mut encoded: Vec<(String, String)> = params
        .iter()
        .map(|(k, v)| (aws_uri_encode(k, true), aws_uri_encode(v, true)))
        .collect();
    encoded.sort();
    encoded
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&")
}

pub(crate) fn parse_s3_next_continuation_token(xml: &str) -> Option<String> {
    let is_truncated = xml
        .find("<IsTruncated>")
        .and_then(|start| {
            let after = &xml[start + 13..];
            after.find("</IsTruncated>").map(|end| after[..end].trim())
        })
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    if !is_truncated {
        return None;
    }
    let start = xml.find("<NextContinuationToken>")?;
    let after = &xml[start + 23..];
    let end = after.find("</NextContinuationToken>")?;
    let token = after[..end]
        .trim()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'");
    if token.is_empty() {
        None
    } else {
        Some(token)
    }
}

pub(crate) fn parse_s3_list_keys(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find("<Key>") {
        let after_start = &rest[start + 5..];
        let Some(end) = after_start.find("</Key>") else {
            break;
        };
        let key = &after_start[..end];
        out.push(
            key.replace("&amp;", "&")
                .replace("&lt;", "<")
                .replace("&gt;", ">"),
        );
        rest = &after_start[end + 6..];
    }
    out
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    #[test]
    fn sigv4_signature_is_deterministic_and_formatted() {
        let store = S3ArtifactStore::new(
            "http://127.0.0.1:9000",
            "buildit-artifacts",
            "us-east-1",
            "buildit",
            "buildit_dev_secret",
        );
        let ts = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
        let (date, hash, auth) = store.sign_v4(
            "PUT",
            "/buildit-artifacts/repo/alpine/a.apk",
            &[],
            b"hello",
            "127.0.0.1:9000",
            ts,
        );
        assert_eq!(date, "20261220T120000Z");
        assert_eq!(
            hash,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
        assert!(auth.starts_with("AWS4-HMAC-SHA256 Credential=buildit/20261220/us-east-1/s3/aws4_request"));
        assert!(auth.contains("SignedHeaders=host;x-amz-content-sha256;x-amz-date"));
        assert!(auth.contains("Signature="));
    }

    #[test]
    fn parses_list_objects_v2_xml_keys() {
        let xml = r#"<ListBucketResult><Contents><Key>repo/f44/a.rpm</Key></Contents><Contents><Key>repo/f44/b.rpm</Key></Contents></ListBucketResult>"#;
        assert_eq!(
            parse_s3_list_keys(xml),
            vec!["repo/f44/a.rpm".to_string(), "repo/f44/b.rpm".to_string()]
        );
    }

    #[tokio::test]
    async fn s3_store_round_trip_over_http_with_sigv4() {
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let data: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::new(Mutex::new(HashMap::new()));
        let server_data = data.clone();

        let server = tokio::spawn(async move {
            for _ in 0..5 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let mut parts = first_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let target = parts.next().unwrap_or("");
                assert!(req.to_ascii_lowercase().contains("authorization: aws4-hmac-sha256"));
                let body_bytes = req
                    .split_once("\r\n\r\n")
                    .map(|(_, b)| b.as_bytes().to_vec())
                    .unwrap_or_default();

                let (status, resp_body) = match method {
                    "PUT" => {
                        server_data
                            .lock()
                            .unwrap()
                            .insert(target.to_string(), body_bytes);
                        ("200 OK", Vec::new())
                    }
                    "HEAD" => {
                        if server_data.lock().unwrap().contains_key(target) {
                            ("200 OK", Vec::new())
                        } else {
                            ("404 Not Found", Vec::new())
                        }
                    }
                    "GET" if target.contains("list-type=2") => {
                        let keys: String = server_data
                            .lock()
                            .unwrap()
                            .keys()
                            .filter_map(|k| k.strip_prefix("/test-bucket/"))
                            .map(|k| format!("<Contents><Key>{k}</Key></Contents>"))
                            .collect();
                        (
                            "200 OK",
                            format!("<ListBucketResult>{keys}</ListBucketResult>").into_bytes(),
                        )
                    }
                    "GET" => match server_data.lock().unwrap().get(target).cloned() {
                        Some(v) => ("200 OK", v),
                        None => ("404 Not Found", Vec::new()),
                    },
                    _ => ("405 Method Not Allowed", Vec::new()),
                };
                let header = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    resp_body.len()
                );
                let _ = sock.write_all(header.as_bytes()).await;
                let _ = sock.write_all(&resp_body).await;
            }
        });

        let store = S3ArtifactStore::new(
            format!("http://{addr}"),
            "test-bucket",
            "us-east-1",
            "buildit",
            "secret",
        );
        let meta = store.put_bytes("repo/f44/pkg.rpm", b"rpm-bytes").await.unwrap();
        assert_eq!(meta.size_bytes, 9);
        assert!(store.exists("repo/f44/pkg.rpm").await.unwrap());
        assert!(!store.exists("repo/f44/missing.rpm").await.unwrap());
        assert_eq!(store.get_bytes("repo/f44/pkg.rpm").await.unwrap(), b"rpm-bytes");
        assert_eq!(
            store.list_prefix("repo/").await.unwrap(),
            vec!["repo/f44/pkg.rpm".to_string()]
        );
        let _ = server.await;
    }

    #[tokio::test]
    async fn s3_list_prefix_paginates_truncated_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for page in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first_line = req.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("");
                let body = if page == 0 {
                    assert!(!target.contains("continuation-token="));
                    "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>tok+1</NextContinuationToken><Contents><Key>repo/f44/b.rpm</Key></Contents></ListBucketResult>"
                } else {
                    assert!(target.contains("continuation-token=tok%2B1"));
                    "<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>repo/f44/a.rpm</Key></Contents></ListBucketResult>"
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let store = S3ArtifactStore::new(
            format!("http://{addr}"),
            "test-bucket",
            "us-east-1",
            "buildit",
            "secret",
        );
        let keys = store.list_prefix("repo/f44/").await.unwrap();
        assert_eq!(
            keys,
            vec!["repo/f44/a.rpm".to_string(), "repo/f44/b.rpm".to_string()]
        );
        let _ = server.await;
    }
}
