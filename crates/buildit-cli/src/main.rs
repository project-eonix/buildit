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
    },
    /// Promote a succeeded build into a release tag.
    Promote {
        #[arg(long)]
        build_id: String,
        #[arg(long)]
        tag: String,
    },
    /// List cached buildroot images (L1 / L2).
    Env,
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
                    "is_scratch": scratch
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
