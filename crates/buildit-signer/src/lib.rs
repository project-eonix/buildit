//! Isolated signing (GPG for RPM, abuild RSA for APK) and repository indexing.

pub mod apk;

use std::path::{Path, PathBuf};

use buildit_core::{DistroDriver, DistroProfile, RepoIndexRequest, SignAlgo, SignRequest};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::process::Command;
use tracing::info;

pub use apk::{ApkSplitError, SplitApk, split_apk_for_resign};

#[derive(Debug, Error)]
pub enum SignerError {
    #[error("signing failed: {0}")]
    SignFailed(String),
    #[error("repository indexing failed: {0}")]
    IndexFailed(String),
    #[error("apk split error: {0}")]
    ApkSplit(#[from] ApkSplitError),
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedRepoResult {
    pub index_path: PathBuf,
    pub index_sha256: String,
    pub signed_files: Vec<String>,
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

/// Isolated containerized Alpine APK re-signing & strict indexing.
///
/// 1. Uses pure-Rust `split_apk_for_resign` to strip ephemeral build `.SIGN.*` headers
///    and separate `control.tar.gz` from `data.tar.gz`.
/// 2. Runs `abuild-sign -t RSA256` ONLY on `control.tar.gz` inside an offline container
///    with the isolated release private key mounted read-only (never visible to workers).
/// 3. Reassembles `.apk`, populates both `<arch>/` and `noarch/` (for `apk-tools 3` noarch resolution),
///    runs strict `apk index` (NO `--allow-untrusted`), and signs `APKINDEX.tar.gz`.
pub async fn sign_and_index_apk_repo_docker(
    signer_image: &str,
    dev_keys_dir: &Path,
    apk_files: &[PathBuf],
    repo_root: &Path,
    arch: &str,
) -> Result<SignedRepoResult, SignerError> {
    let stage_dir = repo_root.join(".buildit-apk-split");
    let arch_dir = repo_root.join(arch);
    let noarch_dir = repo_root.join("noarch");
    let _ = tokio::fs::remove_dir_all(&stage_dir).await;
    tokio::fs::create_dir_all(&stage_dir).await?;
    tokio::fs::create_dir_all(&arch_dir).await?;
    tokio::fs::create_dir_all(&noarch_dir).await?;

    let mut signed_files = Vec::new();
    for src in apk_files {
        let fname = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| SignerError::SignFailed("invalid apk filename".into()))?;
        let raw = tokio::fs::read(src).await?;
        let split = split_apk_for_resign(&raw)?;
        tokio::fs::write(stage_dir.join(format!("{fname}.control.tar.gz")), &split.control_tar_gz)
            .await?;
        tokio::fs::write(stage_dir.join(format!("{fname}.data.tar.gz")), &split.data_tar_gz)
            .await?;
        signed_files.push(fname.to_string());
    }

    let script = format!(
        r#"set -eu
cp /keys/buildit-dev.rsa.pub /etc/apk/keys/buildit-dev.rsa.pub
for ctrl in /split/*.control.tar.gz; do
  [ -e "$ctrl" ] || continue
  apkname=$(basename "$ctrl" .control.tar.gz)
  abuild-sign -k /keys/buildit-dev.rsa -p buildit-dev.rsa.pub -t RSA256 "$ctrl"
  cat "$ctrl" "/split/${{apkname}}.data.tar.gz" > "/repo/{arch}/${{apkname}}"
  cp -f "/repo/{arch}/${{apkname}}" "/repo/noarch/${{apkname}}"
done
for d in "/repo/{arch}" "/repo/noarch"; do
  cd "$d"
  if ls *.apk >/dev/null 2>&1; then
    apk index -o APKINDEX.tar.gz *.apk
    abuild-sign -k /keys/buildit-dev.rsa -p buildit-dev.rsa.pub -t RSA256 APKINDEX.tar.gz
  fi
done
"#
    );

    let out = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "-v",
            &format!("{}:/split:rw", stage_dir.display()),
            "-v",
            &format!("{}:/repo:rw", repo_root.display()),
            "-v",
            &format!("{}:/keys:ro", dev_keys_dir.display()),
            signer_image,
            "sh",
            "-c",
            &script,
        ])
        .output()
        .await?;

    let _ = tokio::fs::remove_dir_all(&stage_dir).await;
    if !out.status.success() {
        return Err(SignerError::SignFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }

    let index_path = arch_dir.join("APKINDEX.tar.gz");
    let index_bytes = tokio::fs::read(&index_path).await?;
    let index_sha256 = hex::encode(Sha256::digest(&index_bytes));

    Ok(SignedRepoResult {
        index_path,
        index_sha256,
        signed_files,
    })
}

/// Isolated containerized Fedora/RPM GPG signing & `createrepo_c` indexing.
pub async fn sign_and_index_rpm_repo_docker(
    signer_image: &str,
    dev_gpg_dir: &Path,
    rpm_files: &[PathBuf],
    repo_root: &Path,
) -> Result<SignedRepoResult, SignerError> {
    let noarch_dir = repo_root.join("noarch");
    let srpms_dir = repo_root.join("SRPMS");
    let arch_dir = repo_root.join("Packages");
    tokio::fs::create_dir_all(&noarch_dir).await?;
    tokio::fs::create_dir_all(&srpms_dir).await?;
    tokio::fs::create_dir_all(&arch_dir).await?;

    let mut signed_files = Vec::new();
    for src in rpm_files {
        let fname = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| SignerError::SignFailed("invalid rpm filename".into()))?;
        let dest = if fname.ends_with(".src.rpm") {
            srpms_dir.join(fname)
        } else if fname.contains(".noarch.") {
            noarch_dir.join(fname)
        } else {
            arch_dir.join(fname)
        };
        tokio::fs::copy(src, &dest).await?;
        signed_files.push(fname.to_string());
    }

    let script = r#"set -eu
mkdir -p /tmp/gpghome && chmod 700 /tmp/gpghome
cp -a /gpgkeys/. /tmp/gpghome/
chmod -R go-rwx /tmp/gpghome
export GNUPGHOME=/tmp/gpghome
if ! gpg --list-secret-keys --with-colons | grep -q '^sec:'; then
  for sec in /gpgkeys/*.sec.asc /gpgkeys/*.asc; do
    [ -f "$sec" ] && gpg --batch --import "$sec" >/dev/null 2>&1 || true
  done
fi
KEY_ID=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr:/{print $10; exit}')
find /repo -name '*.rpm' -exec rpmsign --define "_gpg_name $KEY_ID" --define '_gpg_sign_cmd_extra_args --pinentry-mode loopback --passphrase ""' --addsign {} +
createrepo_c /repo
"#;

    let out = Command::new("docker")
        .args([
            "run",
            "--rm",
            "--network",
            "none",
            "-v",
            &format!("{}:/repo:rw", repo_root.display()),
            "-v",
            &format!("{}:/gpgkeys:ro", dev_gpg_dir.display()),
            signer_image,
            "bash",
            "-lc",
            script,
        ])
        .output()
        .await?;

    if !out.status.success() {
        return Err(SignerError::SignFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }

    let index_path = repo_root.join("repodata/repomd.xml");
    let index_bytes = tokio::fs::read(&index_path).await?;
    let index_sha256 = hex::encode(Sha256::digest(&index_bytes));

    Ok(SignedRepoResult {
        index_path,
        index_sha256,
        signed_files,
    })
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
