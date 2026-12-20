use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use buildit_core::{
    BaseEnvCacheSpec, BindMount, BuildContext, BuildManifest, CompileCacheConfig,
    CompileCacheMode, ContainerRuntime, ContainerStep, DistroDriver, DistroProfile,
    ENV_KEY_SCHEMA_VERSION, EnvCacheSpec, ImageBuildSpec, InstalledPackage, InternalRepoDef,
    RunOptions, RuntimeLogLine, WorkerLimitsConfig, format_oci_ref,
};
use buildit_distro::driver_for_family;
use buildit_storage::{OciRegistryClient, oci_platform_for_arch};
use chrono::Utc;
use tokio::sync::mpsc;
use tracing::info;

#[derive(Debug, Clone)]
pub struct PipelinePlan {
    pub base_spec: BaseEnvCacheSpec,
    pub env_spec: EnvCacheSpec,
    pub base_env_key: String,
    pub env_key: String,
    pub base_image_ref: String,
    pub buildroot_image_ref: String,
    pub base_dockerfile: String,
    pub buildroot_dockerfile: String,
}

/// Pure planning step: compute deterministic base/buildroot cache keys, OCI refs, and Dockerfiles.
pub fn build_pipeline_plan(
    profile: &DistroProfile,
    arch: &str,
    repo_snapshot_id: &str,
    registry: &str,
    resolved_deps: &[String],
    env_flags: BTreeMap<String, String>,
) -> Result<PipelinePlan> {
    build_pipeline_plan_with_repos(
        profile,
        arch,
        repo_snapshot_id,
        repo_snapshot_id,
        registry,
        resolved_deps,
        Vec::new(),
        env_flags,
    )
}

/// Dual-layer planning step decoupling external `base_repo_snapshot_id` from
/// full `repo_snapshot_id` (external + internal tag chain).
#[allow(clippy::too_many_arguments)]
pub fn build_pipeline_plan_with_repos(
    profile: &DistroProfile,
    arch: &str,
    base_repo_snapshot_id: &str,
    repo_snapshot_id: &str,
    registry: &str,
    resolved_deps: &[String],
    internal_repos: Vec<InternalRepoDef>,
    env_flags: BTreeMap<String, String>,
) -> Result<PipelinePlan> {
    let driver = driver_for_family(profile.family);
    let base_snap = if base_repo_snapshot_id.is_empty() {
        repo_snapshot_id
    } else {
        base_repo_snapshot_id
    };
    let base_spec =
        BaseEnvCacheSpec::from_profile(profile, arch, base_snap, driver.driver_version());
    let base_env_key = base_spec.compute_key();
    let env_spec = EnvCacheSpec::from_base_deps_and_repos(
        &base_spec,
        repo_snapshot_id,
        resolved_deps,
        internal_repos,
        env_flags,
    );
    let env_key = env_spec.compute_key();

    let profile_key = profile.profile_key();
    let base_image_ref = format_oci_ref(
        registry,
        &profile_key,
        arch,
        &format!("base-{}", &base_env_key[..16]),
    );
    let buildroot_image_ref = format_oci_ref(registry, &profile_key, arch, &env_key[..16]);

    let base_dockerfile = driver.render_base_dockerfile(&base_spec, profile)?;
    let buildroot_dockerfile = driver.render_buildroot_dockerfile(&base_image_ref, &env_spec, profile)?;

    Ok(PipelinePlan {
        base_spec,
        env_spec,
        base_env_key,
        env_key,
        base_image_ref,
        buildroot_image_ref,
        base_dockerfile,
        buildroot_dockerfile,
    })
}

pub struct PipelineExecutionRequest {
    pub build_id: String,
    pub package_name: String,
    pub profile: DistroProfile,
    pub arch: String,
    pub base_repo_snapshot_id: String,
    pub repo_snapshot_id: String,
    pub internal_repos: Vec<InternalRepoDef>,
    pub registry: String,
    pub source_uri: String,
    pub source_ref: String,
    pub source_commit: Option<String>,
    pub source_date_epoch: Option<i64>,
    pub source_sha256: Option<String>,
    pub source_dir: PathBuf,
    pub output_dir: PathBuf,
    pub work_dir: PathBuf,
    pub resolved_deps: Vec<String>,
    pub platform: Option<String>,
    pub push_to_registry: bool,
    pub compile_cache: Option<CompileCacheConfig>,
    pub limits: WorkerLimitsConfig,
}

async fn resolve_image_size(
    runtime: &dyn ContainerRuntime,
    oci: &OciRegistryClient,
    image_ref: &str,
    platform: Option<&str>,
) -> Option<u64> {
    if let Some(sz) = runtime
        .image_size_bytes(image_ref)
        .await
        .ok()
        .filter(|&s| s > 0)
    {
        return Some(sz);
    }
    match oci.manifest_size_bytes(image_ref, platform).await {
        Ok(Some(sz)) if sz > 0 => Some(sz),
        Ok(_) => None,
        Err(e) => {
            tracing::debug!(image = %image_ref, error = %e, "failed to fetch OCI manifest size");
            None
        }
    }
}

/// Execute the reproducible two-stage buildroot + offline package build pipeline.
pub async fn run_build_pipeline(
    req: &PipelineExecutionRequest,
    runtime: &dyn ContainerRuntime,
    oci: &OciRegistryClient,
    log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
) -> Result<BuildManifest> {
    let driver = driver_for_family(req.profile.family);
    let base_snap_id = if req.base_repo_snapshot_id.is_empty() {
        req.repo_snapshot_id.clone()
    } else {
        req.base_repo_snapshot_id.clone()
    };
    let plan = build_pipeline_plan_with_repos(
        &req.profile,
        &req.arch,
        &base_snap_id,
        &req.repo_snapshot_id,
        &req.registry,
        &req.resolved_deps,
        req.internal_repos.clone(),
        BTreeMap::new(),
    )?;

    emit(
        &log_tx,
        format!(
            "[pipeline] profile={} arch={} mode={} base_key={} env_key={}",
            req.profile.profile_key(),
            req.arch,
            req.profile.buildroot.mode.as_str(),
            &plan.base_env_key[..12],
            &plan.env_key[..12],
        ),
    )
    .await;

    // 1. Check buildroot cache (OCI registry first, then local runtime cache)
    let mut buildroot_cache_hit = false;
    let mut base_cache_hit = false;
    let mut env_digest: Option<String> = None;
    let mut base_installed_packages: Vec<InstalledPackage> = Vec::new();
    let mut installed_packages: Vec<InstalledPackage> = Vec::new();

    if let Ok(Some(digest)) = oci.head_manifest(&plan.buildroot_image_ref).await {
        emit(
            &log_tx,
            format!(
                "[cache] buildroot HIT in OCI registry: {} ({digest})",
                plan.buildroot_image_ref
            ),
        )
        .await;
        env_digest = Some(digest);
        buildroot_cache_hit = true;
        base_cache_hit = true;
        if !runtime
            .image_exists_local(&plan.buildroot_image_ref)
            .await
            .unwrap_or(false)
        {
            runtime.pull_image(&plan.buildroot_image_ref).await?;
        }
    } else if runtime
        .image_exists_local(&plan.buildroot_image_ref)
        .await
        .unwrap_or(false)
    {
        emit(
            &log_tx,
            format!(
                "[cache] buildroot HIT in local docker: {}",
                plan.buildroot_image_ref
            ),
        )
        .await;
        buildroot_cache_hit = true;
        base_cache_hit = true;
        if req.push_to_registry {
            let _ = runtime.push_image(&plan.buildroot_image_ref).await;
        }
    }

    // 2. On buildroot miss, ensure base image exists (repo-scratch bootstrap -> FROM scratch)
    if !buildroot_cache_hit {
        if let Ok(Some(digest)) = oci.head_manifest(&plan.base_image_ref).await {
            emit(
                &log_tx,
                format!(
                    "[cache] base HIT in OCI registry: {} ({digest})",
                    plan.base_image_ref
                ),
            )
            .await;
            base_cache_hit = true;
            if !runtime
                .image_exists_local(&plan.base_image_ref)
                .await
                .unwrap_or(false)
            {
                runtime.pull_image(&plan.base_image_ref).await?;
            }
        } else if runtime
            .image_exists_local(&plan.base_image_ref)
            .await
            .unwrap_or(false)
        {
            emit(
                &log_tx,
                format!("[cache] base HIT in local docker: {}", plan.base_image_ref),
            )
            .await;
            base_cache_hit = true;
        } else {
            emit(
                &log_tx,
                format!(
                    "[cache] base MISS — building {} base image: {}",
                    req.profile.buildroot.mode.as_str(),
                    plan.base_image_ref
                ),
            )
            .await;
            let base_ctx = req.work_dir.join("base-ctx");
            tokio::fs::create_dir_all(&base_ctx).await?;
            runtime
                .build_image(
                    ImageBuildSpec {
                        tag: plan.base_image_ref.clone(),
                        context_dir: base_ctx,
                        dockerfile_content: plan.base_dockerfile.clone(),
                        platform: req.platform.clone(),
                        timeout_secs: req.limits.env_build_timeout_secs,
                    },
                    log_tx.clone(),
                )
                .await?;
            if req.push_to_registry {
                runtime.push_image(&plan.base_image_ref).await?;
            }
            base_installed_packages = collect_installed_packages(
                runtime,
                &plan.base_image_ref,
                driver.as_ref(),
                &req.profile,
                req.platform.as_deref(),
                &req.limits,
            )
            .await;
            emit(
                &log_tx,
                format!(
                    "[inventory] captured {} installed packages from base image",
                    base_installed_packages.len()
                ),
            )
            .await;
        }

        // Build buildroot image layered on top of base image
        emit(
            &log_tx,
            format!(
                "[cache] buildroot MISS — building buildroot image: {}",
                plan.buildroot_image_ref
            ),
        )
        .await;
        let buildroot_ctx = req.work_dir.join("buildroot-ctx");
        tokio::fs::create_dir_all(&buildroot_ctx).await?;
        let id = runtime
            .build_image(
                ImageBuildSpec {
                    tag: plan.buildroot_image_ref.clone(),
                    context_dir: buildroot_ctx,
                    dockerfile_content: plan.buildroot_dockerfile.clone(),
                    platform: req.platform.clone(),
                    timeout_secs: req.limits.env_build_timeout_secs,
                },
                log_tx.clone(),
            )
            .await?;
        env_digest = Some(id);
        if req.push_to_registry {
            runtime.push_image(&plan.buildroot_image_ref).await?;
        }
        installed_packages = collect_installed_packages(
            runtime,
            &plan.buildroot_image_ref,
            driver.as_ref(),
            &req.profile,
            req.platform.as_deref(),
            &req.limits,
        )
        .await;
        emit(
            &log_tx,
            format!(
                "[inventory] captured {} installed packages from buildroot image",
                installed_packages.len()
            ),
        )
        .await;
    }

    // 3. Stage 2: offline isolated package build (--network=none enforced)
    tokio::fs::create_dir_all(&req.output_dir).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&req.output_dir, std::fs::Permissions::from_mode(0o777));
    }
    let ctx = BuildContext {
        build_id: req.build_id.clone(),
        arch: req.arch.clone(),
        package_name: req.package_name.clone(),
        source_dir: req.source_dir.clone(),
        output_dir: req.output_dir.clone(),
        repo_snapshot_id: req.repo_snapshot_id.clone(),
    };
    let mut step = driver.build_package_plan(&ctx, &req.profile);
    step.network_enabled = false; // hard invariant
    step.env.entry("TZ".into()).or_insert_with(|| "UTC".into());
    if let Some(epoch) = req.source_date_epoch {
        step.env
            .entry("SOURCE_DATE_EPOCH".into())
            .or_insert_with(|| epoch.to_string());
    }

    let mut mounts = vec![
        BindMount {
            host_path: req.source_dir.clone(),
            container_path: "/workspace/src".into(),
            read_only: true,
        },
        BindMount {
            host_path: req.output_dir.clone(),
            container_path: "/workspace/out".into(),
            read_only: false,
        },
    ];

    let cache_mode = req
        .compile_cache
        .as_ref()
        .map(|c| c.mode)
        .unwrap_or(CompileCacheMode::Strict);
    if let Some(cc) = &req.compile_cache
        && cc.mode == CompileCacheMode::Fast
    {
        let cache_dir = req.work_dir.join("compile-cache");
        tokio::fs::create_dir_all(&cache_dir).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&cache_dir, std::fs::Permissions::from_mode(0o777));
        }
        mounts.push(BindMount {
            host_path: cache_dir,
            container_path: "/workspace/ccache".into(),
            read_only: false,
        });
        step.env
            .insert("CCACHE_DIR".into(), "/workspace/ccache".into());
        step.env
            .insert("SCCACHE_DIR".into(), "/workspace/ccache".into());
        if cc.tool.eq_ignore_ascii_case("sccache") {
            step.env.insert("RUSTC_WRAPPER".into(), "sccache".into());
        }
        emit(
            &log_tx,
            format!(
                "[stage2] compile cache enabled (mode=fast tool={} offline=true)",
                cc.tool
            ),
        )
        .await;
    }

    emit(
        &log_tx,
        format!(
            "[stage2] running isolated offline build (network=none, cache={}) in {}",
            cache_mode.as_str(),
            plan.buildroot_image_ref
        ),
    )
    .await;
    info!(build_id = %req.build_id, image = %plan.buildroot_image_ref, "starting stage 2 offline build");

    runtime
        .run_step(
            RunOptions {
                image: plan.buildroot_image_ref.clone(),
                step,
                mounts,
                secret_mounts: Vec::new(),
                memory_limit_mb: req.limits.build_memory_mb,
                cpus: req.limits.build_cpus,
                timeout_secs: req.limits.build_timeout_secs,
                platform: req.platform.clone(),
            },
            log_tx.clone(),
        )
        .await?;

    let platform_hint = req
        .platform
        .as_deref()
        .or_else(|| oci_platform_for_arch(&req.arch));
    let base_image_size_bytes =
        resolve_image_size(runtime, oci, &plan.base_image_ref, platform_hint).await;
    let env_image_size_bytes =
        resolve_image_size(runtime, oci, &plan.buildroot_image_ref, platform_hint).await;

    let manifest = BuildManifest {
        schema_version: ENV_KEY_SCHEMA_VERSION,
        distro_profile_id: req.profile.profile_key(),
        arch: req.arch.clone(),
        buildroot_mode: req.profile.buildroot.mode,
        base_env_key: plan.base_env_key,
        env_key: plan.env_key,
        env_image_ref: plan.buildroot_image_ref,
        env_image_digest: env_digest,
        base_image_size_bytes,
        env_image_size_bytes,
        env_cache_hit: buildroot_cache_hit,
        base_cache_hit,
        base_repo_snapshot_id: base_snap_id,
        repo_snapshot_id: req.repo_snapshot_id.clone(),
        internal_repos: req.internal_repos.clone(),
        source_uri: req.source_uri.clone(),
        source_ref: req.source_ref.clone(),
        source_commit: req.source_commit.clone(),
        source_sha256: req.source_sha256.clone(),
        source_date_epoch: req.source_date_epoch,
        resolved_build_deps: plan.env_spec.sorted_build_deps,
        base_installed_packages,
        installed_packages,
        network_isolated: true,
        compile_cache_mode: cache_mode,
        built_at: Utc::now(),
    };

    write_manifest(&req.output_dir, &manifest).await?;
    Ok(manifest)
}

/// Run the distro driver's installed-package query inside a built image with
/// `--network=none` and parse the resulting package inventory.
pub async fn collect_installed_packages(
    runtime: &dyn ContainerRuntime,
    image_ref: &str,
    driver: &dyn DistroDriver,
    profile: &DistroProfile,
    platform: Option<&str>,
    limits: &WorkerLimitsConfig,
) -> Vec<InstalledPackage> {
    let Some(cmd) = driver.installed_packages_command(profile) else {
        return Vec::new();
    };
    let (tx, mut rx) = mpsc::channel::<RuntimeLogLine>(512);
    let collector = tokio::spawn(async move {
        let mut out = String::new();
        while let Some(line) = rx.recv().await {
            if line.stream == "stdout" {
                out.push_str(&line.line);
                out.push('\n');
            }
        }
        out
    });

    let res = runtime
        .run_step(
            RunOptions {
                image: image_ref.to_string(),
                step: ContainerStep {
                    name: "inventory".into(),
                    command: cmd,
                    workdir: "/".into(),
                    user: Some("65534:65534".into()),
                    user_uid: Some(65534),
                    env: BTreeMap::new(),
                    network_enabled: false,
                },
                mounts: Vec::new(),
                secret_mounts: Vec::new(),
                memory_limit_mb: limits.inventory_memory_mb,
                cpus: None,
                timeout_secs: limits.inventory_timeout_secs,
                platform: platform.map(ToString::to_string),
            },
            Some(tx),
        )
        .await;

    let raw = collector.await.unwrap_or_default();
    if res.is_err() {
        return Vec::new();
    }
    let mut pkgs = driver.parse_installed_packages(&raw);
    InstalledPackage::deduplicate(&mut pkgs);
    pkgs
}

async fn write_manifest(out_dir: &Path, manifest: &BuildManifest) -> Result<()> {
    let path = out_dir.join("buildit-manifest.json");
    let json = serde_json::to_vec_pretty(manifest)?;
    tokio::fs::write(path, json).await?;
    Ok(())
}

async fn emit(tx: &Option<mpsc::Sender<RuntimeLogLine>>, line: String) {
    if let Some(sender) = tx {
        let _ = sender
            .send(RuntimeLogLine {
                stream: "system".into(),
                line,
            })
            .await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use buildit_core::{ContainerRuntime, ImageBuildSpec, RunOptions, RuntimeError, RuntimeLogLine};
    use buildit_distro::load_profile_file;
    use tokio::sync::mpsc;

    use super::*;

    #[derive(Default)]
    struct MockRuntime {
        built_tags: Arc<Mutex<Vec<String>>>,
        ran_network_flags: Arc<Mutex<Vec<bool>>>,
    }

    #[async_trait]
    impl ContainerRuntime for MockRuntime {
        fn kind(&self) -> &'static str {
            "mock"
        }

        async fn image_exists_local(&self, image_ref: &str) -> Result<bool, RuntimeError> {
            Ok(self.built_tags.lock().unwrap().iter().any(|t| t == image_ref))
        }

        async fn build_image(
            &self,
            spec: ImageBuildSpec,
            _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<String, RuntimeError> {
            self.built_tags.lock().unwrap().push(spec.tag.clone());
            Ok(format!("sha256:mock-{}", spec.tag.len()))
        }

        async fn run_step(
            &self,
            opts: RunOptions,
            _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<(), RuntimeError> {
            self.ran_network_flags
                .lock()
                .unwrap()
                .push(opts.step.network_enabled);
            Ok(())
        }

        async fn pull_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn push_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn tag_image(&self, _source: &str, _target: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn remove_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn image_size_bytes(&self, image_ref: &str) -> Result<u64, RuntimeError> {
            Ok(if image_ref.contains("base-") {
                12_345_678
            } else {
                45_678_901
            })
        }
    }

    #[tokio::test]
    async fn pipeline_builds_base_and_buildroot_then_hits_cache_offline() {
        let profile_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("profiles")
            .join("alpine-3.24.yaml");
        let profile = load_profile_file(profile_path).unwrap();
        let tmp = std::env::temp_dir().join(format!("buildit-pipe-test-{}", std::process::id()));
        let req = PipelineExecutionRequest {
            build_id: "b1".into(),
            package_name: "sample-pkg".into(),
            profile,
            arch: "x86_64".into(),
            base_repo_snapshot_id: "base-snap-1".into(),
            repo_snapshot_id: "snap-1".into(),
            internal_repos: vec![],
            registry: "127.0.0.1:1".into(), // unreachable -> falls back to local mock
            source_uri: "https://git.example.com/org/sample-pkg".into(),
            source_ref: "v0.1.0".into(),
            source_commit: Some("6c312cf".into()),
            source_date_epoch: Some(1_700_000_000),
            source_sha256: None,
            source_dir: tmp.join("src"),
            output_dir: tmp.join("out"),
            work_dir: tmp.join("work"),
            resolved_deps: vec!["python3".into()],
            platform: None,
            push_to_registry: false,
            compile_cache: None,
            limits: WorkerLimitsConfig::default(),
        };
        let rt = MockRuntime::default();
        let oci = OciRegistryClient::new(true);

        // Run 1: misses both base and buildroot -> builds 2 images
        let m1 = run_build_pipeline(&req, &rt, &oci, None).await.unwrap();
        assert!(!m1.env_cache_hit);
        assert!(!m1.base_cache_hit);
        assert!(m1.network_isolated);
        assert_eq!(m1.base_image_size_bytes, Some(12_345_678));
        assert_eq!(m1.env_image_size_bytes, Some(45_678_901));
        assert_eq!(rt.built_tags.lock().unwrap().len(), 2);

        // Run 2: same deps & snapshot -> hits buildroot cache directly (no new builds!)
        let m2 = run_build_pipeline(&req, &rt, &oci, None).await.unwrap();
        assert!(m2.env_cache_hit);
        assert!(m2.base_cache_hit);
        assert_eq!(m1.base_image_size_bytes, Some(12_345_678));
        assert_eq!(m1.env_image_size_bytes, Some(45_678_901));
        assert_eq!(rt.built_tags.lock().unwrap().len(), 2);
        let flags = rt.ran_network_flags.lock().unwrap();
        assert!(flags.len() >= 2);
        assert!(flags.iter().all(|&f| !f));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    struct ZeroSizeRuntime;

    #[async_trait]
    impl ContainerRuntime for ZeroSizeRuntime {
        fn kind(&self) -> &'static str {
            "zero-size"
        }
        async fn image_exists_local(&self, _image_ref: &str) -> Result<bool, RuntimeError> {
            Ok(false)
        }
        async fn build_image(
            &self,
            spec: ImageBuildSpec,
            _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<String, RuntimeError> {
            Ok(spec.tag)
        }
        async fn run_step(
            &self,
            _opts: RunOptions,
            _log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
        ) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn pull_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn push_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn tag_image(&self, _source: &str, _target: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
        async fn remove_image(&self, _image_ref: &str) -> Result<(), RuntimeError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn resolve_image_size_falls_back_to_oci_manifest_when_runtime_returns_zero() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let body = serde_json::json!({
                    "config": { "size": 1024 },
                    "layers": [{ "size": 2048 }, { "size": 4096 }]
                })
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let rt = ZeroSizeRuntime;
        let oci = OciRegistryClient::new(true);
        let sz = resolve_image_size(
            &rt,
            &oci,
            &format!("{addr}/buildit-env/alpine:base-abc"),
            Some("linux/amd64"),
        )
        .await;
        assert_eq!(sz, Some(7_168));
    }
}
