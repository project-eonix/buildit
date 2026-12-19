//! Isolated signing (GPG for RPM, abuild RSA for APK) and repository indexing.

pub mod apk;

use std::path::Path;

pub use apk::{ApkSplitError, SplitApk, split_apk_for_resign};

use buildit_core::{
    DistroDriver, DistroProfile, RepoIndexRequest, SignAlgo, SignRequest,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::process::Command;
use tracing::info;

#[derive(Debug, Error)]
pub enum SignerError {
    #[error("signing failed: {0}")]
    SignFailed(String),
    #[error("repository indexing failed: {0}")]
    IndexFailed(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicKeyMeta {
    pub id: String,
    pub name: String,
    pub algo: SignAlgo,
    pub fingerprint: String,
    pub public_key_pem: String,
    /// Opaque reference only; private key bytes are never exposed through API/UI.
    pub key_ref: String,
}

/// Load ONLY public keys from `.dev-secrets/` for safe display and client verification.
pub fn discover_dev_public_keys(dev_secrets_dir: &Path) -> Vec<PublicKeyMeta> {
    let mut keys = Vec::new();
    let abuild_pub = dev_secrets_dir.join("abuild/buildit-dev.rsa.pub");
    if let Ok(pem) = std::fs::read_to_string(&abuild_pub) {
        let fp = hex::encode(Sha256::digest(pem.as_bytes()));
        keys.push(PublicKeyMeta {
            id: "dev-abuild-rsa".into(),
            name: "buildit dev Alpine RSA".into(),
            algo: SignAlgo::AbuildRsa,
            fingerprint: fp[..32].to_string(),
            public_key_pem: pem,
            key_ref: "dev-secrets://abuild/buildit-dev.rsa".into(),
        });
    }
    let gpg_pub = dev_secrets_dir.join("gpg/buildit-dev.pub.asc");
    if let Ok(pem) = std::fs::read_to_string(&gpg_pub) {
        let fp = hex::encode(Sha256::digest(pem.as_bytes()));
        keys.push(PublicKeyMeta {
            id: "dev-gpg-rpm".into(),
            name: "buildit dev Fedora GPG".into(),
            algo: SignAlgo::GpgRpm,
            fingerprint: fp[..32].to_string(),
            public_key_pem: pem,
            key_ref: "dev-secrets://gpg".into(),
        });
    }
    keys
}

/// Execute signing command inside the isolated signer process/container.
pub async fn sign_artifacts(
    driver: &dyn DistroDriver,
    profile: &DistroProfile,
    req: &SignRequest,
) -> Result<bool, SignerError> {
    let Some(rendered) = driver.sign_command(req, profile) else {
        return Ok(false);
    };
    info!(profile = %profile.profile_key(), "signing artifacts in isolated signer");
    let mut cmd = Command::new(&rendered.program);
    cmd.args(&rendered.args).envs(&rendered.env);
    let out = cmd.output().await?;
    if !out.status.success() {
        return Err(SignerError::SignFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(true)
}

/// Run distro repository indexer (`createrepo_c` / `apk index` / custom).
pub async fn index_repository(
    driver: &dyn DistroDriver,
    profile: &DistroProfile,
    req: &RepoIndexRequest,
) -> Result<(), SignerError> {
    let rendered = driver.index_command(req, profile);
    info!(profile = %profile.profile_key(), repo_dir = %req.repo_dir.display(), "indexing repository");
    let mut cmd = Command::new(&rendered.program);
    cmd.args(&rendered.args).envs(&rendered.env);
    let out = cmd.output().await?;
    if !out.status.success() {
        return Err(SignerError::IndexFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_dev_keys_never_exposes_private_key_content() {
        let dir = std::env::temp_dir().join(format!("buildit-signer-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("abuild")).unwrap();
        std::fs::write(dir.join("abuild/buildit-dev.rsa"), "PRIVATE SECRET").unwrap();
        std::fs::write(dir.join("abuild/buildit-dev.rsa.pub"), "PUBLIC KEY DATA").unwrap();

        let keys = discover_dev_public_keys(&dir);
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].public_key_pem, "PUBLIC KEY DATA");
        assert!(!keys[0].public_key_pem.contains("PRIVATE"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
