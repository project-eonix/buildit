use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use buildit_core::{
    CompileCacheConfig, CompileCacheMode, ContainerRuntime, DistroProfile, ImageBuildSpec,
    RuntimeLogLine,
};
use buildit_distro::load_profile_file;
use buildit_runtime::{DockerBuildKitRuntime, KubernetesPodRuntime};
use buildit_storage::OciRegistryClient;
use buildit_worker::{
    PipelineExecutionRequest, build_pipeline_plan, classify_artifact_kind,
    clone_and_prepare_git_source, collect_package_artifacts, extract_deps_sandboxed,
    run_build_pipeline, sha256_file,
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
        #[arg(long, default_value = "aarch64")]
        arch: String,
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
        #[arg(long, default_value = ".buildit-worker-tmp")]
        work_dir: PathBuf,
    },
    /// Register with buildit-hub, poll real task leases, run Docker builds, and upload artifacts.
    Agent {
        #[arg(long, env = "BUILDIT_HUB_URL", default_value = "http://127.0.0.1:8080")]
        hub_url: String,
        #[arg(long, env = "BUILDIT_WORKER_NAME", default_value = "worker-local")]
        name: String,
        #[arg(long, env = "BUILDIT_WORKER_ARCH", default_value = "aarch64")]
        arch: String,
        #[arg(long, env = "BUILDIT_REGISTRY", default_value = "127.0.0.1:5000")]
        registry: String,
        #[arg(long, env = "BUILDIT_WORKER_TOKEN")]
        token: Option<String>,
        #[arg(long, env = "BUILDIT_RUNTIME_KIND", default_value = "docker")]
        runtime_kind: String,
        #[arg(long, default_value = ".buildit-worker-work")]
        work_dir: PathBuf,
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
    repo_snapshot_id: String,
    source_uri: String,
    source_ref: String,
    profile_yaml: String,
    extra_deps: Vec<String>,
    #[serde(default)]
    compile_cache_mode: CompileCacheMode,
}

fn sandbox_image_for(profile: &DistroProfile) -> String {
    profile
        .buildroot
        .bootstrap_image
        .clone()
        .unwrap_or_else(|| "docker.io/library/alpine:3.24".into())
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
            work_dir,
        } => {
            let loaded = load_profile_file(&profile)?;
            let prep = clone_and_prepare_git_source(&source_uri, &source_ref, &loaded, &work_dir).await?;
            let deps = extract_deps_sandboxed(&sandbox_image_for(&loaded), &prep.recipe_dir, &loaded)
                .await
                .unwrap_or_default();
            info!(?deps, commit = ?prep.commit_sha, "stage 0 prep finished");

            let out_dir = work_dir.join("out");
            let _ = tokio::fs::remove_dir_all(&out_dir).await;
            let rt = DockerBuildKitRuntime::default();
            let oci = OciRegistryClient::new(true);
            let req = PipelineExecutionRequest {
                build_id: uuid::Uuid::new_v4().to_string(),
                package_name,
                profile: loaded.clone(),
                arch,
                repo_snapshot_id: snapshot,
                registry,
                source_uri,
                source_ref,
                source_commit: prep.commit_sha,
                source_sha256: Some(prep.source_sha256),
                source_dir: prep.recipe_dir,
                output_dir: out_dir.clone(),
                work_dir: work_dir.join("ctx"),
                resolved_deps: deps,
                platform: None,
                push_to_registry: true,
                compile_cache: None,
            };
            let manifest = run_build_pipeline(&req, &rt, &oci, None).await?;
            let artifacts = collect_package_artifacts(&out_dir, &loaded);
            println!("{}", serde_json::to_string_pretty(&json!({
                "manifest": manifest,
                "artifacts": artifacts,
            }))?);
        }
        Commands::Agent {
            hub_url,
            name,
            arch,
            registry,
            token,
            runtime_kind,
            work_dir,
        } => {
            run_agent(hub_url, name, arch, registry, token, runtime_kind, work_dir).await?;
        }
    }
    Ok(())
}

async fn run_agent(
    hub_url: String,
    name: String,
    arch: String,
    registry: String,
    token: Option<String>,
    runtime_kind: String,
    work_dir: PathBuf,
) -> Result<()> {
    let client = reqwest::Client::new();
    let base = hub_url.trim_end_matches('/').to_string();
    let reg_url = format!("{base}/api/v1/workers/register");

    let runtime: Box<dyn ContainerRuntime> = if runtime_kind.eq_ignore_ascii_case("kubernetes") {
        let ns = std::env::var("BUILDIT_K8S_NAMESPACE").unwrap_or_else(|_| "buildit".into());
        let sa = std::env::var("BUILDIT_K8S_SERVICE_ACCOUNT")
            .unwrap_or_else(|_| "buildit-worker".into());
        let rc = std::env::var("BUILDIT_K8S_RUNTIME_CLASS")
            .ok()
            .filter(|s| !s.is_empty());
        Box::new(KubernetesPodRuntime::new(ns, sa, rc))
    } else {
        Box::new(DockerBuildKitRuntime::default())
    };

    let mut req = client.post(&reg_url).json(&RegisterPayload {
        name: &name,
        arch: &arch,
        runtime_kind: runtime.kind(),
        concurrency: 1,
    });
    if let Some(tok) = &token {
        req = req.bearer_auth(tok);
    }
    let resp = req.send().await.context("failed to register with buildit-hub")?;
    if !resp.status().is_success() {
        anyhow::bail!("worker registration failed: HTTP {}", resp.status());
    }
    let body: serde_json::Value = resp.json().await?;
    let worker_id = body
        .get("id")
        .and_then(|v| v.as_str())
        .context("missing worker id in register response")?
        .to_string();
    info!(worker_id = %worker_id, arch = %arch, runtime = %runtime.kind(), registry = %registry, "registered buildit-worker agent");

    let oci = OciRegistryClient::new(true);

    loop {
        // 1. Heartbeat
        let mut hb = client
            .post(format!("{base}/api/v1/workers/{worker_id}/heartbeat"))
            .json(&json!({ "status": "online" }));
        if let Some(tok) = &token {
            hb = hb.bearer_auth(tok);
        }
        let _ = hb.send().await;

        // 2. Poll task lease matching our arch
        let mut lease_req = client
            .post(format!("{base}/api/v1/workers/{worker_id}/lease"))
            .json(&json!({ "arch": arch }));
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
            &registry,
            &work_dir,
            runtime.as_ref(),
            &oci,
            &task,
        )
        .await;

        if let Err(err) = res {
            error!(task_id = %task.task_id, error = %err, "build task failed");
            let mut fail_req = client
                .post(format!("{base}/api/v1/tasks/{}/fail", task.task_id))
                .json(&json!({ "error": err.to_string() }));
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
    registry: &str,
    work_root: &Path,
    runtime: &dyn ContainerRuntime,
    oci: &OciRegistryClient,
    task: &LeasedTask,
) -> Result<()> {
    let profile = buildit_distro::parse_and_validate_profile(&task.profile_yaml)?;
    let job_dir = work_root.join(&task.task_id);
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
    send_log(
        "prep",
        "system",
        format!("[stage0] cloning {} (ref={})", task.source_uri, task.source_ref),
    )
    .await;
    let prep =
        clone_and_prepare_git_source(&task.source_uri, &task.source_ref, &profile, &job_dir)
            .await?;

    // Stream Docker/BuildKit runtime logs to hub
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

    // Ensure base image exists FIRST so Stage 0 sandboxed dep extraction always has
    // distro tooling (e.g. `rpmspec` in Fedora base, `sh`/`APKBUILD` in Alpine base),
    // even when minimal `bootstrap_image` lacks `rpm-build`.
    let base_plan = build_pipeline_plan(
        &profile,
        &task.arch,
        &task.repo_snapshot_id,
        registry,
        &[],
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
                },
                Some(log_tx.clone()),
            )
            .await?;
        runtime.push_image(&base_plan.base_image_ref).await?;
    }

    // Stage 0 sandboxed dep extraction (NEVER swallow errors!)
    let mut deps =
        extract_deps_sandboxed(&base_plan.base_image_ref, &prep.recipe_dir, &profile).await?;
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
            prep.commit_sha.as_deref().unwrap_or("unknown"),
            &prep.source_sha256[..16],
            deps
        ),
    )
    .await;

    // Stage 1 + Stage 2: real base/buildroot cache + offline (--network=none) build
    let out_dir = job_dir.join("out");
    let req = PipelineExecutionRequest {
        build_id: task.build_id.clone(),
        package_name: task.package_name.clone(),
        profile: profile.clone(),
        arch: task.arch.clone(),
        repo_snapshot_id: task.repo_snapshot_id.clone(),
        registry: registry.to_string(),
        source_uri: task.source_uri.clone(),
        source_ref: task.source_ref.clone(),
        source_commit: prep.commit_sha,
        source_sha256: Some(prep.source_sha256),
        source_dir: prep.recipe_dir,
        output_dir: out_dir.clone(),
        work_dir: job_dir.join("ctx"),
        resolved_deps: deps,
        platform: None,
        push_to_registry: true,
        compile_cache: Some(CompileCacheConfig {
            mode: task.compile_cache_mode,
            tool: std::env::var("BUILDIT_COMPILE_CACHE_TOOL")
                .unwrap_or_else(|_| "sccache".into()),
            s3_endpoint: std::env::var("BUILDIT_S3_ENDPOINT").ok(),
            s3_bucket: std::env::var("BUILDIT_S3_BUCKET").ok(),
            s3_prefix: format!("compile-cache/{}/{}", profile.profile_key(), task.arch),
        }),
    };

    let mut manifest = run_build_pipeline(&req, runtime, oci, Some(log_tx)).await?;
    manifest.base_cache_hit = base_ready;
    let _ = log_pump.await;

    // Upload built artifacts (.apk / .rpm / .src.rpm) to hub
    let artifacts = collect_package_artifacts(&out_dir, &profile);
    if artifacts.is_empty() {
        anyhow::bail!("stage 2 produced zero package artifacts");
    }
    let mut uploaded = Vec::new();
    for path in &artifacts {
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("artifact")
            .to_string();
        let bytes = tokio::fs::read(path).await?;
        let sha256 = sha256_file(path)?;
        let kind = classify_artifact_kind(&filename);
        let part = reqwest::multipart::Part::bytes(bytes).file_name(filename.clone());
        let form = reqwest::multipart::Form::new()
            .text("arch", task.arch.clone())
            .text("filename", filename.clone())
            .text("kind", kind.to_string())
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
