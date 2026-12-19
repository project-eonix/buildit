use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use buildit_distro::load_profile_file;
use buildit_worker::build_pipeline_plan;
use clap::{Parser, Subcommand};
use serde::Serialize;
use serde_json::json;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Parser)]
#[command(name = "buildit-worker", about = "Multi-arch containerized build worker for buildit")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Print deterministic L2/L1 cache keys, OCI refs, and rendered Dockerfiles (no Docker required).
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
    /// Register with buildit-hub and poll build task leases.
    Agent {
        #[arg(long, env = "BUILDIT_HUB_URL", default_value = "http://127.0.0.1:8080")]
        hub_url: String,
        #[arg(long, env = "BUILDIT_WORKER_NAME", default_value = "worker-local")]
        name: String,
        #[arg(long, env = "BUILDIT_WORKER_ARCH", default_value = "x86_64")]
        arch: String,
        #[arg(long, env = "BUILDIT_REGISTRY", default_value = "localhost:5000")]
        registry: String,
        #[arg(long, env = "BUILDIT_WORKER_TOKEN")]
        token: Option<String>,
    },
}

#[derive(Serialize)]
struct RegisterPayload<'a> {
    name: &'a str,
    arch: &'a str,
    runtime_kind: &'a str,
    concurrency: u32,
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
            println!("base_env_key : {}", plan.base_env_key);
            println!("env_key      : {}", plan.env_key);
            println!("l2_image_ref : {}", plan.l2_image_ref);
            println!("l1_image_ref : {}", plan.l1_image_ref);
            println!("\n--- L2 Dockerfile ({}) ---\n{}", loaded.buildroot.mode.as_str(), plan.l2_dockerfile);
            println!("--- L1 Dockerfile ---\n{}", plan.l1_dockerfile);
        }
        Commands::Agent {
            hub_url,
            name,
            arch,
            registry,
            token,
        } => {
            let client = reqwest::Client::new();
            let reg_url = format!("{}/api/v1/workers/register", hub_url.trim_end_matches('/'));
            let mut req = client.post(&reg_url).json(&RegisterPayload {
                name: &name,
                arch: &arch,
                runtime_kind: "docker",
                concurrency: 1,
            });
            if let Some(tok) = &token {
                req = req.bearer_auth(tok);
            }
            let resp = req.send().await?;
            let body: serde_json::Value = resp.json().await?;
            let worker_id = body
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            info!(worker_id = %worker_id, arch = %arch, registry = %registry, "registered buildit-worker");

            loop {
                let hb_url = format!(
                    "{}/api/v1/workers/{}/heartbeat",
                    hub_url.trim_end_matches('/'),
                    worker_id
                );
                let mut hb = client.post(&hb_url).json(&json!({ "status": "online" }));
                if let Some(tok) = &token {
                    hb = hb.bearer_auth(tok);
                }
                let _ = hb.send().await;
                tokio::time::sleep(std::time::Duration::from_secs(10)).await;
            }
        }
    }
    Ok(())
}
