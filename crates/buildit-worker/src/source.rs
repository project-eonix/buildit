use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use buildit_core::{
    BindMount, ContainerRuntime, ContainerStep, DistroProfile, ProxyConfig, RepoBuilditManifest,
    RunOptions, RuntimeLogLine, SourcePrepOverride, WorkerLimitsConfig,
};
use sha2::{Digest, Sha256};
use tokio::process::Command;
use tokio::sync::mpsc;

#[derive(Debug, Clone)]
pub struct ClonedSource {
    pub repo_dir: PathBuf,
    pub commit_sha: Option<String>,
    pub commit_timestamp: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct PreparedSource {
    pub repo_dir: PathBuf,
    pub recipe_dir: PathBuf,
    pub commit_sha: Option<String>,
    pub source_sha256: String,
    pub extracted_deps: Vec<String>,
}

/// Clone a Git repository with full history and tags (locking the exact commit
/// SHA) without executing any repository build scripts or Makefiles on the
/// worker host. Always performing a full clone ensures branch, tag, and commit
/// SHA refs expose identical Git metadata (such as tags for `git describe`).
pub async fn clone_git_source_with_proxy(
    source_uri: &str,
    source_ref: &str,
    work_dir: &Path,
    proxy: Option<&ProxyConfig>,
    extra_no_proxy: &[&str],
) -> Result<ClonedSource> {
    let repo_dir = work_dir.join("git-repo");
    let _ = tokio::fs::remove_dir_all(&repo_dir).await;
    tokio::fs::create_dir_all(work_dir).await?;

    let proxy_envs = proxy
        .map(|p| p.env_pairs(extra_no_proxy))
        .unwrap_or_default();

    let mut full_clone = Command::new("git");
    full_clone.env("GIT_TERMINAL_PROMPT", "0");
    for (k, v) in &proxy_envs {
        full_clone.env(k, v);
    }
    let o1 = full_clone
        .args(["clone", "--tags", source_uri])
        .arg(&repo_dir)
        .output()
        .await
        .context("failed to run git clone")?;
    if !o1.status.success() {
        bail!(
            "git clone failed: {}",
            String::from_utf8_lossy(&o1.stderr).trim()
        );
    }
    let trimmed_ref = source_ref.trim();
    if !trimmed_ref.is_empty() && trimmed_ref != "HEAD" {
        let o2 = Command::new("git")
            .args(["-C", &repo_dir.to_string_lossy(), "checkout", trimmed_ref])
            .output()
            .await?;
        if !o2.status.success() {
            bail!(
                "git checkout '{trimmed_ref}' failed: {}",
                String::from_utf8_lossy(&o2.stderr).trim()
            );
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

    let ts = Command::new("git")
        .args([
            "-C",
            &repo_dir.to_string_lossy(),
            "show",
            "-s",
            "--format=%ct",
            "HEAD",
        ])
        .output()
        .await?;
    let commit_timestamp = ts
        .status
        .success()
        .then(|| {
            String::from_utf8_lossy(&ts.stdout)
                .trim()
                .parse::<i64>()
                .ok()
        })
        .flatten();

    Ok(ClonedSource {
        repo_dir,
        commit_sha,
        commit_timestamp,
    })
}

/// Resolve effective Stage 0 source preparation settings with precedence:
/// 1. `task_override` (from package metadata or build submission)
/// 2. `.buildit.yaml` in the cloned repository root
/// 3. `profile.source.{prep_cmd, recipe_subdir}`
pub fn resolve_source_prep(
    repo_dir: &Path,
    profile: &DistroProfile,
    task_override: Option<&SourcePrepOverride>,
) -> Result<SourcePrepOverride> {
    let mut out = SourcePrepOverride {
        prep_cmd: profile.source.prep_cmd.clone(),
        recipe_subdir: profile.source.recipe_subdir.clone(),
    };

    let manifest_path = repo_dir.join(".buildit.yaml");
    if manifest_path.is_file() {
        let raw = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("failed reading {}", manifest_path.display()))?;
        let manifest: RepoBuilditManifest = serde_yaml::from_str(&raw)
            .with_context(|| format!("invalid .buildit.yaml at {}", manifest_path.display()))?;
        let resolved = manifest.resolve_for(&profile.profile_key(), profile.family);
        if resolved.prep_cmd.is_some() {
            out.prep_cmd = resolved.prep_cmd;
        }
        if resolved.recipe_subdir.is_some() {
            out.recipe_subdir = resolved.recipe_subdir;
        }
    }

    if let Some(ov) = task_override {
        if ov.prep_cmd.as_deref().is_some_and(|s| !s.trim().is_empty()) {
            out.prep_cmd = ov.prep_cmd.clone();
        }
        if ov
            .recipe_subdir
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        {
            out.recipe_subdir = ov.recipe_subdir.clone();
        }
    }

    Ok(out)
}

fn validate_safe_subdir(subdir: &str) -> Result<PathBuf> {
    let rel = Path::new(subdir.trim());
    if rel.is_absolute() {
        bail!("recipe_subdir must be relative, got '{subdir}'");
    }
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(s) => clean.push(s),
            Component::CurDir => {}
            _ => bail!("unsafe path component in recipe_subdir '{subdir}'"),
        }
    }
    Ok(clean)
}

/// Prepare a cloned source tree into a recipe directory strictly inside an
/// offline sandboxed container whenever `prep_cmd` is configured.
pub async fn prepare_source_sandboxed(
    runtime: &dyn ContainerRuntime,
    sandbox_image: &str,
    cloned: &ClonedSource,
    work_dir: &Path,
    profile: &DistroProfile,
    task_override: Option<&SourcePrepOverride>,
    limits: &WorkerLimitsConfig,
) -> Result<PreparedSource> {
    let prep = resolve_source_prep(&cloned.repo_dir, profile, task_override)?;
    let prep_cmd = prep
        .prep_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let base_dir = if let Some(cmd) = prep_cmd {
        let prepared_dir = work_dir.join("prepared");
        let _ = tokio::fs::remove_dir_all(&prepared_dir).await;
        tokio::fs::create_dir_all(&prepared_dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&prepared_dir, std::fs::Permissions::from_mode(0o777));
        }

        // Copy top-level repo entries (including dotfiles) rather than `/workspace/repo/.`
        // so non-root `cp -a` never attempts `utimensat` on the `/workspace/prepared` mount root.
        let script = format!(
            "set -eu; for entry in /workspace/repo/* /workspace/repo/.[!.]* /workspace/repo/..?*; do [ -e \"$entry\" ] || [ -L \"$entry\" ] || continue; cp -a \"$entry\" /workspace/prepared/; done; cd /workspace/prepared; {cmd}"
        );
        let mut env = BTreeMap::new();
        env.insert("HOME".into(), "/tmp".into());
        env.insert("TZ".into(), "UTC".into());
        if let Some(epoch) = cloned.commit_timestamp {
            env.insert("SOURCE_DATE_EPOCH".into(), epoch.to_string());
        }
        env.insert("GIT_CONFIG_COUNT".into(), "1".into());
        env.insert("GIT_CONFIG_KEY_0".into(), "safe.directory".into());
        env.insert("GIT_CONFIG_VALUE_0".into(), "*".into());

        runtime
            .run_step(
                RunOptions {
                    image: sandbox_image.to_string(),
                    step: ContainerStep {
                        name: "stage0-prep".into(),
                        workdir: "/workspace/prepared".into(),
                        user: Some(format!(
                            "{}:{}",
                            profile.buildroot.build_uid, profile.buildroot.build_uid
                        )),
                        user_uid: Some(profile.buildroot.build_uid),
                        command: vec!["sh".into(), "-c".into(), script],
                        env,
                        network_enabled: false,
                    },
                    mounts: vec![
                        BindMount {
                            host_path: cloned.repo_dir.clone(),
                            container_path: "/workspace/repo".into(),
                            read_only: true,
                        },
                        BindMount {
                            host_path: prepared_dir.clone(),
                            container_path: "/workspace/prepared".into(),
                            read_only: false,
                        },
                    ],
                    secret_mounts: Vec::new(),
                    memory_limit_mb: limits.prep_memory_mb,
                    cpus: None,
                    timeout_secs: limits.prep_timeout_secs,
                    platform: None,
                },
                None,
            )
            .await
            .context("stage 0 sandboxed source prep failed")?;

        prepared_dir
    } else {
        cloned.repo_dir.clone()
    };

    let recipe_dir = if let Some(sub) = prep
        .recipe_subdir
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let clean = validate_safe_subdir(sub)?;
        let candidate = base_dir.join(clean);
        if !candidate.exists() {
            bail!(
                "configured recipe_subdir '{sub}' does not exist in prepared source ({})",
                candidate.display()
            );
        }
        candidate
    } else {
        base_dir
    };

    let source_sha256 = hash_dir_contents(&recipe_dir)?;
    Ok(PreparedSource {
        repo_dir: cloned.repo_dir.clone(),
        recipe_dir,
        commit_sha: cloned.commit_sha.clone(),
        source_sha256,
        extracted_deps: Vec::new(),
    })
}

/// Extract build dependencies strictly inside a sandboxed offline container/Pod
/// via `ContainerRuntime` using the profile's declarative `source.dep_extract_cmd`.
/// Never executes `.spec` `%()` macros or `APKBUILD` shell code on the Hub host!
pub async fn extract_deps_sandboxed(
    runtime: &dyn ContainerRuntime,
    sandbox_image: &str,
    recipe_dir: &Path,
    profile: &DistroProfile,
    limits: &WorkerLimitsConfig,
) -> Result<Vec<String>> {
    let driver = buildit_distro::driver_for_family(profile.family);
    let inner_cmd = profile.source.dep_extract_cmd.trim();
    if inner_cmd.is_empty() {
        return Ok(Vec::new());
    }
    let script = format!(
        "set -eu; cd /workspace/src; echo __BUILDIT_DEPS_BEGIN__; {inner_cmd}; echo __BUILDIT_DEPS_END__"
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
                    workdir: "/workspace/src".into(),
                    user: Some("65534:65534".into()),
                    user_uid: Some(65534),
                    command: vec!["sh".into(), "-c".into(), script],
                    env: BTreeMap::new(),
                    network_enabled: false,
                },
                mounts: vec![BindMount {
                    host_path: recipe_dir.to_path_buf(),
                    container_path: "/workspace/src".into(),
                    read_only: true,
                }],
                secret_mounts: Vec::new(),
                memory_limit_mb: limits.prep_memory_mb,
                cpus: None,
                timeout_secs: limits.prep_timeout_secs,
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

/// Match a relative POSIX path against a glob pattern supporting `**`, `*`, and `?`.
pub fn glob_matches(pattern: &str, rel_path: &str) -> bool {
    let pat_segs: Vec<&str> = pattern
        .trim_start_matches("./")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let path_segs: Vec<&str> = rel_path
        .trim_start_matches("./")
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match_segments(&pat_segs, &path_segs)
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    match (pat.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segments(&pat[1..], path)
                || (!path.is_empty() && match_segments(pat, &path[1..]))
        }
        (Some(p), Some(s)) => match_single_segment(p, s) && match_segments(&pat[1..], &path[1..]),
        _ => false,
    }
}

fn match_single_segment(pat: &str, text: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[derive(Debug, Clone)]
pub struct FetchedStoreSource {
    pub recipe_dir: PathBuf,
    pub file_path: PathBuf,
    pub is_srpm: bool,
}

#[derive(Debug, Clone)]
pub struct FrozenSourceArtifact {
    pub stage2_source_dir: PathBuf,
    /// `(file_path, artifact_kind)` where `artifact_kind` is `"src"` for a
    /// standard distro source package (e.g. `.src.rpm`) or `"src_bundle"` for
    /// an internal frozen source archive (never published to end-user repos).
    pub artifacts: Vec<(PathBuf, &'static str)>,
}

/// Download a `store://` source artifact from the Hub task endpoint into
/// `work_dir/uploaded-source/`, safely validating and extracting tar archives.
pub async fn fetch_store_source(
    client: &reqwest::Client,
    hub_base_url: &str,
    task_id: &str,
    token: Option<&str>,
    work_dir: &Path,
) -> Result<FetchedStoreSource> {
    let dest_dir = work_dir.join("uploaded-source");
    let _ = tokio::fs::remove_dir_all(&dest_dir).await;
    tokio::fs::create_dir_all(&dest_dir).await?;

    let url = format!(
        "{}/api/v1/tasks/{task_id}/source",
        hub_base_url.trim_end_matches('/')
    );
    let mut req = client.get(&url);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("failed to fetch source from {url}"))?;
    if !resp.status().is_success() {
        bail!("failed to fetch task source: HTTP {}", resp.status());
    }
    let raw_name = resp
        .headers()
        .get("x-buildit-source-filename")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("source.bin");
    let safe_name: String = raw_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'))
        .collect();
    if safe_name.is_empty() {
        bail!("hub returned empty source filename");
    }
    let bytes = resp.bytes().await?;
    let file_path = dest_dir.join(&safe_name);
    tokio::fs::write(&file_path, &bytes).await?;

    let lower = safe_name.to_ascii_lowercase();
    if lower.ends_with(".src.rpm") {
        return Ok(FetchedStoreSource {
            recipe_dir: dest_dir,
            file_path,
            is_srpm: true,
        });
    }

    if lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tar")
    {
        let list_out = Command::new("tar")
            .arg("-tf")
            .arg(&file_path)
            .output()
            .await
            .context("failed to inspect source archive")?;
        if !list_out.status.success() {
            bail!(
                "invalid source archive '{}': {}",
                safe_name,
                String::from_utf8_lossy(&list_out.stderr).trim()
            );
        }
        for line in String::from_utf8_lossy(&list_out.stdout).lines() {
            let p = Path::new(line.trim());
            if p.is_absolute()
                || p.components()
                    .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
            {
                bail!("unsafe path entry in source archive: '{line}'");
            }
        }
        let extracted = dest_dir.join("extracted");
        tokio::fs::create_dir_all(&extracted).await?;
        let ex_out = Command::new("tar")
            .arg("-xf")
            .arg(&file_path)
            .arg("-C")
            .arg(&extracted)
            .output()
            .await
            .context("failed to extract source archive")?;
        if !ex_out.status.success() {
            bail!(
                "failed to extract source archive '{}': {}",
                safe_name,
                String::from_utf8_lossy(&ex_out.stderr).trim()
            );
        }
        return Ok(FetchedStoreSource {
            recipe_dir: extracted,
            file_path,
            is_srpm: false,
        });
    }

    bail!("unsupported uploaded source archive format: '{safe_name}'");
}

/// Optional Stage 0 source-fetch command (e.g., `spectool -g` or
/// `abuild fetch && abuild verify`) for repos referencing remote `Source`/`source=` URLs.
pub async fn run_fetch_cmd_sandboxed(
    runtime: &dyn ContainerRuntime,
    sandbox_image: &str,
    recipe_dir: &Path,
    profile: &DistroProfile,
    source_date_epoch: Option<i64>,
    limits: &WorkerLimitsConfig,
) -> Result<()> {
    let Some(fetch_cmd) = profile
        .source
        .fetch_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let mut env = BTreeMap::new();
    env.insert("HOME".into(), "/tmp".into());
    env.insert("TZ".into(), "UTC".into());
    if let Some(epoch) = source_date_epoch {
        env.insert("SOURCE_DATE_EPOCH".into(), epoch.to_string());
    }
    runtime
        .run_step(
            RunOptions {
                image: sandbox_image.to_string(),
                step: ContainerStep {
                    name: "stage0-fetch".into(),
                    workdir: "/workspace/src".into(),
                    user: Some(format!(
                        "{}:{}",
                        profile.buildroot.build_uid, profile.buildroot.build_uid
                    )),
                    user_uid: Some(profile.buildroot.build_uid),
                    command: vec![
                        "sh".into(),
                        "-c".into(),
                        format!("set -eu; cd /workspace/src; {fetch_cmd}"),
                    ],
                    env,
                    network_enabled: true,
                },
                mounts: vec![BindMount {
                    host_path: recipe_dir.to_path_buf(),
                    container_path: "/workspace/src".into(),
                    read_only: false,
                }],
                secret_mounts: Vec::new(),
                memory_limit_mb: limits.prep_memory_mb,
                cpus: None,
                timeout_secs: limits.prep_timeout_secs,
                platform: None,
            },
            None,
        )
        .await
        .context("stage 0 sandboxed source fetch failed")?;
    Ok(())
}

/// Freeze a prepared recipe directory into a canonical source artifact.
///
/// - When `profile.source.package_cmd` is set (e.g. RPM `rpmbuild -bs`), runs it
///   offline inside the sandbox container and returns the resulting source
///   package(s) (e.g. `.src.rpm`, `kind = "src"`) as the sole Stage 2 input.
/// - Otherwise (e.g. Alpine/APK, which has no `.src.apk`), archives `recipe_dir`
///   into a deterministic internal `source-bundle.tar.gz` (`kind = "src_bundle"`,
///   never signed or published to end-user repositories) and passes `recipe_dir`
///   through to Stage 2.
pub async fn freeze_source_artifact(
    runtime: &dyn ContainerRuntime,
    sandbox_image: &str,
    recipe_dir: &Path,
    work_dir: &Path,
    profile: &DistroProfile,
    source_date_epoch: Option<i64>,
    limits: &WorkerLimitsConfig,
) -> Result<FrozenSourceArtifact> {
    let package_cmd = profile
        .source
        .package_cmd
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(cmd) = package_cmd {
        let srcout_dir = work_dir.join("srcout");
        let stage2_dir = work_dir.join("stage2-src");
        let _ = tokio::fs::remove_dir_all(&srcout_dir).await;
        let _ = tokio::fs::remove_dir_all(&stage2_dir).await;
        tokio::fs::create_dir_all(&srcout_dir).await?;
        tokio::fs::create_dir_all(&stage2_dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&srcout_dir, std::fs::Permissions::from_mode(0o777));
        }

        let mut env = profile.build.env.clone();
        env.insert("RPMBUILD_TOPDIR".into(), "/tmp/rpmbuild".into());
        env.insert("OUT_DIR".into(), "/workspace/srcout".into());
        env.entry("TZ".into()).or_insert_with(|| "UTC".into());
        env.entry("BUILDIT_BUILDHOST".into())
            .or_insert_with(|| "buildit".into());
        if let Some(epoch) = source_date_epoch {
            env.entry("SOURCE_DATE_EPOCH".into())
                .or_insert_with(|| epoch.to_string());
        }

        let rpm_macros_prefix = if matches!(profile.family, buildit_core::DistroFamily::Rpm) {
            "mkdir -p /tmp/buildit-home; \
             if [ -f \"${HOME:-/nonexistent}/.rpmmacros\" ] && [ \"${HOME:-}\" != \"/tmp/buildit-home\" ]; then \
               cp \"${HOME}/.rpmmacros\" /tmp/buildit-home/.rpmmacros; \
             fi; \
             if [ -n \"${BUILDIT_BUILDHOST:-}\" ]; then \
               printf '%%_buildhost %s\\n' \"$BUILDIT_BUILDHOST\" >> /tmp/buildit-home/.rpmmacros; \
             fi; \
             if [ -n \"${SOURCE_DATE_EPOCH:-}\" ]; then \
               export SOURCE_DATE_EPOCH; \
               printf '%%clamp_mtime_to_source_date_epoch 1\\n%%use_source_date_epoch_as_buildtime 1\\n%%source_date_epoch_from_changelog 0\\n' >> /tmp/buildit-home/.rpmmacros; \
             fi; \
             export HOME=/tmp/buildit-home; "
        } else {
            ""
        };
        let script = format!(
            "set -eu; mkdir -p /workspace/srcout /tmp/rpmbuild/{{BUILD,BUILDROOT,RPMS,SOURCES,SPECS,SRPMS}}; \
             export RPMBUILD_TOPDIR=/tmp/rpmbuild OUT_DIR=/workspace/srcout; \
             {rpm_macros_prefix}cd /workspace/src; \
             {cmd}"
        );

        runtime
            .run_step(
                RunOptions {
                    image: sandbox_image.to_string(),
                    step: ContainerStep {
                        name: "stage0-package-src".into(),
                        workdir: "/workspace/src".into(),
                        user: Some(format!(
                            "{}:{}",
                            profile.buildroot.build_uid, profile.buildroot.build_uid
                        )),
                        user_uid: Some(profile.buildroot.build_uid),
                        command: vec!["bash".into(), "-lc".into(), script],
                        env,
                        network_enabled: false,
                    },
                    mounts: vec![
                        BindMount {
                            host_path: recipe_dir.to_path_buf(),
                            container_path: "/workspace/src".into(),
                            read_only: true,
                        },
                        BindMount {
                            host_path: srcout_dir.clone(),
                            container_path: "/workspace/srcout".into(),
                            read_only: false,
                        },
                    ],
                    secret_mounts: Vec::new(),
                    memory_limit_mb: limits.prep_memory_mb,
                    cpus: None,
                    timeout_secs: limits.prep_timeout_secs,
                    platform: None,
                },
                None,
            )
            .await
            .context("stage 0 sandboxed source packaging failed")?;

        let collected = collect_files_with_globs(&srcout_dir, &profile.source.source_artifact_globs);
        if collected.is_empty() {
            bail!("stage 0 source package_cmd produced zero matching source artifacts");
        }
        let mut artifacts = Vec::new();
        for src_path in collected {
            let fname = src_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("source.bin");
            let dest = stage2_dir.join(fname);
            tokio::fs::copy(&src_path, &dest).await?;
            let kind = if fname.to_ascii_lowercase().ends_with(".src.rpm") {
                "src"
            } else {
                "src_bundle"
            };
            artifacts.push((dest, kind));
        }
        return Ok(FrozenSourceArtifact {
            stage2_source_dir: stage2_dir,
            artifacts,
        });
    }

    // Fallback: freeze recipe_dir into a deterministic internal source bundle
    // (never published to end-user package repositories).
    let frozen_dir = work_dir.join("frozen-src");
    let _ = tokio::fs::remove_dir_all(&frozen_dir).await;
    tokio::fs::create_dir_all(&frozen_dir).await?;
    let bundle_path = frozen_dir.join("source-bundle.tar.gz");
    let epoch = source_date_epoch.unwrap_or(0);
    create_deterministic_tar_gz(recipe_dir, &bundle_path, epoch).await?;

    Ok(FrozenSourceArtifact {
        stage2_source_dir: recipe_dir.to_path_buf(),
        artifacts: vec![(bundle_path, "src_bundle")],
    })
}

async fn create_deterministic_tar_gz(
    src_dir: &Path,
    out_path: &Path,
    epoch: i64,
) -> Result<()> {
    let ver = Command::new("tar").arg("--version").output().await?;
    let is_gnu = String::from_utf8_lossy(&ver.stdout).contains("GNU tar");
    let script = if is_gnu {
        format!(
            "set -eu; tar --sort=name --mtime='@{epoch}' --owner=0 --group=0 --numeric-owner -cf - -C \"$1\" . | gzip -n > \"$2\""
        )
    } else {
        "set -eu; tar -cf - -C \"$1\" . | gzip -n > \"$2\"".to_string()
    };
    let out = Command::new("sh")
        .args(["-c", &script, "sh"])
        .arg(src_dir)
        .arg(out_path)
        .output()
        .await
        .context("failed to create frozen source bundle")?;
    if !out.status.success() {
        bail!(
            "failed to create frozen source bundle: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

/// Recursively collect built artifacts from `out_dir` using the profile's
/// declarative `build.artifact_globs` (always excluding build metadata/index files).
pub fn collect_package_artifacts(out_dir: &Path, profile: &DistroProfile) -> Vec<PathBuf> {
    collect_files_with_globs(out_dir, &profile.build.artifact_globs)
}

fn collect_files_with_globs(root_dir: &Path, raw_globs: &[String]) -> Vec<PathBuf> {
    let mut all_files = Vec::new();
    walk_collect(root_dir, &mut all_files);

    let globs: Vec<&str> = raw_globs
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    let mut found: Vec<PathBuf> = all_files
        .into_iter()
        .filter(|p| {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name == "APKINDEX.tar.gz" || name == "buildit-manifest.json" {
                return false;
            }
            if globs.is_empty() {
                return true;
            }
            let rel = p
                .strip_prefix(root_dir)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            globs.iter().any(|g| glob_matches(g, &rel))
        })
        .collect();
    found.sort();
    found
}

fn walk_collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_collect(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn hash_dir_contents(dir: &Path) -> Result<String> {
    let mut files = Vec::new();
    walk_collect(dir, &mut files);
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use buildit_core::{
        BuildConfig, BuildrootConfig, BuildrootMode, DistroFamily, ImageBuildSpec, RepoConfig,
        RepositoryDef, RuntimeError, SignAlgo, SourceConfig,
    };

    use super::*;

    fn sample_profile(family: DistroFamily, globs: Vec<&str>, dep_cmd: &str) -> DistroProfile {
        DistroProfile {
            id: "testos".into(),
            version: "1".into(),
            family,
            display_name: "TestOS 1".into(),
            arches: vec!["x86_64".into()],
            buildroot: BuildrootConfig {
                mode: BuildrootMode::RepoScratch,
                bootstrap_image: Some("example.com/testos:1".into()),
                base_image_digests: BTreeMap::new(),
                base_packages: vec!["base".into()],
                package_manager: None,
                bootstrap_cmd: None,
                install_deps_cmd: None,
                inventory_cmd: None,
                build_uid: 1000,
            },
            repositories: vec![RepositoryDef {
                name: "main".into(),
                url_template: "https://repo.example.com/{version}/{arch}".into(),
                enabled: true,
                mutability: Default::default(),
                sync_policy: None,
            }],
            source: SourceConfig {
                recipe_file: "BUILD.sh".into(),
                dep_extract_cmd: dep_cmd.into(),
                prep_cmd: Some("echo profile-prep".into()),
                recipe_subdir: Some("profile-dir".into()),
                fetch_cmd: None,
                package_cmd: None,
                source_artifact_globs: Vec::new(),
            },
            build: BuildConfig {
                user: "builder".into(),
                cmd: "true".into(),
                artifact_globs: globs.into_iter().map(ToString::to_string).collect(),
                env: BTreeMap::new(),
            },
            repo: RepoConfig {
                index_cmd: "true".into(),
                sign_algo: SignAlgo::None,
            },
        }
    }

    #[test]
    fn glob_matcher_handles_nested_and_top_level_patterns() {
        assert!(glob_matches("**/*.apk", "aarch64/foo-1.0-r0.apk"));
        assert!(glob_matches("**/*.apk", "foo-1.0-r0.apk"));
        assert!(glob_matches("RPMS/**/*.rpm", "RPMS/x86_64/foo-1.0-1.x86_64.rpm"));
        assert!(!glob_matches("RPMS/**/*.rpm", "SRPMS/foo-1.0-1.src.rpm"));
        assert!(glob_matches("out/**/*", "out/bin/pkg.tar.zst"));
        assert!(glob_matches("*.deb", "pkg_1.0_amd64.deb"));
    }

    #[test]
    fn collect_package_artifacts_honors_profile_globs() {
        let dir = std::env::temp_dir().join(format!("buildit-glob-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("RPMS/x86_64")).unwrap();
        std::fs::create_dir_all(dir.join("SRPMS")).unwrap();
        std::fs::create_dir_all(dir.join("misc")).unwrap();
        std::fs::write(dir.join("RPMS/x86_64/app-1.0-1.x86_64.rpm"), b"rpm").unwrap();
        std::fs::write(dir.join("SRPMS/app-1.0-1.src.rpm"), b"srpm").unwrap();
        std::fs::write(dir.join("misc/ignored.txt"), b"txt").unwrap();
        std::fs::write(dir.join("buildit-manifest.json"), b"{}").unwrap();

        let profile = sample_profile(DistroFamily::Rpm, vec!["RPMS/**/*.rpm", "SRPMS/**/*.rpm"], "true");
        let found = collect_package_artifacts(&dir, &profile);
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|p| p.extension().and_then(|e| e.to_str()) == Some("rpm")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_source_prep_applies_task_then_manifest_then_profile_precedence() {
        let dir = std::env::temp_dir().join(format!("buildit-prep-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(".buildit.yaml"),
            r#"
prep_cmd: "echo repo-default"
recipe_subdir: "repo-sub"
distros:
  rpm:
    prep_cmd: "echo repo-rpm"
    recipe_subdir: "dist/rpm"
"#,
        )
        .unwrap();

        let profile = sample_profile(DistroFamily::Rpm, vec![], "true");
        let from_manifest = resolve_source_prep(&dir, &profile, None).unwrap();
        assert_eq!(from_manifest.prep_cmd.as_deref(), Some("echo repo-rpm"));
        assert_eq!(from_manifest.recipe_subdir.as_deref(), Some("dist/rpm"));

        let task_ov = SourcePrepOverride {
            prep_cmd: Some("echo task-override".into()),
            recipe_subdir: None,
        };
        let merged = resolve_source_prep(&dir, &profile, Some(&task_ov)).unwrap();
        assert_eq!(merged.prep_cmd.as_deref(), Some("echo task-override"));
        assert_eq!(merged.recipe_subdir.as_deref(), Some("dist/rpm"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct CaptureRuntime {
        commands: Arc<Mutex<Vec<String>>>,
        stdout_lines: Vec<String>,
    }

    #[async_trait]
    impl ContainerRuntime for CaptureRuntime {
        fn kind(&self) -> &'static str {
            "capture"
        }
        async fn image_exists_local(&self, _: &str) -> Result<bool, RuntimeError> {
            Ok(true)
        }
        async fn build_image(
            &self,
            _: ImageBuildSpec,
            _: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<String, RuntimeError> {
            Ok("sha256:mock".into())
        }
        async fn run_step(
            &self,
            opts: RunOptions,
            log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<(), RuntimeError> {
            assert!(!opts.step.network_enabled);
            self.commands
                .lock()
                .unwrap()
                .push(opts.step.command.join(" "));
            if let Some(tx) = log_tx {
                for line in &self.stdout_lines {
                    let _ = tx
                        .send(RuntimeLogLine {
                            stream: "stdout".into(),
                            line: line.clone(),
                        })
                        .await;
                }
            }
            Ok(())
        }
        async fn pull_image(&self, _: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn push_image(&self, _: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn tag_image(&self, _: &str, _: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn remove_image(&self, _: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn extract_deps_sandboxed_runs_profile_dep_extract_cmd_for_custom_family() {
        let rt = CaptureRuntime {
            commands: Arc::new(Mutex::new(Vec::new())),
            stdout_lines: vec![
                "__BUILDIT_DEPS_BEGIN__".into(),
                "libfoo-dev".into(),
                "cmake".into(),
                "__BUILDIT_DEPS_END__".into(),
            ],
        };
        let profile = sample_profile(DistroFamily::Custom, vec![], "cat BUILD.deps");
        let deps = extract_deps_sandboxed(
            &rt,
            "example.com/custom:1",
            Path::new("/tmp"),
            &profile,
            &WorkerLimitsConfig::default(),
        )
        .await
        .unwrap();
        assert_eq!(deps, vec!["cmake", "libfoo-dev"]);
        let cmds = rt.commands.lock().unwrap();
        assert!(cmds[0].contains("cat BUILD.deps"));
    }

    #[tokio::test]
    async fn clone_git_source_preserves_tags_and_timestamp_for_branch_and_sha() {
        let base = std::env::temp_dir().join(format!("buildit-clone-test-{}", uuid::Uuid::new_v4()));
        let origin = base.join("origin");
        std::fs::create_dir_all(&origin).unwrap();

        let run_git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(&origin)
                .args(args)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_AUTHOR_DATE", "1700000000 +0000")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_DATE", "1700000000 +0000")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };

        run_git(&["init", "-b", "main"]);
        std::fs::write(origin.join("README.md"), "hello\n").unwrap();
        run_git(&["add", "README.md"]);
        run_git(&["commit", "-m", "initial"]);
        run_git(&["tag", "v0.1.0"]);
        let sha = run_git(&["rev-parse", "HEAD"]);

        let uri = format!("file://{}", origin.display());
        let branch_clone =
            clone_git_source_with_proxy(&uri, "main", &base.join("w-branch"), None, &[])
                .await
                .unwrap();
        let sha_clone =
            clone_git_source_with_proxy(&uri, &sha, &base.join("w-sha"), None, &[])
                .await
                .unwrap();

        assert_eq!(branch_clone.commit_sha.as_deref(), Some(sha.as_str()));
        assert_eq!(sha_clone.commit_sha.as_deref(), Some(sha.as_str()));
        assert_eq!(branch_clone.commit_timestamp, Some(1_700_000_000));
        assert_eq!(sha_clone.commit_timestamp, Some(1_700_000_000));

        let describe = |dir: &Path| {
            let out = std::process::Command::new("git")
                .arg("-C")
                .arg(dir)
                .args(["describe", "--tags", "--exact-match"])
                .output()
                .unwrap();
            assert!(out.status.success());
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        assert_eq!(describe(&branch_clone.repo_dir), "v0.1.0");
        assert_eq!(describe(&sha_clone.repo_dir), "v0.1.0");

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn freeze_source_artifact_creates_internal_src_bundle_when_no_package_cmd() {
        let base =
            std::env::temp_dir().join(format!("buildit-bundle-test-{}", uuid::Uuid::new_v4()));
        let recipe = base.join("recipe");
        std::fs::create_dir_all(&recipe).unwrap();
        std::fs::write(recipe.join("APKBUILD"), "pkgname=demo\n").unwrap();

        let rt = CaptureRuntime {
            commands: Arc::new(Mutex::new(Vec::new())),
            stdout_lines: Vec::new(),
        };
        let profile = sample_profile(DistroFamily::Apk, vec!["**/*.apk"], "true");
        let frozen = freeze_source_artifact(
            &rt,
            "example.com/alpine:3.24",
            &recipe,
            &base.join("work"),
            &profile,
            Some(1_700_000_000),
            &WorkerLimitsConfig::default(),
        )
        .await
        .unwrap();

        assert_eq!(frozen.stage2_source_dir, recipe);
        assert_eq!(frozen.artifacts.len(), 1);
        assert_eq!(frozen.artifacts[0].1, "src_bundle");
        assert!(frozen.artifacts[0].0.ends_with("source-bundle.tar.gz"));
        assert!(frozen.artifacts[0].0.is_file());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn stage0_prep_copies_entries_without_touching_mount_root_attrs() {
        let base =
            std::env::temp_dir().join(format!("buildit-prep-copy-test-{}", uuid::Uuid::new_v4()));
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "hello\n").unwrap();

        let rt = CaptureRuntime {
            commands: Arc::new(Mutex::new(Vec::new())),
            stdout_lines: Vec::new(),
        };
        let mut profile = sample_profile(DistroFamily::Rpm, vec!["**/*.rpm"], "true");
        profile.source.recipe_subdir = None;
        let cloned = ClonedSource {
            repo_dir: repo,
            commit_sha: Some("deadbeef".into()),
            commit_timestamp: Some(1_700_000_000),
        };
        let prep_override = SourcePrepOverride {
            prep_cmd: Some("echo prep-ok".into()),
            recipe_subdir: None,
        };
        let _ = prepare_source_sandboxed(
            &rt,
            "example.com/fedora:44",
            &cloned,
            &base.join("work"),
            &profile,
            Some(&prep_override),
            &WorkerLimitsConfig::default(),
        )
        .await
        .unwrap();

        let cmds = rt.commands.lock().unwrap();
        assert_eq!(cmds.len(), 1);
        let script = &cmds[0];
        assert!(!script.contains("cp -a /workspace/repo/. /workspace/prepared/"));
        assert!(script.contains("/workspace/repo/.[!.]*"));
        assert!(script.contains("echo prep-ok"));

        let _ = std::fs::remove_dir_all(&base);
    }
}
