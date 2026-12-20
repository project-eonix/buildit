use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use buildit_core::{
    BindMount, ContainerRuntime, ContainerStep, DistroFamily, DistroProfile, ProxyConfig,
    RunOptions, RuntimeLogLine,
};
use sha2::{Digest, Sha256};
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct PreparedSource {
    pub repo_dir: PathBuf,
    pub recipe_dir: PathBuf,
    pub commit_sha: Option<String>,
    pub source_sha256: String,
    pub extracted_deps: Vec<String>,
}

/// Clone a Git repository (locking the exact commit SHA) and normalize its recipe directory.
/// Supports both:
/// - Standard top-level `APKBUILD` / `*.spec`
/// - `dist/Makefile` packaging layouts (such as `https://git.example.com/org/samplepkg`!)
pub async fn clone_and_prepare_git_source(
    source_uri: &str,
    source_ref: &str,
    profile: &DistroProfile,
    work_dir: &Path,
) -> Result<PreparedSource> {
    clone_and_prepare_git_source_with_proxy(source_uri, source_ref, profile, work_dir, None, &[])
        .await
}

/// Clone a Git repository using an optional outbound proxy configuration and
/// normalize its recipe directory.
pub async fn clone_and_prepare_git_source_with_proxy(
    source_uri: &str,
    source_ref: &str,
    profile: &DistroProfile,
    work_dir: &Path,
    proxy: Option<&ProxyConfig>,
    extra_no_proxy: &[&str],
) -> Result<PreparedSource> {
    let repo_dir = work_dir.join("git-repo");
    let _ = tokio::fs::remove_dir_all(&repo_dir).await;
    tokio::fs::create_dir_all(work_dir).await?;

    let proxy_envs = proxy
        .map(|p| p.env_pairs(extra_no_proxy))
        .unwrap_or_default();

    let mut clone = Command::new("git");
    clone.env("GIT_TERMINAL_PROMPT", "0");
    for (k, v) in &proxy_envs {
        clone.env(k, v);
    }
    clone.args(["clone", "--depth", "1"]);
    if !source_ref.is_empty() && source_ref != "HEAD" {
        clone.args(["--branch", source_ref]);
    }
    clone.arg(source_uri).arg(&repo_dir);
    let out = clone.output().await.context("failed to run git clone")?;
    if !out.status.success() {
        // Retry with full fetch+checkout for bare commit SHAs
        let _ = tokio::fs::remove_dir_all(&repo_dir).await;
        let mut full_clone = Command::new("git");
        full_clone.env("GIT_TERMINAL_PROMPT", "0");
        for (k, v) in &proxy_envs {
            full_clone.env(k, v);
        }
        let o1 = full_clone
            .args(["clone", source_uri])
            .arg(&repo_dir)
            .output()
            .await?;
        if !o1.status.success() {
            bail!(
                "git clone failed: {}",
                String::from_utf8_lossy(&o1.stderr).trim()
            );
        }
        if !source_ref.is_empty() {
            let o2 = Command::new("git")
                .args(["-C", &repo_dir.to_string_lossy(), "checkout", source_ref])
                .output()
                .await?;
            if !o2.status.success() {
                bail!(
                    "git checkout '{source_ref}' failed: {}",
                    String::from_utf8_lossy(&o2.stderr).trim()
                );
            }
        }
    }

    let rev = Command::new("git")
        .args(["-C", &repo_dir.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .await?;
    let commit_sha = rev
        .status
        .success()
        .then(|| String::from_utf8_lossy(&rev.stdout).trim().to_string());

    let recipe_dir = prepare_recipe_layout(&repo_dir, profile, &proxy_envs).await?;
    let source_sha256 = hash_dir_contents(&recipe_dir)?;

    Ok(PreparedSource {
        repo_dir,
        recipe_dir,
        commit_sha,
        source_sha256,
        extracted_deps: Vec::new(),
    })
}

async fn prepare_recipe_layout(
    repo_dir: &Path,
    profile: &DistroProfile,
    proxy_envs: &[(&'static str, String)],
) -> Result<PathBuf> {
    match profile.family {
        DistroFamily::Apk => {
            if repo_dir.join("APKBUILD").exists() {
                return Ok(repo_dir.to_path_buf());
            }
            if repo_dir.join("dist/Makefile").exists() {
                let mut cmd = Command::new("make");
                for (k, v) in proxy_envs {
                    cmd.env(k, v);
                }
                let out = cmd
                    .args(["-C", &repo_dir.join("dist").to_string_lossy(), "alpine-prep"])
                    .output()
                    .await?;
                if !out.status.success() {
                    bail!(
                        "make alpine-prep failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                return Ok(repo_dir.join("dist/build/alpine"));
            }
            Ok(repo_dir.to_path_buf())
        }
        DistroFamily::Rpm => {
            if has_spec_file(repo_dir) {
                return Ok(repo_dir.to_path_buf());
            }
            if repo_dir.join("dist/Makefile").exists() {
                let mut cmd = Command::new("make");
                for (k, v) in proxy_envs {
                    cmd.env(k, v);
                }
                let out = cmd
                    .args(["-C", &repo_dir.join("dist").to_string_lossy(), "fedora-prep"])
                    .output()
                    .await?;
                if !out.status.success() {
                    bail!(
                        "make fedora-prep failed: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                return Ok(repo_dir.join("dist/build/rpmbuild"));
            }
            Ok(repo_dir.to_path_buf())
        }
        DistroFamily::Custom => Ok(repo_dir.to_path_buf()),
    }
}

fn has_spec_file(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .ok()
        .is_some_and(|entries| {
            entries
                .flatten()
                .any(|e| e.path().extension().and_then(|s| s.to_str()) == Some("spec"))
        })
}

/// Extract build dependencies strictly inside a sandboxed offline container/Pod
/// via `ContainerRuntime`. Never executes `.spec` `%()` macros or `APKBUILD`
/// shell code on the Hub host!
pub async fn extract_deps_sandboxed(
    runtime: &dyn ContainerRuntime,
    sandbox_image: &str,
    recipe_dir: &Path,
    profile: &DistroProfile,
) -> Result<Vec<String>> {
    let driver = buildit_distro::driver_for_family(profile.family);
    let inner_script = match profile.family {
        DistroFamily::Rpm => {
            "if [ -d /specs/SPECS ]; then rpmspec -q --buildrequires --srpm /specs/SPECS/*.spec; else rpmspec -q --buildrequires --srpm /specs/*.spec; fi"
        }
        DistroFamily::Apk => {
            "if [ -f /specs/APKBUILD ]; then sh -c '. /specs/APKBUILD && printf \"%s\\n\" ${makedepends:-} ${checkdepends:-}'; fi"
        }
        DistroFamily::Custom => "true",
    };
    let script = format!(
        "set -eu; echo __BUILDIT_DEPS_BEGIN__; {inner_script}; echo __BUILDIT_DEPS_END__"
    );

    let (tx, mut rx) = mpsc::channel::<RuntimeLogLine>(256);
    let collect = tokio::spawn(async move {
        let mut inside = false;
        let mut stdout = String::new();
        while let Some(item) = rx.recv().await {
            if item.stream == "stdout" {
                let trimmed = item.line.trim();
                if trimmed == "__BUILDIT_DEPS_BEGIN__" {
                    inside = true;
                    continue;
                }
                if trimmed == "__BUILDIT_DEPS_END__" {
                    inside = false;
                    continue;
                }
                if inside {
                    stdout.push_str(&item.line);
                    stdout.push('\n');
                }
            }
        }
        stdout
    });

    runtime
        .run_step(
            RunOptions {
                image: sandbox_image.to_string(),
                step: ContainerStep {
                    name: "stage0-deps".into(),
                    workdir: "/specs".into(),
                    user: Some("65534:65534".into()),
                    command: vec!["sh".into(), "-c".into(), script],
                    env: BTreeMap::new(),
                    network_enabled: false,
                },
                mounts: vec![BindMount {
                    host_path: recipe_dir.to_path_buf(),
                    container_path: "/specs".into(),
                    read_only: true,
                }],
                secret_mounts: Vec::new(),
                memory_limit_mb: Some(512),
                cpus: None,
                timeout_secs: 180,
                platform: None,
            },
            Some(tx),
        )
        .await
        .context("stage 0 sandboxed dep extraction failed")?;

    let stdout = collect.await.unwrap_or_default();
    Ok(driver.parse_dep_output(&stdout))
}

/// Classify an artifact filename into `pkg`, `debug`, `src`, `manifest`, or `log`.
pub fn classify_artifact_kind(filename: &str) -> &'static str {
    let lower = filename.to_ascii_lowercase();
    if lower.contains("-debuginfo")
        || lower.contains("-debugsource")
        || lower.contains("-dbg-")
        || lower.contains("-dbg.")
    {
        "debug"
    } else if lower.ends_with(".src.rpm")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tgz")
    {
        "src"
    } else if lower.ends_with(".json") {
        "manifest"
    } else if lower.ends_with(".log") {
        "log"
    } else {
        "pkg"
    }
}

/// Recursively collect built package, debuginfo, and source archive files.
pub fn collect_package_artifacts(out_dir: &Path, profile: &DistroProfile) -> Vec<PathBuf> {
    let exts: &[&str] = match profile.family {
        DistroFamily::Apk => &["apk", "gz", "xz", "zst"],
        DistroFamily::Rpm => &["rpm", "gz", "xz", "zst"],
        DistroFamily::Custom => &[],
    };
    let mut found = Vec::new();
    walk_collect(out_dir, exts, &mut found);
    found.retain(|p| {
        let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name == "APKINDEX.tar.gz" {
            return false;
        }
        if name.ends_with(".gz") || name.ends_with(".xz") || name.ends_with(".zst") {
            return name.ends_with(".tar.gz")
                || name.ends_with(".tar.xz")
                || name.ends_with(".tar.zst");
        }
        true
    });
    found.sort();
    found
}

fn walk_collect(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_collect(&path, exts, out);
        } else if exts.is_empty()
            || path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| exts.contains(&e))
        {
            out.push(path);
        }
    }
}

fn hash_dir_contents(dir: &Path) -> Result<String> {
    let mut files = Vec::new();
    walk_collect(dir, &[], &mut files);
    files.sort();
    let mut hasher = Sha256::new();
    for path in files {
        let rel = path.strip_prefix(dir).unwrap_or(&path);
        hasher.update(rel.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        if let Ok(bytes) = std::fs::read(&path) {
            hasher.update(&bytes);
        }
        hasher.update(b"\0");
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}
