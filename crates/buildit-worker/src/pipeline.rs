use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use buildit_core::{
    BaseEnvCacheSpec, BindMount, BuildContext, BuildManifest, ContainerRuntime, DistroProfile,
    ENV_KEY_SCHEMA_VERSION, EnvCacheSpec, ImageBuildSpec, RunOptions, RuntimeLogLine,
    format_oci_ref,
};
use buildit_distro::driver_for_family;
use buildit_storage::OciRegistryClient;
use chrono::Utc;
use tokio::sync::mpsc;
use tracing::info;

#[derive(Debug, Clone)]
pub struct PipelinePlan {
    pub base_spec: BaseEnvCacheSpec,
    pub env_spec: EnvCacheSpec,
    pub base_env_key: String,
    pub env_key: String,
    pub l2_image_ref: String,
    pub l1_image_ref: String,
    pub l2_dockerfile: String,
    pub l1_dockerfile: String,
}

/// Pure planning step: compute deterministic L2/L1 cache keys, OCI refs, and Dockerfiles.
pub fn build_pipeline_plan(
    profile: &DistroProfile,
    arch: &str,
    repo_snapshot_id: &str,
    registry: &str,
    resolved_deps: &[String],
    env_flags: BTreeMap<String, String>,
) -> Result<PipelinePlan> {
    let driver = driver_for_family(profile.family);
    let base_spec =
        BaseEnvCacheSpec::from_profile(profile, arch, repo_snapshot_id, driver.driver_version());
    let base_env_key = base_spec.compute_key();
    let env_spec = EnvCacheSpec::from_base_and_deps(&base_spec, resolved_deps, env_flags);
    let env_key = env_spec.compute_key();

    let profile_key = profile.profile_key();
    let l2_image_ref = format_oci_ref(
        registry,
        &profile_key,
        arch,
        &format!("base-{}", &base_env_key[..16]),
    );
    let l1_image_ref = format_oci_ref(registry, &profile_key, arch, &env_key[..16]);

    let l2_dockerfile = driver.render_l2_dockerfile(&base_spec, profile)?;
    let l1_dockerfile = driver.render_l1_dockerfile(&l2_image_ref, &env_spec, profile)?;

    Ok(PipelinePlan {
        base_spec,
        env_spec,
        base_env_key,
        env_key,
        l2_image_ref,
        l1_image_ref,
        l2_dockerfile,
        l1_dockerfile,
    })
}

pub struct PipelineExecutionRequest {
    pub build_id: String,
    pub package_name: String,
    pub profile: DistroProfile,
    pub arch: String,
    pub repo_snapshot_id: String,
    pub registry: String,
    pub source_uri: String,
    pub source_ref: String,
    pub source_commit: Option<String>,
    pub source_sha256: Option<String>,
    pub source_dir: PathBuf,
    pub output_dir: PathBuf,
    pub work_dir: PathBuf,
    pub resolved_deps: Vec<String>,
    pub platform: Option<String>,
    pub push_to_registry: bool,
}

/// Execute the reproducible two-stage buildroot + offline package build pipeline.
pub async fn run_build_pipeline(
    req: &PipelineExecutionRequest,
    runtime: &dyn ContainerRuntime,
    oci: &OciRegistryClient,
    log_tx: Option<mpsc::Sender<RuntimeLogLine>>,
) -> Result<BuildManifest> {
    let driver = driver_for_family(req.profile.family);
    let plan = build_pipeline_plan(
        &req.profile,
        &req.arch,
        &req.repo_snapshot_id,
        &req.registry,
        &req.resolved_deps,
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

    // 1. Check L1 cache (OCI registry first, then local runtime cache)
    let mut l1_cache_hit = false;
    let mut l2_cache_hit = false;
    let mut env_digest: Option<String> = None;

    if let Ok(Some(digest)) = oci.head_manifest(&plan.l1_image_ref).await {
        emit(
            &log_tx,
            format!("[cache] L1 HIT in OCI registry: {} ({digest})", plan.l1_image_ref),
        )
        .await;
        env_digest = Some(digest);
        l1_cache_hit = true;
        l2_cache_hit = true;
        if !runtime.image_exists_local(&plan.l1_image_ref).await.unwrap_or(false) {
            runtime.pull_image(&plan.l1_image_ref).await?;
        }
    } else if runtime.image_exists_local(&plan.l1_image_ref).await.unwrap_or(false) {
        emit(
            &log_tx,
            format!("[cache] L1 HIT in local docker: {}", plan.l1_image_ref),
        )
        .await;
        l1_cache_hit = true;
        l2_cache_hit = true;
        if req.push_to_registry {
            let _ = runtime.push_image(&plan.l1_image_ref).await;
        }
    }

    // 2. On L1 miss, ensure L2 base exists (repo-scratch bootstrap -> FROM scratch)
    if !l1_cache_hit {
        if let Ok(Some(digest)) = oci.head_manifest(&plan.l2_image_ref).await {
            emit(
                &log_tx,
                format!("[cache] L2 HIT in OCI registry: {} ({digest})", plan.l2_image_ref),
            )
            .await;
            l2_cache_hit = true;
            if !runtime.image_exists_local(&plan.l2_image_ref).await.unwrap_or(false) {
                runtime.pull_image(&plan.l2_image_ref).await?;
            }
        } else if runtime.image_exists_local(&plan.l2_image_ref).await.unwrap_or(false) {
            emit(
                &log_tx,
                format!("[cache] L2 HIT in local docker: {}", plan.l2_image_ref),
            )
            .await;
            l2_cache_hit = true;
        } else {
            emit(
                &log_tx,
                format!(
                    "[cache] L2 MISS — building {} base image: {}",
                    req.profile.buildroot.mode.as_str(),
                    plan.l2_image_ref
                ),
            )
            .await;
            let l2_ctx = req.work_dir.join("l2-ctx");
            tokio::fs::create_dir_all(&l2_ctx).await?;
            runtime
                .build_image(
                    ImageBuildSpec {
                        tag: plan.l2_image_ref.clone(),
                        context_dir: l2_ctx,
                        dockerfile_content: plan.l2_dockerfile.clone(),
                        platform: req.platform.clone(),
                    },
                    log_tx.clone(),
                )
                .await?;
            if req.push_to_registry {
                runtime.push_image(&plan.l2_image_ref).await?;
            }
        }

        // Build L1 layered on top of L2
        emit(
            &log_tx,
            format!("[cache] L1 MISS — building env image: {}", plan.l1_image_ref),
        )
        .await;
        let l1_ctx = req.work_dir.join("l1-ctx");
        tokio::fs::create_dir_all(&l1_ctx).await?;
        let id = runtime
            .build_image(
                ImageBuildSpec {
                    tag: plan.l1_image_ref.clone(),
                    context_dir: l1_ctx,
                    dockerfile_content: plan.l1_dockerfile.clone(),
                    platform: req.platform.clone(),
                },
                log_tx.clone(),
            )
            .await?;
        env_digest = Some(id);
        if req.push_to_registry {
            runtime.push_image(&plan.l1_image_ref).await?;
        }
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

    emit(
        &log_tx,
        format!("[stage2] running isolated offline build (network=none) in {}", plan.l1_image_ref),
    )
    .await;
    info!(build_id = %req.build_id, image = %plan.l1_image_ref, "starting stage 2 offline build");

    runtime
        .run_step(
            RunOptions {
                image: plan.l1_image_ref.clone(),
                step,
                mounts: vec![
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
                ],
                memory_limit_mb: Some(4096),
                cpus: None,
                timeout_secs: 3600,
                platform: req.platform.clone(),
            },
            log_tx.clone(),
        )
        .await?;

    let manifest = BuildManifest {
        schema_version: ENV_KEY_SCHEMA_VERSION,
        distro_profile_id: req.profile.profile_key(),
        arch: req.arch.clone(),
        buildroot_mode: req.profile.buildroot.mode,
        base_env_key: plan.base_env_key,
        env_key: plan.env_key,
        env_image_ref: plan.l1_image_ref,
        env_image_digest: env_digest,
        env_cache_hit: l1_cache_hit,
        l2_cache_hit,
        repo_snapshot_id: req.repo_snapshot_id.clone(),
        source_uri: req.source_uri.clone(),
        source_ref: req.source_ref.clone(),
        source_commit: req.source_commit.clone(),
        source_sha256: req.source_sha256.clone(),
        resolved_build_deps: plan.env_spec.sorted_build_deps,
        network_isolated: true,
        built_at: Utc::now(),
    };

    write_manifest(&req.output_dir, &manifest).await?;
    Ok(manifest)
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
    }

    #[tokio::test]
    async fn pipeline_builds_l2_and_l1_then_hits_cache_offline() {
        let profile_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("profiles")
            .join("alpine-3.24.yaml");
        let profile = load_profile_file(profile_path).unwrap();
        let tmp = std::env::temp_dir().join(format!("buildit-pipe-test-{}", std::process::id()));
        let req = PipelineExecutionRequest {
            build_id: "b1".into(),
            package_name: "samplepkg".into(),
            profile,
            arch: "x86_64".into(),
            repo_snapshot_id: "snap-1".into(),
            registry: "127.0.0.1:1".into(), // unreachable -> falls back to local mock
            source_uri: "https://git.example.com/org/samplepkg".into(),
            source_ref: "v0.1.0".into(),
            source_commit: Some("6c312cf".into()),
            source_sha256: None,
            source_dir: tmp.join("src"),
            output_dir: tmp.join("out"),
            work_dir: tmp.join("work"),
            resolved_deps: vec!["python3".into()],
            platform: None,
            push_to_registry: false,
        };
        let rt = MockRuntime::default();
        let oci = OciRegistryClient::new(true);

        // Run 1: misses both L2 and L1 -> builds 2 images
        let m1 = run_build_pipeline(&req, &rt, &oci, None).await.unwrap();
        assert!(!m1.env_cache_hit);
        assert!(!m1.l2_cache_hit);
        assert!(m1.network_isolated);
        assert_eq!(rt.built_tags.lock().unwrap().len(), 2);

        // Run 2: same deps & snapshot -> hits L1 cache directly (no new builds!)
        let m2 = run_build_pipeline(&req, &rt, &oci, None).await.unwrap();
        assert!(m2.env_cache_hit);
        assert!(m2.l2_cache_hit);
        assert_eq!(rt.built_tags.lock().unwrap().len(), 2);
        assert_eq!(*rt.ran_network_flags.lock().unwrap(), vec![false, false]);

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
