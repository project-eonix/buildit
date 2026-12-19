use anyhow::Result;
use clap::{Parser, Subcommand};
use serde_json::json;

#[derive(Parser)]
#[command(name = "buildit", about = "CLI for the buildit multi-distro package build system")]
struct Cli {
    #[arg(long, env = "BUILDIT_HUB_URL", default_value = "http://127.0.0.1:8080")]
    hub: String,
    #[arg(long, env = "BUILDIT_TOKEN")]
    token: Option<String>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show hub overview metrics.
    Overview,
    /// Fetch Prometheus metrics text from /metrics.
    Metrics,
    /// List registered packages across distros.
    Packages,
    /// Register or update a first-class package.
    CreatePkg {
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[arg(long, default_value = "")]
        repo_url: String,
        #[arg(long, default_value = "main")]
        default_ref: String,
        #[arg(long, default_value = "admin")]
        owner: String,
    },
    /// Allow or block a package in a tag (Koji add-pkg).
    AddPkg {
        #[arg(long)]
        tag: String,
        #[arg(long)]
        package: String,
        #[arg(long, default_value = "admin")]
        owner: String,
        #[arg(long)]
        blocked: bool,
    },
    /// List recent builds.
    Builds,
    /// Submit a build from a Git repository.
    Submit {
        #[arg(long)]
        target: String,
        #[arg(long)]
        package: String,
        #[arg(long)]
        nvr: String,
        #[arg(long)]
        source_uri: String,
        #[arg(long, default_value = "main")]
        source_ref: String,
        #[arg(long, value_delimiter = ',')]
        deps: Vec<String>,
        #[arg(long)]
        scratch: bool,
        /// Compile cache mode: "strict" (default) or "fast".
        #[arg(long, default_value = "strict")]
        compile_cache: String,
    },
    /// Promote a succeeded build into a release tag.
    Promote {
        #[arg(long)]
        build_id: String,
        #[arg(long)]
        tag: String,
    },
    /// Fetch SPDX or CycloneDX SBOM for a build.
    Sbom {
        #[arg(long)]
        build_id: String,
        #[arg(long, default_value = "spdx")]
        format: String,
    },
    /// Fetch SLSA v1.0 provenance attestation for a build.
    Provenance {
        #[arg(long)]
        build_id: String,
    },
    /// Inspect failure log tail and dependency diff against last good build.
    Diagnostics {
        #[arg(long)]
        build_id: String,
    },
    /// Trigger or compute reproducibility verification for a build.
    VerifyRepro {
        #[arg(long)]
        build_id: String,
        #[arg(long)]
        compare_build_id: Option<String>,
    },
    /// List isolated side-tags.
    SideTags,
    /// Create a new side-tag branched from a base tag.
    CreateSideTag {
        #[arg(long)]
        base_tag: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// Atomically merge a side-tag back into its base tag.
    MergeSideTag {
        #[arg(long)]
        name: String,
    },
    /// List Chain Build DAGs.
    Chains,
    /// List Mass Rebuilds.
    MassRebuilds,
    /// List multi-region mirrors / CDN endpoints.
    Mirrors,
    /// Trigger mirror synchronization.
    SyncMirror {
        #[arg(long)]
        id: String,
    },
    /// List cached images (base / buildroot).
    Env,
    /// Pre-warm base images for active profiles.
    WarmEnv {
        #[arg(long)]
        distro: Option<String>,
        #[arg(long)]
        arch: Option<String>,
    },
    /// Run reference-counted LRU garbage collection on env cache.
    GcEnv {
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        max_age_hours: Option<u64>,
        #[arg(long)]
        max_total_bytes: Option<u64>,
    },
    /// List loaded distribution profiles.
    Profiles,
    /// List registered worker nodes.
    Workers,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let client = reqwest::Client::new();
    let base = cli.hub.trim_end_matches('/');

    let send_get = |path: &str| {
        let mut req = client.get(format!("{base}{path}"));
        if let Some(tok) = &cli.token {
            req = req.bearer_auth(tok);
        }
        req
    };

    let send_post = |path: &str, body: serde_json::Value| {
        let mut req = client.post(format!("{base}{path}")).json(&body);
        if let Some(tok) = &cli.token {
            req = req.bearer_auth(tok);
        }
        req
    };

    let resp = match cli.command {
        Commands::Overview => send_get("/api/v1/overview").send().await?,
        Commands::Metrics => send_get("/metrics").send().await?,
        Commands::Packages => send_get("/api/v1/packages").send().await?,
        Commands::CreatePkg {
            name,
            description,
            repo_url,
            default_ref,
            owner,
        } => {
            send_post(
                "/api/v1/packages",
                json!({
                    "name": name,
                    "description": description,
                    "upstream_repo_url": repo_url,
                    "default_ref": default_ref,
                    "owner": owner,
                }),
            )
            .send()
            .await?
        }
        Commands::AddPkg {
            tag,
            package,
            owner,
            blocked,
        } => {
            send_post(
                &format!("/api/v1/tags/{tag}/packages"),
                json!({
                    "package_name": package,
                    "owner": owner,
                    "blocked": blocked,
                }),
            )
            .send()
            .await?
        }
        Commands::Builds => send_get("/api/v1/builds").send().await?,
        Commands::Env => send_get("/api/v1/env-images").send().await?,
        Commands::WarmEnv { distro, arch } => {
            send_post(
                "/api/v1/env-images/warm",
                json!({ "distro_profile_id": distro, "arch": arch }),
            )
            .send()
            .await?
        }
        Commands::GcEnv {
            dry_run,
            max_age_hours,
            max_total_bytes,
        } => {
            send_post(
                "/api/v1/env-images/gc",
                json!({
                    "dry_run": dry_run,
                    "max_age_hours": max_age_hours,
                    "max_total_bytes": max_total_bytes,
                }),
            )
            .send()
            .await?
        }
        Commands::Profiles => send_get("/api/v1/distros/profiles").send().await?,
        Commands::Workers => send_get("/api/v1/workers").send().await?,
        Commands::Submit {
            target,
            package,
            nvr,
            source_uri,
            source_ref,
            deps,
            scratch,
            compile_cache,
        } => {
            send_post(
                "/api/v1/builds",
                json!({
                    "target_name": target,
                    "package_name": package,
                    "nvr": nvr,
                    "source_uri": source_uri,
                    "source_ref": source_ref,
                    "build_deps": deps,
                    "is_scratch": scratch,
                    "compile_cache_mode": compile_cache,
                }),
            )
            .send()
            .await?
        }
        Commands::Promote { build_id, tag } => {
            send_post(&format!("/api/v1/tags/{tag}/promote"), json!({ "build_id": build_id }))
                .send()
                .await?
        }
        Commands::Sbom { build_id, format } => {
            send_get(&format!("/api/v1/builds/{build_id}/sbom?format={format}"))
                .send()
                .await?
        }
        Commands::Provenance { build_id } => {
            send_get(&format!("/api/v1/builds/{build_id}/provenance"))
                .send()
                .await?
        }
        Commands::Diagnostics { build_id } => {
            send_get(&format!("/api/v1/builds/{build_id}/diagnostics"))
                .send()
                .await?
        }
        Commands::VerifyRepro {
            build_id,
            compare_build_id,
        } => {
            send_post(
                &format!("/api/v1/builds/{build_id}/verify-repro"),
                json!({ "compare_build_id": compare_build_id }),
            )
            .send()
            .await?
        }
        Commands::SideTags => send_get("/api/v1/side-tags").send().await?,
        Commands::CreateSideTag { base_tag, name } => {
            send_post(
                "/api/v1/side-tags",
                json!({ "base_tag": base_tag, "name": name }),
            )
            .send()
            .await?
        }
        Commands::MergeSideTag { name } => {
            send_post(&format!("/api/v1/side-tags/{name}/merge"), json!({}))
                .send()
                .await?
        }
        Commands::Chains => send_get("/api/v1/chains").send().await?,
        Commands::MassRebuilds => send_get("/api/v1/mass-rebuilds").send().await?,
        Commands::Mirrors => send_get("/api/v1/mirrors").send().await?,
        Commands::SyncMirror { id } => {
            send_post(&format!("/api/v1/mirrors/{id}/sync"), json!({}))
                .send()
                .await?
        }
    };

    let status = resp.status();
    let text = resp.text().await?;
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
        println!("{}", serde_json::to_string_pretty(&val)?);
    } else {
        println!("{text}");
    }
    if !status.is_success() {
        anyhow::bail!("request failed with HTTP {status}");
    }
    Ok(())
}
