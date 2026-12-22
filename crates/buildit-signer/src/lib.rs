//! Isolated signing (GPG for RPM, abuild RSA for APK) and repository indexing.

pub mod apk;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use buildit_core::{
    BindMount, ContainerRuntime, ContainerStep, DistroDriver, DistroProfile, RepoIndexRequest,
    RunOptions, SecretMount, SignAlgo, SignRequest, SignerFileConfig,
};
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

/// Runtime parameters for isolated signer / repository indexer containers.
#[derive(Debug, Clone)]
pub struct SignerRunConfig {
    pub abuild_key_name: Option<String>,
    pub gpg_passphrase_env: Option<String>,
    pub memory_limit_mb: Option<u64>,
    pub timeout_secs: u64,
    pub run_as_user: String,
}

impl Default for SignerRunConfig {
    fn default() -> Self {
        Self {
            abuild_key_name: None,
            gpg_passphrase_env: None,
            memory_limit_mb: Some(1024),
            timeout_secs: 300,
            run_as_user: "1000:1000".into(),
        }
    }
}

impl From<&SignerFileConfig> for SignerRunConfig {
    fn from(cfg: &SignerFileConfig) -> Self {
        Self {
            abuild_key_name: cfg.abuild_key_name.clone(),
            gpg_passphrase_env: cfg.gpg_passphrase_env.clone(),
            memory_limit_mb: cfg.memory_limit_mb,
            timeout_secs: cfg.timeout_secs,
            run_as_user: cfg.run_as_user.clone(),
        }
    }
}

fn sanitize_key_id(stem: &str) -> String {
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = clean.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    if trimmed.is_empty() {
        "signing-key".into()
    } else {
        trimmed.to_string()
    }
}

fn collect_key_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 2 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.starts_with('.'))
        {
            // Skip Kubernetes ConfigMap/Secret hidden directories (..data, ..timestamp)
            // and other dotfiles so mounted keys are never discovered multiple times.
            continue;
        }
        if path.is_dir() {
            collect_key_files(&path, depth + 1, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

/// Dynamically discover ONLY public keys from `public_keys_dir` (flat or under
/// `abuild/` / `gpg/` subdirectories) for safe API/UI display and verification.
/// Never reads or exposes private key files (`*.rsa`, `*.sec.asc`, `*.key`).
pub fn discover_public_keys(public_keys_dir: &Path) -> Vec<PublicKeyMeta> {
    let mut files = Vec::new();
    collect_key_files(public_keys_dir, 0, &mut files);
    files.sort();

    let mut seen_ids = BTreeSet::new();
    let mut seen_fingerprints = BTreeSet::new();
    let mut keys = Vec::new();

    for path in files {
        let Some(fname) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = fname.to_ascii_lowercase();
        // Explicitly never touch private key files.
        if lower.ends_with(".sec.asc") || lower.ends_with(".key") || lower.ends_with(".rsa") {
            continue;
        }
        let in_abuild_dir = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .is_some_and(|d| d.eq_ignore_ascii_case("abuild"));
        let in_gpg_dir = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .is_some_and(|d| d.eq_ignore_ascii_case("gpg"));

        let parsed = if lower.ends_with(".rsa.pub") || (in_abuild_dir && lower.ends_with(".pub")) {
            let stem = fname
                .strip_suffix(".rsa.pub")
                .or_else(|| fname.strip_suffix(".pub"))
                .unwrap_or(fname);
            let priv_name = fname.strip_suffix(".pub").unwrap_or(fname);
            Some((
                SignAlgo::AbuildRsa,
                sanitize_key_id(stem),
                format!("{stem} (abuild RSA)"),
                format!("signer-secret://abuild/{priv_name}"),
            ))
        } else if lower.ends_with(".pub.asc")
            || lower.ends_with(".gpg.pub")
            || lower.ends_with(".gpg.asc")
            || (in_gpg_dir && (lower.ends_with(".asc") || lower.ends_with(".pub")))
        {
            let stem = fname
                .strip_suffix(".pub.asc")
                .or_else(|| fname.strip_suffix(".gpg.pub"))
                .or_else(|| fname.strip_suffix(".gpg.asc"))
                .or_else(|| fname.strip_suffix(".asc"))
                .or_else(|| fname.strip_suffix(".pub"))
                .unwrap_or(fname);
            Some((
                SignAlgo::GpgRpm,
                sanitize_key_id(stem),
                format!("{stem} (RPM GPG)"),
                "signer-secret://gpg".to_string(),
            ))
        } else {
            None
        };

        let Some((algo, base_id, name, key_ref)) = parsed else {
            continue;
        };
        let Ok(pem) = std::fs::read_to_string(&path) else {
            continue;
        };
        if pem.contains("PRIVATE KEY") {
            continue;
        }
        let fp = hex::encode(Sha256::digest(pem.as_bytes()));
        if !seen_fingerprints.insert((algo.as_str(), fp.clone())) {
            continue;
        }
        let id = if seen_ids.insert(base_id.clone()) {
            base_id
        } else {
            let suffixed = format!("{base_id}-{}", algo.as_str());
            seen_ids.insert(suffixed.clone());
            suffixed
        };
        keys.push(PublicKeyMeta {
            id,
            name,
            algo,
            fingerprint: fp[..32].to_string(),
            public_key_pem: pem,
            key_ref,
        });
    }

    keys.sort_by(|a, b| (a.algo.as_str(), &a.id).cmp(&(b.algo.as_str(), &b.id)));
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

#[cfg(unix)]
fn ensure_world_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o777));
}

#[cfg(not(unix))]
fn ensure_world_writable(_path: &Path) {}

fn shell_escape(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

/// Isolated containerized APK re-signing & strict indexing via `ContainerRuntime`.
///
/// 1. Uses pure-Rust `split_apk_for_resign` to strip ephemeral build `.SIGN.*` headers
///    and separate `control.tar.gz` from `data.tar.gz`.
/// 2. Auto-discovers the signing RSA key pair inside `/keys` (or uses
///    `run_cfg.abuild_key_name`), and runs `abuild-sign -t RSA256` ONLY on
///    `control.tar.gz` inside an offline, non-root container/Pod.
/// 3. Reassembles `.apk`, populates both `<arch>/` and `noarch/`, runs strict
///    `apk index --keys-dir /tmp/apk-keys` (NO `--allow-untrusted`), and signs `APKINDEX.tar.gz`.
pub async fn sign_and_index_apk_repo(
    runtime: &dyn ContainerRuntime,
    signer_image: &str,
    mut key_mount: SecretMount,
    apk_files: &[PathBuf],
    repo_root: &Path,
    arch: &str,
    run_cfg: &SignerRunConfig,
) -> Result<SignedRepoResult, SignerError> {
    let stage_dir = repo_root.join(".buildit-apk-split");
    let arch_dir = repo_root.join(arch);
    let noarch_dir = repo_root.join("noarch");
    let _ = tokio::fs::remove_dir_all(&stage_dir).await;
    tokio::fs::create_dir_all(&stage_dir).await?;
    tokio::fs::create_dir_all(&arch_dir).await?;
    tokio::fs::create_dir_all(&noarch_dir).await?;
    ensure_world_writable(repo_root);
    ensure_world_writable(&stage_dir);
    ensure_world_writable(&arch_dir);
    ensure_world_writable(&noarch_dir);

    let mut signed_files = Vec::new();
    for src in apk_files {
        let fname = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| SignerError::SignFailed("invalid apk filename".into()))?;
        let raw = tokio::fs::read(src).await?;
        let split = split_apk_for_resign(&raw)?;
        tokio::fs::write(
            stage_dir.join(format!("{fname}.control.tar.gz")),
            &split.control_tar_gz,
        )
        .await?;
        tokio::fs::write(
            stage_dir.join(format!("{fname}.data.tar.gz")),
            &split.data_tar_gz,
        )
        .await?;
        signed_files.push(fname.to_string());
    }

    let key_resolve_snippet = match run_cfg
        .abuild_key_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(name) => format!(
            "PRIVKEY=\"/keys/{}\"\nPUBKEY=\"${{PRIVKEY}}.pub\"",
            name.trim_start_matches('/')
        ),
        None => r#"PRIVKEY=""
for f in /keys/*.rsa; do
  if [ -f "$f" ]; then
    PRIVKEY="$f"
    break
  fi
done
if [ -z "$PRIVKEY" ]; then
  echo "no *.rsa private key found in /keys" >&2
  exit 1
fi
PUBKEY="${PRIVKEY}.pub""#
            .to_string(),
    };

    let script = format!(
        r#"set -eu
{key_resolve_snippet}
if [ ! -f "$PUBKEY" ]; then
  echo "matching public key not found: $PUBKEY" >&2
  exit 1
fi
PUBNAME=$(basename "$PUBKEY")
mkdir -p /tmp/apk-keys
cp "$PUBKEY" "/tmp/apk-keys/$PUBNAME"
for ctrl in /split/*.control.tar.gz; do
  [ -e "$ctrl" ] || continue
  apkname=$(basename "$ctrl" .control.tar.gz)
  abuild-sign -k "$PRIVKEY" -p "$PUBNAME" -t RSA256 "$ctrl"
  cat "$ctrl" "/split/${{apkname}}.data.tar.gz" > "/repo/{arch}/${{apkname}}"
  cp -f "/repo/{arch}/${{apkname}}" "/repo/noarch/${{apkname}}"
done
for d in "/repo/{arch}" "/repo/noarch"; do
  cd "$d"
  if ls *.apk >/dev/null 2>&1; then
    apk index --keys-dir /tmp/apk-keys -o APKINDEX.tar.gz *.apk
    abuild-sign -k "$PRIVKEY" -p "$PUBNAME" -t RSA256 APKINDEX.tar.gz
  fi
done
"#
    );

    key_mount.container_path = "/keys".into();

    let run_res = runtime
        .run_step(
            RunOptions {
                image: signer_image.to_string(),
                step: ContainerStep {
                    name: format!("sign-apk-{arch}"),
                    workdir: "/repo".into(),
                    user: Some(run_cfg.run_as_user.clone()),
                    user_uid: None,
                    command: vec!["sh".into(), "-c".into(), script],
                    env: BTreeMap::new(),
                    network_enabled: false,
                },
                mounts: vec![
                    BindMount {
                        host_path: stage_dir.clone(),
                        container_path: "/split".into(),
                        read_only: false,
                    },
                    BindMount {
                        host_path: repo_root.to_path_buf(),
                        container_path: "/repo".into(),
                        read_only: false,
                    },
                ],
                secret_mounts: vec![key_mount],
                memory_limit_mb: run_cfg.memory_limit_mb,
                cpus: None,
                timeout_secs: run_cfg.timeout_secs,
                platform: None,
            },
            None,
        )
        .await;

    let _ = tokio::fs::remove_dir_all(&stage_dir).await;
    run_res.map_err(|e| SignerError::SignFailed(e.to_string()))?;

    let index_path = arch_dir.join("APKINDEX.tar.gz");
    let index_bytes = tokio::fs::read(&index_path).await?;
    let index_sha256 = hex::encode(Sha256::digest(&index_bytes));

    Ok(SignedRepoResult {
        index_path,
        index_sha256,
        signed_files,
    })
}

/// Isolated containerized RPM GPG signing & repository indexing via `ContainerRuntime`.
pub async fn sign_and_index_rpm_repo(
    runtime: &dyn ContainerRuntime,
    signer_image: &str,
    mut key_mount: SecretMount,
    rpm_files: &[PathBuf],
    repo_root: &Path,
    index_cmd: &str,
    run_cfg: &SignerRunConfig,
) -> Result<SignedRepoResult, SignerError> {
    let noarch_dir = repo_root.join("noarch");
    let srpms_dir = repo_root.join("SRPMS");
    let arch_dir = repo_root.join("Packages");
    tokio::fs::create_dir_all(&noarch_dir).await?;
    tokio::fs::create_dir_all(&srpms_dir).await?;
    tokio::fs::create_dir_all(&arch_dir).await?;
    ensure_world_writable(repo_root);
    ensure_world_writable(&noarch_dir);
    ensure_world_writable(&srpms_dir);
    ensure_world_writable(&arch_dir);

    let mut signed_files = Vec::new();
    let mut staged_rel_paths = Vec::new();
    for src in rpm_files {
        let fname = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| SignerError::SignFailed("invalid rpm filename".into()))?;
        let (dest, rel) = if fname.ends_with(".src.rpm") {
            (srpms_dir.join(fname), format!("SRPMS/{fname}"))
        } else if fname.contains(".noarch.") {
            (noarch_dir.join(fname), format!("noarch/{fname}"))
        } else {
            (arch_dir.join(fname), format!("Packages/{fname}"))
        };
        let _ = tokio::fs::remove_file(&dest).await;
        tokio::fs::copy(src, &dest).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o666));
        }
        signed_files.push(fname.to_string());
        staged_rel_paths.push(rel);
    }

    let mut env = BTreeMap::new();
    let pass_args = match run_cfg
        .gpg_passphrase_env
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(var_name) => {
            if let Ok(val) = std::env::var(var_name) {
                env.insert("BUILDIT_GPG_PASSPHRASE".into(), val);
            }
            "--pinentry-mode loopback --passphrase \"$BUILDIT_GPG_PASSPHRASE\""
        }
        None => "--pinentry-mode loopback --passphrase \"\"",
    };

    let script = build_rpm_sign_and_index_script(&staged_rel_paths, pass_args, index_cmd);

    key_mount.container_path = "/gpgkeys".into();

    runtime
        .run_step(
            RunOptions {
                image: signer_image.to_string(),
                step: ContainerStep {
                    name: "sign-rpm".into(),
                    workdir: "/signing".into(),
                    user: Some(run_cfg.run_as_user.clone()),
                    user_uid: None,
                    command: vec!["bash".into(), "-lc".into(), script],
                    env,
                    network_enabled: false,
                },
                mounts: vec![BindMount {
                    host_path: repo_root.to_path_buf(),
                    container_path: "/repo".into(),
                    read_only: false,
                }],
                secret_mounts: vec![key_mount],
                memory_limit_mb: run_cfg.memory_limit_mb,
                cpus: None,
                timeout_secs: run_cfg.timeout_secs,
                platform: None,
            },
            None,
        )
        .await
        .map_err(|e| SignerError::SignFailed(e.to_string()))?;

    let index_path = repo_root.join("repodata/repomd.xml");
    let index_bytes = tokio::fs::read(&index_path).await?;
    let index_sha256 = hex::encode(Sha256::digest(&index_bytes));

    Ok(SignedRepoResult {
        index_path,
        index_sha256,
        signed_files,
    })
}

/// Isolated offline repository indexing for `DistroFamily::Custom` profiles
/// (e.g. `sign_algo: none`) using the profile's declarative `repo.index_cmd`.
pub async fn index_custom_repo(
    runtime: &dyn ContainerRuntime,
    indexer_image: &str,
    artifact_files: &[PathBuf],
    repo_root: &Path,
    index_cmd: &str,
    run_cfg: &SignerRunConfig,
) -> Result<SignedRepoResult, SignerError> {
    tokio::fs::create_dir_all(repo_root).await?;
    ensure_world_writable(repo_root);

    let mut copied_files = Vec::new();
    for src in artifact_files {
        let fname = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| SignerError::IndexFailed("invalid artifact filename".into()))?;
        let dest = repo_root.join(fname);
        let _ = tokio::fs::remove_file(&dest).await;
        tokio::fs::copy(src, &dest).await?;
        copied_files.push(fname.to_string());
    }

    let cmd = if index_cmd.trim().is_empty() {
        "sha256sum * > SHA256SUMS".to_string()
    } else {
        index_cmd.trim().to_string()
    };

    runtime
        .run_step(
            RunOptions {
                image: indexer_image.to_string(),
                step: ContainerStep {
                    name: "index-custom".into(),
                    workdir: "/repo".into(),
                    user: Some(run_cfg.run_as_user.clone()),
                    user_uid: None,
                    command: vec![
                        "sh".into(),
                        "-c".into(),
                        format!("set -eu; cd /repo && {}", cmd),
                    ],
                    env: BTreeMap::new(),
                    network_enabled: false,
                },
                mounts: vec![BindMount {
                    host_path: repo_root.to_path_buf(),
                    container_path: "/repo".into(),
                    read_only: false,
                }],
                secret_mounts: Vec::new(),
                memory_limit_mb: run_cfg.memory_limit_mb,
                cpus: None,
                timeout_secs: run_cfg.timeout_secs,
                platform: None,
            },
            None,
        )
        .await
        .map_err(|e| SignerError::IndexFailed(e.to_string()))?;

    let index_path = repo_root.join("SHA256SUMS");
    let index_sha256 = if let Ok(bytes) = tokio::fs::read(&index_path).await {
        hex::encode(Sha256::digest(&bytes))
    } else {
        let mut hasher = Sha256::new();
        for f in &copied_files {
            hasher.update(f.as_bytes());
            hasher.update(b"\n");
        }
        hex::encode(hasher.finalize())
    };

    Ok(SignedRepoResult {
        index_path,
        index_sha256,
        signed_files: copied_files,
    })
}

fn build_rpm_sign_and_index_script(
    staged_rel_paths: &[String],
    pass_args: &str,
    index_cmd: &str,
) -> String {
    let effective_index_cmd = if index_cmd.trim().is_empty() {
        "createrepo_c ."
    } else {
        index_cmd.trim()
    };
    let sign_block = if staged_rel_paths.is_empty() {
        String::new()
    } else {
        let targets = staged_rel_paths
            .iter()
            .map(|rel| shell_escape(&format!("/repo/{rel}")))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            r#"mkdir -p /tmp/gpghome && chmod 700 /tmp/gpghome
cp -a /gpgkeys/. /tmp/gpghome/
chmod -R u+rwX,go-rwx /tmp/gpghome
export GNUPGHOME=/tmp/gpghome
if ! gpg --list-secret-keys --with-colons | grep -q '^sec:'; then
  for sec in /gpgkeys/*.sec.asc /gpgkeys/*.asc; do
    [ -f "$sec" ] && gpg --batch --import "$sec" >/dev/null 2>&1 || true
  done
fi
KEY_ID=$(gpg --list-secret-keys --with-colons | awk -F: '/^fpr:/{{print $10; exit}}')
rpmsign --define "_gpg_name $KEY_ID" --define '_gpg_sign_cmd_extra_args {pass_args}' --addsign {targets}
"#,
            pass_args = pass_args.replace('\'', "'\"'\"'"),
            targets = targets,
        )
    };
    format!("set -eu\n{sign_block}cd /repo\n{effective_index_cmd}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpm_sign_script_only_signs_newly_staged_rpms() {
        let script = build_rpm_sign_and_index_script(
            &[
                "noarch/pkg-1.0-1.noarch.rpm".to_string(),
                "SRPMS/pkg-1.0-1.src.rpm".to_string(),
            ],
            "--pinentry-mode loopback --passphrase \"\"",
            "createrepo_c --update .",
        );
        assert!(
            !script.contains("find /repo"),
            "must not re-sign pre-existing RPMs in /repo: {script}"
        );
        assert!(script.contains("'/repo/noarch/pkg-1.0-1.noarch.rpm'"));
        assert!(script.contains("'/repo/SRPMS/pkg-1.0-1.src.rpm'"));
        assert!(script.contains("createrepo_c --update ."));

        let reindex_only = build_rpm_sign_and_index_script(&[], "", "createrepo_c --update .");
        assert!(!reindex_only.contains("rpmsign"));
        assert!(reindex_only.contains("createrepo_c --update ."));
    }

    #[test]
    fn discover_public_keys_finds_arbitrary_key_names_and_never_exposes_private_keys() {
        let dir = std::env::temp_dir().join(format!("buildit-signer-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("abuild")).unwrap();
        std::fs::create_dir_all(dir.join("gpg")).unwrap();
        std::fs::write(dir.join("abuild/org-release.rsa"), "PRIVATE SECRET").unwrap();
        std::fs::write(dir.join("abuild/org-release.rsa.pub"), "PUBLIC RSA KEY").unwrap();
        std::fs::write(dir.join("gpg/corp-rpm.sec.asc"), "PRIVATE GPG").unwrap();
        std::fs::write(dir.join("gpg/corp-rpm.pub.asc"), "PUBLIC GPG KEY").unwrap();

        // Simulate Kubernetes ConfigMap hidden ..data/ directory duplicate
        std::fs::create_dir_all(dir.join("..data")).unwrap();
        std::fs::write(dir.join("..data/org-release.rsa.pub"), "PUBLIC RSA KEY").unwrap();

        let keys = discover_public_keys(&dir);
        assert_eq!(keys.len(), 2);
        let apk_key = keys.iter().find(|k| k.algo == SignAlgo::AbuildRsa).unwrap();
        assert_eq!(apk_key.id, "org-release");
        assert_eq!(apk_key.public_key_pem, "PUBLIC RSA KEY");
        assert_eq!(apk_key.key_ref, "signer-secret://abuild/org-release.rsa");

        let gpg_key = keys.iter().find(|k| k.algo == SignAlgo::GpgRpm).unwrap();
        assert_eq!(gpg_key.id, "corp-rpm");
        assert_eq!(gpg_key.public_key_pem, "PUBLIC GPG KEY");
        assert!(keys.iter().all(|k| !k.public_key_pem.contains("PRIVATE")));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
