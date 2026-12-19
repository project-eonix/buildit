use std::path::{Component, Path, PathBuf};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::oci::StorageError;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredObjectMeta {
    pub key: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct S3Config {
    pub endpoint: String,
    pub bucket: String,
    pub region: String,
    pub access_key_env: String,
    pub secret_key_env: String,
}

#[async_trait]
pub trait ArtifactStore: Send + Sync {
    async fn put_bytes(&self, key: &str, bytes: &[u8]) -> Result<StoredObjectMeta, StorageError>;
    async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, StorageError>;
    async fn exists(&self, key: &str) -> Result<bool, StorageError>;
    async fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, StorageError>;
    fn resolve_local_path(&self, key: &str) -> Option<PathBuf>;
}

/// Safe local filesystem artifact store (mirrors S3 key layout; prevents path traversal).
#[derive(Debug, Clone)]
pub struct LocalArtifactStore {
    root: PathBuf,
}

impl LocalArtifactStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn safe_path(&self, key: &str) -> Result<PathBuf, StorageError> {
        let rel = Path::new(key);
        if rel.is_absolute() {
            return Err(StorageError::InvalidPath("absolute keys are forbidden".into()));
        }
        let mut clean = PathBuf::new();
        for comp in rel.components() {
            match comp {
                Component::Normal(seg) => clean.push(seg),
                Component::CurDir => {}
                _ => {
                    return Err(StorageError::InvalidPath(format!(
                        "unsafe path component in '{key}'"
                    )));
                }
            }
        }
        Ok(self.root.join(clean))
    }

    fn collect_files(base: &Path, dir: &Path, out: &mut Vec<String>) -> Result<(), StorageError> {
        if !dir.exists() {
            return Ok(());
        }
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() {
                Self::collect_files(base, &path, out)?;
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }
}

#[async_trait]
impl ArtifactStore for LocalArtifactStore {
    async fn put_bytes(&self, key: &str, bytes: &[u8]) -> Result<StoredObjectMeta, StorageError> {
        let path = self.safe_path(key)?;
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&path, bytes).await?;
        let sha256 = hex::encode(Sha256::digest(bytes));
        Ok(StoredObjectMeta {
            key: key.to_string(),
            size_bytes: bytes.len() as u64,
            sha256,
        })
    }

    async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        let path = self.safe_path(key)?;
        Ok(tokio::fs::read(&path).await?)
    }

    async fn exists(&self, key: &str) -> Result<bool, StorageError> {
        let path = self.safe_path(key)?;
        Ok(tokio::fs::try_exists(&path).await.unwrap_or(false))
    }

    async fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, StorageError> {
        let dir = self.safe_path(prefix)?;
        let mut out = Vec::new();
        Self::collect_files(&self.root, &dir, &mut out)?;
        out.sort();
        Ok(out)
    }

    fn resolve_local_path(&self, key: &str) -> Option<PathBuf> {
        self.safe_path(key).ok()
    }
}
