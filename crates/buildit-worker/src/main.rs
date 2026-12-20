use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use buildit_core::{
    CompileCacheConfig, CompileCacheMode, ContainerRuntime, DistroProfile, ImageBuildSpec,
    InternalRepoDef, RuntimeLogLine, SourcePrepOverride, WorkerFileConfig, WorkerLimitsConfig,
    default_worker_arch,
};
use buildit_distro::{driver_for_family, load_profile_file};
use buildit_runtime::{DockerBuildKitRuntime, build_runtime};
use buildit_storage::OciRegistryClient;
use buildit_worker::{
    PipelineExecutionRequest, build_pipeline_plan, build_pipeline_plan_with_repos,
    classify_artifact_kind, clone_git_source_with_proxy, collect_installed_packages,
    collect_package_artifacts, extract_deps_sandboxed, fetch_store_source,
    freeze_source_artifact, prepare_source_sandboxed, run_build_pipeline,
    run_fetch_cmd_sandboxed, sha256_file,
};
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "buildit-worker", about = "Multi-arch containerized build worker for buildit")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print deterministic base/buildroot cache keys, OCI refs, and rendered Dockerfiles (no Docker required).
    Plan {
        #[arg(long)]
        profile: PathBuf,
        #[arg(long, default_value = "x86_64")]
        arch: String,
        #[arg(long, default_value = "snap-dev-001")]
        snapshot: String,
        #[arg(long, default_value = "localhost:5000")]
        registry: String,
        #[arg(long, value_delimiter = ',')]
        deps: Vec<String>,
    },
    /// Execute a real one-shot containerized build from a Git repo.
    RunLocal {
        #[arg(long)]
        profile: PathBuf,
        #[arg(long)]
        arch: Option<String>,
        #[arg(long)]
        source_uri: String,
        #[arg(long, default_value = "main")]
        source_ref: String,
        #[arg(long, default_value = "pkg")]
        package_name: String,
        #[arg(long, default_value = "snap-dev-001")]
        snapshot: String,
        #[arg(long, default_value = "127.0.0.1:5000")]
        registry: String,
        #[arg(long)]
        registry_insecure: bool,
        #[arg(long, default_value = ".buildit-worker-tmp")]
        work_dir: PathBuf,
        #[arg(long)]
        prep_cmd: Option<String>,
        #[arg(long)]
        recipe_subdir: Option<String>,
    },
    /// Register with buildit-hub, poll task leases, execute builds via the configured runtime, and upload artifacts.
    Agent {
        /// Path to the worker YAML configuration file.
        #[arg(long, env = "BUILDIT_CONFIG")]
        config: Option<PathBuf>,
    },
}

#[derive(Serialize)]
struct RegisterPayload<'a> {
    name: &'a str,
    arch: &'a str,
    runtime_kind: &'a str,
    concurrency: u32,
}

#[derive(Debug, Deserialize)]
struct LeasedTask {
    task_id: String,
    build_id: String,
    package_name: String,
    nvr: String,
    arch: String,
    #[serde(default)]
    base_repo_snapshot_id: String,
    repo_snapshot_id: String,
    #[serde(default)]
    internal_repos: Vec<InternalRepoDef>,
    source_uri: String,
    source_ref: String,
    profile_yaml: String,
    extra_deps: Vec<String>,
    #[serde(default)]
    compile_cache_mode: CompileCacheMode,
    #[serde(default)]
    source_prep: Option<SourcePrepOverride>,
    #[serde(default)]
    skip_prep: bool,
    #[serde(default)]
    source_date_epoch: Option<i64>,
}

fn sandbox_image_for(
    profile: &DistroProfile,
    arch: &str,
    default_sandbox_image: Option<&str>,
) -> Result<String> {
    if let Some(img) = profile
        .buildroot
        .bootstrap_image
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(img.to_string());
    }
    if let Some(img) = profile.base_image_digest_for(arch) {
        return Ok(img.to_string());
    }
    if let Some(img) = default_sandbox_image
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(img.to_string());
    }
    anyhow::bail!(
        "no sandbox image configured for profile '{}' (arch '{}'): set buildroot.bootstrap_image, buildroot.base_image_digests, or worker default_sandbox_image",
        profile.profile_key(),
        arch
    )
}

fn extract_host_for_no_proxy(endpoint: &str) -> Option<String> {
    let without_scheme = endpoint
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(endpoint);
    let host_port = without_scheme.split('/').next()?;
    let host = host_port
        .rsplit_once('@')
        .map(|(_, h)| h)
        .unwrap_or(host_port);
    let bare = if host.starts_with('[') {
        host.split(']').next().map(|s| s.trim_start_matches('['))
    } else {
        host.split(':').next()
    }?;
    (!bare.is_empty()).then(|| bare.to_string())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let cli = Cli::parse();
    match cli.command {
        Commands::Plan {
            profile,
            arch,
            snapshot,
            registry,
            deps,
        } => {
            let loaded = load_profile_file(&profile)?;
            let plan = build_pipeline_plan(&loaded, &arch, &snapshot, &registry, &deps, BTreeMap::new())?;
            println!("base_env_key        : {}", plan.base_env_key);
            println!("env_key             : {}", plan.env_key);
            println!("base_image_ref      : {}", plan.base_image_ref);
            println!("buildroot_image_ref : {}", plan.buildroot_image_ref);
            println!(
                "\n--- Base Dockerfile ({}) ---\n{}",
                loaded.buildroot.mode.as_str(),
                plan.base_dockerfile
            );
            println!("--- Buildroot Dockerfile ---\n{}", plan.buildroot_dockerfile);
        }
        Commands::RunLocal {
            profile,
            arch,
            source_uri,
            source_ref,
            package_name,
            snapshot,
            registry,
            registry_insecure,
            work_dir,
            prep_cmd,
            recipe_subdir,
        } => {
            let loaded = load_profile_file(&profile)?;
            let effective_arch = arch.unwrap_or_else(default_worker_arch);
            let rt = DockerBuildKitRuntime::default();
            let limits = WorkerLimitsConfig::default();
            let sandbox_img = sandbox_image_for(&loaded, &effective_arch, None)?;
            let cloned =
                clone_git_source_with_proxy(&source_uri, &source_ref, &work_dir, None, &[]).await?;
            let task_override = (prep_cmd.is_some() || recipe_subdir.is_some()).then_some(
                SourcePrepOverride {
                    prep_cmd,
                    recipe_subdir,
                },
            );
            let source_date_epoch = cloned.commit_timestamp;
            let prep = prepare_source_sandboxed(
                &rt,
                &sandbox_img,
                &cloned,
                &work_dir,
                &loaded,
                task_override.as_ref(),
                &limits,
            )
            .await?;
            let deps =
                extract_deps_sandboxed(&rt, &sandbox_img, &prep.recipe_dir, &loaded, &limits)
                    .await
                    .unwrap_or_default();
            info!(?deps, commit = ?prep.commit_sha, "stage 0 prep finished");

            let out_dir = work_dir.join("out");
            let _ = tokio::fs::remove_dir_all(&out_dir).await;
            let oci = OciRegistryClient::new(registry_insecure);
            let req = PipelineExecutionRequest {
                build_id: uuid::Uuid::new_v4().to_string(),
                package_name,
                profile: loaded.clone(),
                arch: effective_arch,
                base_repo_snapshot_id: snapshot.clone(),
                repo_snapshot_id: snapshot,
                internal_repos: Vec::new(),
                registry,
                source_uri,
                source_ref,
                source_commit: prep.commit_sha,
                source_date_epoch,
                source_sha256: Some(prep.source_sha256),
                source_dir: prep.recipe_dir,
                output_dir: out_dir.clone(),
                work_dir: work_dir.join("ctx"),
                resolved_deps: deps,
                platform: None,
                push_to_registry: true,
                compile_cache: None,
                limits,
            };
            let manifest = run_build_pipeline(&req, &rt, &oci, None).await?;
            let artifacts = collect_package_artifacts(&out_dir, &loaded);
            println!("{}", serde_json::to_string_pretty(&json!({
                "manifest": manifest,
                "artifacts": artifacts,
            }))?);
        }
        Commands::Agent { config } => {
            let cfg = match config {
                Some(path) => {
                    info!(path = %path.display(), "loading buildit-worker YAML configuration");
                    WorkerFileConfig::load_yaml(&path)?
                }
                None => {
                    warn!("no --config / BUILDIT_CONFIG provided; using default local Docker worker configuration");
                    WorkerFileConfig::default()
                }
            };
            let token = std::env::var("BUILDIT_WORKER_TOKEN")
                .ok()
                .filter(|s| !s.is_empty());
            run_agent(cfg, token).await?;
        }
    }
    Ok(())
}

async fn run_agent(cfg: WorkerFileConfig, token: Option<String>) -> Result<()> {
    if cfg.proxy.is_configured() {
        info!(proxy = %cfg.proxy.redacted_summary(), "configured outbound proxy for external fetches");
    }

    // Worker <-> Hub communication must stay direct and never route through external proxies.
    let client = reqwest::Client::builder().no_proxy().build()?;
    let base = cfg.hub_url.trim_end_matches('/').to_string();
    let reg_url = format!("{base}/api/v1/workers/register");

    let runtime: Box<dyn ContainerRuntime> = build_runtime(&cfg.runtime)?;

    let worker_id = loop {
        let mut req = client.post(&reg_url).json(&RegisterPayload {
            name: &cfg.name,
            arch: &cfg.arch,
            runtime_kind: runtime.kind(),
            concurrency: cfg.concurrency,
        });
        if let Some(tok) = &token {
            req = req.bearer_auth(tok);
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let body: serde_json::Value = resp.json().await?;
                break body
                    .get("id")
                    .and_then(|v| v.as_str())
                    .context("missing worker id in register response")?
                    .to_string();
            }
            Ok(resp) => {
                warn!(status = %resp.status(), "worker registration rejected, retrying in 3s");
            }
            Err(e) => {
                warn!(error = %e, url = %reg_url, "failed to reach buildit-hub for registration, retrying in 3s");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    };
    info!(
        worker_id = %worker_id,
        name = %cfg.name,
        arch = %cfg.arch,
        runtime = %runtime.kind(),
        registry = %cfg.registry,
        "registered buildit-worker agent"
    );

    let oci = OciRegistryClient::new(cfg.registry_insecure);
    let jobs_root = cfg.work_dir.join("jobs");
    tokio::fs::create_dir_all(&jobs_root).await?;

    // Background heartbeat loop so the worker remains online during long builds.
    {
        let hb_client = client.clone();
        let hb_url = format!("{base}/api/v1/workers/{worker_id}/heartbeat");
        let hb_tok = token.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(15));
            loop {
                ticker.tick().await;
                let mut req = hb_client.post(&hb_url).json(&json!({ "status": "online" }));
                if let Some(tok) = &hb_tok {
                    req = req.bearer_auth(tok);
                }
                let _ = req.send().await;
            }
        });
    }

    loop {
        // 1. Poll task lease matching our arch
        let mut lease_req = client
            .post(format!("{base}/api/v1/workers/{worker_id}/lease"))
            .json(&json!({ "arch": cfg.arch }));
        if let Some(tok) = &token {
            lease_req = lease_req.bearer_auth(tok);
        }
        let lease_resp = match lease_req.send().await {
            Ok(r) => r,
            Err(e) => {
                warn!(error = %e, "lease poll failed");
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                continue;
            }
        };

        if lease_resp.status() == reqwest::StatusCode::NO_CONTENT {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            continue;
        }
        if !lease_resp.status().is_success() {
            warn!(status = %lease_resp.status(), "unexpected lease response");
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            continue;
        }

        let task: LeasedTask = match lease_resp.json().await {
            Ok(t) => t,
            Err(e) => {
                warn!(error = %e, "invalid leased task payload");
                continue;
            }
        };
        info!(task_id = %task.task_id, build_id = %task.build_id, nvr = %task.nvr, "leased real build task");

        let res = execute_leased_task(
            &client,
            &base,
            token.as_deref(),
            &cfg,
            &jobs_root,
            runtime.as_ref(),
            &oci,
            &task,
        )
        .await;

        if let Err(err) = res {
            error!(task_id = %task.task_id, error = %format!("{err:#}"), "build task failed");
            let mut fail_req = client
                .post(format!("{base}/api/v1/tasks/{}/fail", task.task_id))
                .json(&json!({ "error": format!("{err:#}") }));
            if let Some(tok) = &token {
                fail_req = fail_req.bearer_auth(tok);
            }
            let _ = fail_req.send().await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_leased_task(
    client: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    cfg: &WorkerFileConfig,
    jobs_root: &Path,
    runtime: &dyn ContainerRuntime,
    oci: &OciRegistryClient,
    task: &LeasedTask,
) -> Result<()> {
    let profile = buildit_distro::parse_and_validate_profile(&task.profile_yaml)?;
    let job_dir = jobs_root.join(&task.task_id);
    let _ = tokio::fs::remove_dir_all(&job_dir).await;
    tokio::fs::create_dir_all(&job_dir).await?;

    let send_log = |stage: &'static str, stream: &'static str, line: String| {
        let client = client.clone();
        let url = format!("{base}/api/v1/tasks/{}/logs", task.task_id);
        let tok = token.map(ToString::to_string);
        async move {
            let mut req = client.post(url).json(&json!({
                "stage": stage,
                "stream": stream,
                "line": line,
            }));
            if let Some(t) = tok {
                req = req.bearer_auth(t);
            }
            let _ = req.send().await;
        }
    };

    // Stage 0: Git clone + recipe prep
    let is_store_source = task.source_uri.starts_with("store://");
    let cloned_opt = if is_store_source {
        send_log(
            "prep",
            "system",
            format!("[stage0] fetching source artifact {}", task.source_uri),
        )
        .await;
        None
    } else {
        send_log(
            "prep",
            "system",
            format!("[stage0] cloning {} (ref={})", task.source_uri, task.source_ref),
        )
        .await;
        let hub_host = extract_host_for_no_proxy(&cfg.hub_url);
        let registry_host = extract_host_for_no_proxy(&cfg.registry);
        let mut bypass: Vec<&str> = Vec::new();
        if let Some(h) = hub_host.as_deref() {
            bypass.push(h);
        }
        if let Some(r) = registry_host.as_deref() {
            bypass.push(r);
        }
        Some(
            clone_git_source_with_proxy(
                &task.source_uri,
                &task.source_ref,
                &job_dir,
                cfg.proxy.is_configured().then_some(&cfg.proxy),
                &bypass,
            )
            .await?,
        )
    };

    // Stream runtime logs to hub
    let (log_tx, mut log_rx) = mpsc::channel::<RuntimeLogLine>(256);
    let log_client = client.clone();
    let log_url = format!("{base}/api/v1/tasks/{}/logs", task.task_id);
    let log_tok = token.map(ToString::to_string);
    let log_pump = tokio::spawn(async move {
        while let Some(item) = log_rx.recv().await {
            let mut req = log_client.post(&log_url).json(&json!({
                "stage": if item.line.starts_with("[stage2]") { "build" } else { "env" },
                "stream": item.stream,
                "line": item.line,
            }));
            if let Some(t) = &log_tok {
                req = req.bearer_auth(t);
            }
            let _ = req.send().await;
        }
    });

    // Ensure base image exists FIRST so Stage 0 sandboxed source prep and dep
    // extraction always have distro tooling without touching the worker host.
    let effective_base_snap = if task.base_repo_snapshot_id.is_empty() {
        task.repo_snapshot_id.clone()
    } else {
        task.base_repo_snapshot_id.clone()
    };
    let base_plan = build_pipeline_plan_with_repos(
        &profile,
        &task.arch,
        &effective_base_snap,
        &task.repo_snapshot_id,
        &cfg.registry,
        &[],
        task.internal_repos.clone(),
        BTreeMap::new(),
    )?;
    let base_ready = if oci.head_manifest(&base_plan.base_image_ref).await.ok().flatten().is_some() {
        if !runtime
            .image_exists_local(&base_plan.base_image_ref)
            .await
            .unwrap_or(false)
        {
            runtime.pull_image(&base_plan.base_image_ref).await?;
        }
        true
    } else {
        runtime
            .image_exists_local(&base_plan.base_image_ref)
            .await
            .unwrap_or(false)
    };
    if !base_ready {
        send_log(
            "env",
            "system",
            format!(
                "[cache] pre-building base image for Stage 0 sandbox: {}",
                base_plan.base_image_ref
            ),
        )
        .await;
        let base_ctx = job_dir.join("base-pre-ctx");
        tokio::fs::create_dir_all(&base_ctx).await?;
        runtime
            .build_image(
                ImageBuildSpec {
                    tag: base_plan.base_image_ref.clone(),
                    context_dir: base_ctx,
                    dockerfile_content: base_plan.base_dockerfile.clone(),
                    platform: None,
                    timeout_secs: cfg.limits.env_build_timeout_secs,
                },
                Some(log_tx.clone()),
            )
            .await?;
        runtime.push_image(&base_plan.base_image_ref).await?;
    }
    let prebuilt_base_pkgs = if !base_ready {
        let driver = driver_for_family(profile.family);
        collect_installed_packages(
            runtime,
            &base_plan.base_image_ref,
            driver.as_ref(),
            &profile,
            None,
            &cfg.limits,
        )
        .await
    } else {
        Vec::new()
    };

    let (stage2_source_dir, source_commit, source_date_epoch, source_sha256, frozen_artifacts) =
        if let Some(cloned) = cloned_opt {
            let epoch = cloned.commit_timestamp;
            // Stage 0 sandboxed source preparation (`.buildit.yaml`, package override, or profile prep_cmd).
            let prep = prepare_source_sandboxed(
                runtime,
                &base_plan.base_image_ref,
                &cloned,
                &job_dir,
                &profile,
                task.source_prep.as_ref(),
                &cfg.limits,
            )
            .await?;
            // Optional Stage 0 source-fetch for remote URLs / lookaside caches.
            run_fetch_cmd_sandboxed(
                runtime,
                &base_plan.base_image_ref,
                &prep.recipe_dir,
                &profile,
                epoch,
                &cfg.limits,
            )
            .await?;
            // Freeze canonical source artifact (`.src.rpm` via `package_cmd`, or internal
            // `src_bundle` tarball for distros without a native source package format).
            let frozen = freeze_source_artifact(
                runtime,
                &base_plan.base_image_ref,
                &prep.recipe_dir,
                &job_dir,
                &profile,
                epoch,
                &cfg.limits,
            )
            .await?;
            send_log(
                "prep",
                "system",
                format!(
                    "[stage0] froze {} source artifact(s): {:?}",
                    frozen.artifacts.len(),
                    frozen
                        .artifacts
                        .iter()
                        .map(|(p, k)| format!(
                            "{}({k})",
                            p.file_name().and_then(|s| s.to_str()).unwrap_or("?")
                        ))
                        .collect::<Vec<_>>()
                ),
            )
            .await;
            (
                frozen.stage2_source_dir,
                prep.commit_sha,
                epoch,
                prep.source_sha256,
                frozen.artifacts,
            )
        } else {
            let fetched =
                fetch_store_source(&client, base, &task.task_id, token, &job_dir).await?;
            let commit_hint = (task.source_ref.len() == 40
                && task.source_ref.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| task.source_ref.clone());
            let epoch = task.source_date_epoch;
            let file_sha = sha256_file(&fetched.file_path)?;

            if fetched.is_srpm || task.skip_prep {
                send_log(
                    "prep",
                    "system",
                    format!(
                        "[stage0] using frozen source directly (skip_prep=true, is_srpm={})",
                        fetched.is_srpm
                    ),
                )
                .await;
                (fetched.recipe_dir, commit_hint, epoch, file_sha, Vec::new())
            } else {
                let fake_clone = buildit_worker::ClonedSource {
                    repo_dir: fetched.recipe_dir,
                    commit_sha: commit_hint.clone(),
                    commit_timestamp: epoch,
                };
                let prep = prepare_source_sandboxed(
                    runtime,
                    &base_plan.base_image_ref,
                    &fake_clone,
                    &job_dir,
                    &profile,
                    task.source_prep.as_ref(),
                    &cfg.limits,
                )
                .await?;
                run_fetch_cmd_sandboxed(
                    runtime,
                    &base_plan.base_image_ref,
                    &prep.recipe_dir,
                    &profile,
                    epoch,
                    &cfg.limits,
                )
                .await?;
                let frozen = freeze_source_artifact(
                    runtime,
                    &base_plan.base_image_ref,
                    &prep.recipe_dir,
                    &job_dir,
                    &profile,
                    epoch,
                    &cfg.limits,
                )
                .await?;
                (
                    frozen.stage2_source_dir,
                    commit_hint,
                    epoch,
                    prep.source_sha256,
                    frozen.artifacts,
                )
            }
        };

    // Stage 0 sandboxed dep extraction via ContainerRuntime (NEVER swallow errors!)
    let mut deps = extract_deps_sandboxed(
        runtime,
        &base_plan.base_image_ref,
        &stage2_source_dir,
        &profile,
        &cfg.limits,
    )
    .await?;
    for d in &task.extra_deps {
        if !deps.contains(d) {
            deps.push(d.clone());
        }
    }
    send_log(
        "prep",
        "system",
        format!(
            "[stage0] commit={} sha256={} deps={:?}",
            source_commit.as_deref().unwrap_or("unknown"),
            &source_sha256[..source_sha256.len().min(16)],
            deps
        ),
    )
    .await;

    // Stage 1 + Stage 2: real base/buildroot cache + offline isolated build
    let out_dir = job_dir.join("out");
    let req = PipelineExecutionRequest {
        build_id: task.build_id.clone(),
        package_name: task.package_name.clone(),
        profile: profile.clone(),
        arch: task.arch.clone(),
        base_repo_snapshot_id: effective_base_snap,
        repo_snapshot_id: task.repo_snapshot_id.clone(),
        internal_repos: task.internal_repos.clone(),
        registry: cfg.registry.clone(),
        source_uri: task.source_uri.clone(),
        source_ref: task.source_ref.clone(),
        source_commit,
        source_date_epoch,
        source_sha256: Some(source_sha256),
        source_dir: stage2_source_dir,
        output_dir: out_dir.clone(),
        work_dir: job_dir.join("ctx"),
        resolved_deps: deps,
        platform: None,
        push_to_registry: true,
        compile_cache: Some(CompileCacheConfig {
            mode: task.compile_cache_mode,
            tool: cfg.compile_cache.tool.clone(),
            s3_endpoint: cfg.compile_cache.s3_endpoint.clone(),
            s3_bucket: cfg.compile_cache.s3_bucket.clone(),
            s3_prefix: format!("compile-cache/{}/{}", profile.profile_key(), task.arch),
        }),
        limits: cfg.limits.clone(),
    };

    let mut manifest = run_build_pipeline(&req, runtime, oci, Some(log_tx)).await?;
    manifest.base_cache_hit = base_ready;
    if manifest.base_installed_packages.is_empty() && !prebuilt_base_pkgs.is_empty() {
        manifest.base_installed_packages = prebuilt_base_pkgs;
    }
    // Self-heal base & buildroot inventory if an OCI cache hit has no stored inventory on hub yet.
    if manifest.base_installed_packages.is_empty() {
        let base_inv_url = format!("{base}/api/v1/env-images/{}/packages", manifest.base_env_key);
        let mut req_inv = client.get(&base_inv_url);
        if let Some(t) = token {
            req_inv = req_inv.bearer_auth(t);
        }
        let hub_has_base_inv = match req_inv.send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("count").and_then(|c| c.as_u64()))
                .unwrap_or(0)
                > 0,
            _ => false,
        };
        if !hub_has_base_inv {
            let driver = driver_for_family(profile.family);
            manifest.base_installed_packages = collect_installed_packages(
                runtime,
                &base_plan.base_image_ref,
                driver.as_ref(),
                &profile,
                None,
                &cfg.limits,
            )
            .await;
        }
    }
    if manifest.installed_packages.is_empty() {
        let inv_url = format!("{base}/api/v1/env-images/{}/packages", manifest.env_key);
        let mut req_inv = client.get(&inv_url);
        if let Some(t) = token {
            req_inv = req_inv.bearer_auth(t);
        }
        let hub_has_inv = match req_inv.send().await {
            Ok(resp) if resp.status().is_success() => resp
                .json::<serde_json::Value>()
                .await
                .ok()
                .and_then(|v| v.get("count").and_then(|c| c.as_u64()))
                .unwrap_or(0)
                > 0,
            _ => false,
        };
        if !hub_has_inv {
            let driver = driver_for_family(profile.family);
            manifest.installed_packages = collect_installed_packages(
                runtime,
                &manifest.env_image_ref,
                driver.as_ref(),
                &profile,
                None,
                &cfg.limits,
            )
            .await;
        }
    }
    let _ = log_pump.await;

    // Upload frozen source artifacts (`src` / internal `src_bundle`) and built
    // package artifacts (`.apk` / `.rpm`) to hub, deduplicating by filename.
    let pkg_artifacts = collect_package_artifacts(&out_dir, &profile);
    if pkg_artifacts.is_empty() {
        anyhow::bail!("stage 2 produced zero package artifacts");
    }
    let mut seen_names = std::collections::BTreeSet::new();
    let mut to_upload: Vec<(PathBuf, &'static str)> = Vec::new();
    for (path, kind) in frozen_artifacts {
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("source")
            .to_string();
        if seen_names.insert(fname) {
            to_upload.push((path, kind));
        }
    }
    for path in pkg_artifacts {
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("artifact")
            .to_string();
        if seen_names.insert(fname.clone()) {
            let kind = classify_artifact_kind(&fname);
            to_upload.push((path, kind));
        }
    }
    let mut uploaded = Vec::new();
    for (path, kind) in &to_upload {
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("artifact")
            .to_string();
        let bytes = tokio::fs::read(path).await?;
        let sha256 = sha256_file(path)?;
        let part = reqwest::multipart::Part::bytes(bytes).file_name(filename.clone());
        let form = reqwest::multipart::Form::new()
            .text("arch", task.arch.clone())
            .text("filename", filename.clone())
            .text("kind", (*kind).to_string())
            .text("sha256", sha256.clone())
            .part("file", part);
        let mut up = client
            .post(format!("{base}/api/v1/tasks/{}/artifacts", task.task_id))
            .multipart(form);
        if let Some(t) = token {
            up = up.bearer_auth(t);
        }
        let up_resp = up.send().await?;
        if !up_resp.status().is_success() {
            anyhow::bail!("artifact upload failed for {filename}: HTTP {}", up_resp.status());
        }
        uploaded.push(json!({ "filename": filename, "sha256": sha256 }));
    }

    // Complete task with full reproducibility manifest
    let mut comp = client
        .post(format!("{base}/api/v1/tasks/{}/complete", task.task_id))
        .json(&json!({
            "manifest": manifest,
            "artifacts": uploaded,
        }));
    if let Some(t) = token {
        comp = comp.bearer_auth(t);
    }
    let comp_resp = comp.send().await?;
    if !comp_resp.status().is_success() {
        anyhow::bail!("task complete failed: HTTP {}", comp_resp.status());
    }

    let _ = tokio::fs::remove_dir_all(&job_dir).await;
    Ok(())
}
