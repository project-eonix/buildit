mod format;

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
    /// Optional path to a custom PEM CA certificate bundle for internal HTTPS hubs.
    #[arg(long, env = "BUILDIT_CA_CERT")]
    ca_cert: Option<std::path::PathBuf>,
    /// Skip TLS certificate verification (use only for dev/internal hubs).
    #[arg(long, env = "BUILDIT_INSECURE")]
    insecure: bool,
    /// Output raw JSON instead of human-friendly text.
    #[arg(short = 'j', long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
pub(crate) enum Commands {
    /// Show hub overview metrics.
    Overview,
    /// Fetch Prometheus metrics text from /metrics.
    Metrics,
    /// List registered packages across distros.
    Packages,
    /// Inspect a single package (upstream repo, tag bindings, builds, artifact links).
    Package {
        /// Package name.
        name: String,
    },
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
        /// Optional JSON map of distro/family source prep overrides
        /// (e.g. '{"rpm":{"prep_cmd":"...","recipe_subdir":"..."}}').
        #[arg(long)]
        source_prep_json: Option<String>,
    },
    /// List configured tags.
    Tags,
    /// Create or update a build/release tag.
    CreateTag {
        #[arg(long)]
        name: String,
        #[arg(long)]
        distro: String,
        #[arg(long, value_delimiter = ',')]
        parent_tags: Vec<String>,
        #[arg(long)]
        locked: bool,
        #[arg(long, default_value = "")]
        description: String,
    },
    /// List configured build targets.
    Targets,
    /// Create or update a build target.
    CreateTarget {
        #[arg(long)]
        name: String,
        #[arg(long)]
        distro: String,
        #[arg(long)]
        build_tag: String,
        #[arg(long)]
        dest_tag: String,
        /// Target architectures (comma-separated; omit to inherit from distro profile).
        #[arg(long, value_delimiter = ',')]
        arches: Vec<String>,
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
    /// List packages allowed or blocked in a tag.
    TagPackages {
        /// Tag name.
        tag: String,
    },
    /// List published packages and download links in one or all tag repositories.
    TagRepo {
        /// Optional tag name (omit to list repositories for all active tags).
        tag: Option<String>,
        /// Filter by distribution profile ID (when listing all tags).
        #[arg(long)]
        distro: Option<String>,
        /// Filter by architecture (e.g. x86_64, aarch64, noarch, src).
        #[arg(long)]
        arch: Option<String>,
        /// Filter by artifact kind (e.g. pkg, debug, src).
        #[arg(long)]
        kind: Option<String>,
        /// Filter by registered package name.
        #[arg(long)]
        package: Option<String>,
        /// Case-insensitive substring filter on filename, path, package, or NVR.
        #[arg(long)]
        search: Option<String>,
        /// Also print repository metadata files (repomd.xml, APKINDEX.tar.gz, etc.).
        #[arg(long)]
        metadata: bool,
        /// Include archived tags when listing all tag repositories.
        #[arg(long)]
        include_archived: bool,
    },
    /// List recent builds.
    Builds {
        #[arg(long)]
        distro: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        package: Option<String>,
        #[arg(long)]
        arch: Option<String>,
        #[arg(long)]
        state: Option<String>,
    },
    /// Inspect a single build (manifest, snapshots, internal repos, installed packages).
    Build {
        /// Build UUID.
        build_id: String,
    },
    /// Fetch stored logs for a build.
    Logs {
        /// Build UUID.
        build_id: String,
    },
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
        /// Target architectures (comma-separated; omit to use target defaults).
        #[arg(long, value_delimiter = ',')]
        arch: Vec<String>,
        #[arg(long)]
        scratch: bool,
        /// Compile cache mode: "strict" (default) or "fast".
        #[arg(long, default_value = "strict")]
        compile_cache: String,
        /// Optional Stage 0 sandboxed prep command override.
        #[arg(long)]
        prep_cmd: Option<String>,
        /// Optional subdirectory containing packaging recipe files.
        #[arg(long)]
        recipe_subdir: Option<String>,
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
    /// List installed packages captured inside a cached env image.
    EnvPackages {
        /// Environment image key (`env_key`).
        env_key: String,
        /// Optional package origin filter: "external" or "internal".
        #[arg(long)]
        source: Option<String>,
        /// Optional case-insensitive substring filter on name, version, release, or checksum.
        #[arg(long)]
        search: Option<String>,
    },
    /// List recorded repository metadata snapshots.
    RepoSnapshots {
        #[arg(long)]
        distro: Option<String>,
        #[arg(long)]
        arch: Option<String>,
        #[arg(long)]
        tag: Option<String>,
    },
    /// Lazily probe external and internal repo metadata without eager base builds.
    RefreshSnapshots {
        #[arg(long)]
        distro: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        arch: Option<String>,
        /// Also re-probe pinned / immutable repositories.
        #[arg(long)]
        force_pinned: bool,
    },
    /// Reverse-lookup builds impacted by a specific installed dependency package.
    ImpactedBuilds {
        /// Installed package name (e.g. glibc, openssl-libs, musl).
        pkg_name: String,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        release: Option<String>,
        #[arg(long)]
        arch: Option<String>,
        #[arg(long)]
        distro: Option<String>,
    },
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
    /// Remove a retired or offline worker record.
    DeleteWorker {
        /// Worker UUID.
        worker_id: String,
    },
    /// Manage Git webhooks (GitHub, GitLab, Gitea).
    Webhook {
        #[command(subcommand)]
        action: WebhookAction,
    },
}

#[derive(Subcommand)]
pub(crate) enum WebhookAction {
    /// List configured webhook rules (secrets redacted).
    List,
    /// Create a webhook rule.
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        provider: String,
        #[arg(long)]
        repo_url: String,
        #[arg(long)]
        package_name: Option<String>,
        #[arg(long, default_value = "*")]
        branch_pattern: String,
        #[arg(long)]
        target: String,
        #[arg(long)]
        secret: String,
        #[arg(long)]
        status_token: Option<String>,
        #[arg(long)]
        api_base_url: Option<String>,
        /// Trigger formal builds instead of scratch builds on PR/MR events.
        #[arg(long)]
        formal_on_pr: bool,
        /// Trigger formal builds instead of scratch builds on push/tag events.
        #[arg(long)]
        formal_on_push: bool,
    },
    /// Update an existing webhook rule.
    Update {
        /// Webhook UUID.
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        repo_url: Option<String>,
        #[arg(long)]
        package_name: Option<String>,
        #[arg(long)]
        branch_pattern: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        secret: Option<String>,
        #[arg(long)]
        status_token: Option<String>,
        #[arg(long)]
        clear_status_token: bool,
        #[arg(long)]
        api_base_url: Option<String>,
        #[arg(long)]
        scratch_on_pr: Option<bool>,
        #[arg(long)]
        scratch_on_push: Option<bool>,
        #[arg(long)]
        enabled: Option<bool>,
    },
    /// Delete a webhook rule.
    Delete {
        /// Webhook UUID.
        id: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut client_builder = reqwest::Client::builder();
    if let Some(ca_path) = &cli.ca_cert {
        let pem = std::fs::read(ca_path)?;
        let cert = reqwest::Certificate::from_pem(&pem)?;
        client_builder = client_builder.add_root_certificate(cert);
    }
    if cli.insecure {
        client_builder = client_builder.danger_accept_invalid_certs(true);
    }
    let client = client_builder.build()?;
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

    let send_delete = |path: &str| {
        let mut req = client.delete(format!("{base}{path}"));
        if let Some(tok) = &cli.token {
            req = req.bearer_auth(tok);
        }
        req
    };

    let send_patch = |path: &str, body: serde_json::Value| {
        let mut req = client.patch(format!("{base}{path}")).json(&body);
        if let Some(tok) = &cli.token {
            req = req.bearer_auth(tok);
        }
        req
    };

    let mut env_pkg_filter: Option<(Option<&str>, Option<&str>)> = None;

    let resp = match &cli.command {
        Commands::Overview => send_get("/api/v1/overview").send().await?,
        Commands::Metrics => send_get("/metrics").send().await?,
        Commands::Packages => send_get("/api/v1/packages").send().await?,
        Commands::Package { name } => {
            send_get(&format!("/api/v1/packages/{}", encode_path_segment(name)))
                .send()
                .await?
        }
        Commands::CreatePkg {
            name,
            description,
            repo_url,
            default_ref,
            owner,
            source_prep_json,
        } => {
            let source_prep: serde_json::Value = match source_prep_json {
                Some(raw) => serde_json::from_str(raw)?,
                None => json!({}),
            };
            send_post(
                "/api/v1/packages",
                json!({
                    "name": name,
                    "description": description,
                    "upstream_repo_url": repo_url,
                    "default_ref": default_ref,
                    "owner": owner,
                    "source_prep": source_prep,
                }),
            )
            .send()
            .await?
        }
        Commands::Tags => send_get("/api/v1/tags").send().await?,
        Commands::CreateTag {
            name,
            distro,
            parent_tags,
            locked,
            description,
        } => {
            send_post(
                "/api/v1/tags",
                json!({
                    "name": name,
                    "distro_profile_id": distro,
                    "parent_tags": parent_tags,
                    "locked": locked,
                    "description": description,
                }),
            )
            .send()
            .await?
        }
        Commands::Targets => send_get("/api/v1/targets").send().await?,
        Commands::CreateTarget {
            name,
            distro,
            build_tag,
            dest_tag,
            arches,
        } => {
            send_post(
                "/api/v1/targets",
                json!({
                    "name": name,
                    "distro_profile_id": distro,
                    "build_tag": build_tag,
                    "dest_tag": dest_tag,
                    "enabled_arches": arches,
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
                &format!("/api/v1/tags/{}/packages", encode_path_segment(tag)),
                json!({
                    "package_name": package,
                    "owner": owner,
                    "blocked": blocked,
                }),
            )
            .send()
            .await?
        }
        Commands::TagPackages { tag } => {
            send_get(&format!("/api/v1/tags/{}/packages", encode_path_segment(tag)))
                .send()
                .await?
        }
        Commands::TagRepo {
            tag,
            distro,
            arch,
            kind,
            package,
            search,
            include_archived,
            ..
        } => {
            let mut params: Vec<(&str, &str)> = Vec::new();
            if let Some(a) = arch.as_deref() {
                params.push(("arch", a));
            }
            if let Some(k) = kind.as_deref() {
                params.push(("kind", k));
            }
            if let Some(p) = package.as_deref() {
                params.push(("package", p));
            }
            if let Some(s) = search.as_deref() {
                params.push(("search", s));
            }
            if let Some(t) = tag.as_deref() {
                send_get(&format!("/api/v1/tags/{}/repo", encode_path_segment(t)))
                    .query(&params)
                    .send()
                    .await?
            } else {
                if let Some(d) = distro.as_deref() {
                    params.push(("distro", d));
                }
                if *include_archived {
                    params.push(("include_archived", "true"));
                }
                send_get("/api/v1/repos").query(&params).send().await?
            }
        }
        Commands::Builds {
            distro,
            target,
            tag,
            package,
            arch,
            state,
        } => {
            let mut params: Vec<(&str, &str)> = Vec::new();
            if let Some(d) = distro.as_deref() {
                params.push(("distro", d));
            }
            if let Some(t) = target.as_deref() {
                params.push(("target", t));
            }
            if let Some(tg) = tag.as_deref() {
                params.push(("tag", tg));
            }
            if let Some(p) = package.as_deref() {
                params.push(("package", p));
            }
            if let Some(a) = arch.as_deref() {
                params.push(("arch", a));
            }
            if let Some(s) = state.as_deref() {
                params.push(("state", s));
            }
            send_get("/api/v1/builds").query(&params).send().await?
        }
        Commands::Build { build_id } => {
            send_get(&format!("/api/v1/builds/{}", encode_path_segment(build_id)))
                .send()
                .await?
        }
        Commands::Logs { build_id } => {
            send_get(&format!(
                "/api/v1/builds/{}/logs",
                encode_path_segment(build_id)
            ))
            .send()
            .await?
        }
        Commands::Env => send_get("/api/v1/env-images").send().await?,
        Commands::EnvPackages {
            env_key,
            source,
            search,
        } => {
            env_pkg_filter = Some((source.as_deref(), search.as_deref()));
            send_get(&format!(
                "/api/v1/env-images/{}/packages",
                encode_path_segment(env_key)
            ))
            .send()
            .await?
        }
        Commands::RepoSnapshots { distro, arch, tag } => {
            let mut params: Vec<(&str, &str)> = Vec::new();
            if let Some(d) = distro.as_deref() {
                params.push(("distro", d));
            }
            if let Some(a) = arch.as_deref() {
                params.push(("arch", a));
            }
            if let Some(t) = tag.as_deref() {
                params.push(("tag", t));
            }
            send_get("/api/v1/repo-snapshots")
                .query(&params)
                .send()
                .await?
        }
        Commands::RefreshSnapshots {
            distro,
            tag,
            arch,
            force_pinned,
        } => {
            send_post(
                "/api/v1/repo-snapshots/refresh",
                json!({
                    "distro_profile_id": distro,
                    "tag_name": tag,
                    "arch": arch,
                    "force_pinned": force_pinned,
                }),
            )
            .send()
            .await?
        }
        Commands::ImpactedBuilds {
            pkg_name,
            version,
            release,
            arch,
            distro,
        } => {
            let mut params: Vec<(&str, &str)> = Vec::new();
            if let Some(v) = version.as_deref() {
                params.push(("version", v));
            }
            if let Some(r) = release.as_deref() {
                params.push(("release", r));
            }
            if let Some(a) = arch.as_deref() {
                params.push(("arch", a));
            }
            if let Some(d) = distro.as_deref() {
                params.push(("distro", d));
            }
            send_get(&format!(
                "/api/v1/packages/{}/impacted-builds",
                encode_path_segment(pkg_name)
            ))
            .query(&params)
            .send()
            .await?
        }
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
        Commands::DeleteWorker { worker_id } => {
            send_delete(&format!(
                "/api/v1/workers/{}",
                encode_path_segment(worker_id)
            ))
            .send()
            .await?
        }
        Commands::Submit {
            target,
            package,
            nvr,
            source_uri,
            source_ref,
            deps,
            arch,
            scratch,
            compile_cache,
            prep_cmd,
            recipe_subdir,
        } => {
            let source_prep = if prep_cmd.is_some() || recipe_subdir.is_some() {
                Some(json!({
                    "prep_cmd": prep_cmd,
                    "recipe_subdir": recipe_subdir,
                }))
            } else {
                None
            };
            send_post(
                "/api/v1/builds",
                json!({
                    "target_name": target,
                    "package_name": package,
                    "nvr": nvr,
                    "source_uri": source_uri,
                    "source_ref": source_ref,
                    "arches": arch,
                    "build_deps": deps,
                    "is_scratch": scratch,
                    "compile_cache_mode": compile_cache,
                    "source_prep": source_prep,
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
        Commands::Webhook { action } => match action {
            WebhookAction::List => send_get("/api/v1/webhooks").send().await?,
            WebhookAction::Create {
                name,
                provider,
                repo_url,
                package_name,
                branch_pattern,
                target,
                secret,
                status_token,
                api_base_url,
                formal_on_pr,
                formal_on_push,
            } => {
                send_post(
                    "/api/v1/webhooks",
                    json!({
                        "name": name,
                        "provider": provider,
                        "repo_url": repo_url,
                        "package_name": package_name,
                        "branch_pattern": branch_pattern,
                        "target_name": target,
                        "secret": secret,
                        "status_token": status_token,
                        "api_base_url": api_base_url,
                        "scratch_on_pr": !*formal_on_pr,
                        "scratch_on_push": !*formal_on_push,
                    }),
                )
                .send()
                .await?
            }
            WebhookAction::Update {
                id,
                name,
                provider,
                repo_url,
                package_name,
                branch_pattern,
                target,
                secret,
                status_token,
                clear_status_token,
                api_base_url,
                scratch_on_pr,
                scratch_on_push,
                enabled,
            } => {
                let mut body = serde_json::Map::new();
                if let Some(v) = name {
                    body.insert("name".into(), json!(v));
                }
                if let Some(v) = provider {
                    body.insert("provider".into(), json!(v));
                }
                if let Some(v) = repo_url {
                    body.insert("repo_url".into(), json!(v));
                }
                if let Some(v) = package_name {
                    body.insert("package_name".into(), json!(v));
                }
                if let Some(v) = branch_pattern {
                    body.insert("branch_pattern".into(), json!(v));
                }
                if let Some(v) = target {
                    body.insert("target_name".into(), json!(v));
                }
                if let Some(v) = secret {
                    body.insert("secret".into(), json!(v));
                }
                if let Some(v) = status_token {
                    body.insert("status_token".into(), json!(v));
                }
                if *clear_status_token {
                    body.insert("clear_status_token".into(), json!(true));
                }
                if let Some(v) = api_base_url {
                    body.insert("api_base_url".into(), json!(v));
                }
                if let Some(v) = scratch_on_pr {
                    body.insert("scratch_on_pr".into(), json!(v));
                }
                if let Some(v) = scratch_on_push {
                    body.insert("scratch_on_push".into(), json!(v));
                }
                if let Some(v) = enabled {
                    body.insert("enabled".into(), json!(v));
                }
                send_patch(
                    &format!("/api/v1/webhooks/{}", encode_path_segment(id)),
                    serde_json::Value::Object(body),
                )
                .send()
                .await?
            }
            WebhookAction::Delete { id } => {
                send_delete(&format!("/api/v1/webhooks/{}", encode_path_segment(id)))
                    .send()
                    .await?
            }
        },
    };

    let status = resp.status();
    let text = resp.text().await?;
    let mut parsed_json = serde_json::from_str::<serde_json::Value>(&text).ok();
    if let (Some(val), Some((source_filter, search_filter))) = (&mut parsed_json, env_pkg_filter)
        && (source_filter.is_some() || search_filter.is_some())
    {
        filter_env_packages_json(val, source_filter, search_filter);
    }

    if cli.json {
        if let Some(val) = parsed_json {
            println!("{}", serde_json::to_string_pretty(&val)?);
        } else if !text.is_empty() {
            println!("{text}");
        }
        if !status.is_success() {
            anyhow::bail!("request failed with HTTP {status}");
        }
        return Ok(());
    }

    if !status.is_success() {
        return Err(format::format_http_error(status, &text));
    }

    let rendered = format::format_response_with_base(
        &cli.command,
        parsed_json.as_ref(),
        &text,
        Some(base),
        format::Style::detect(),
    );
    if !rendered.is_empty() {
        println!("{rendered}");
    }
    Ok(())
}

fn encode_path_segment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~');
        if is_unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn filter_env_packages_json(
    val: &mut serde_json::Value,
    source: Option<&str>,
    search: Option<&str>,
) {
    let Some(obj) = val.as_object_mut() else {
        return;
    };
    let Some(pkgs) = obj
        .get("installed_packages")
        .and_then(|v| v.as_array())
        .cloned()
    else {
        return;
    };
    let source_lc = source.map(|s| s.trim().to_ascii_lowercase());
    let search_lc = search.map(|s| s.trim().to_ascii_lowercase());
    let filtered: Vec<serde_json::Value> = pkgs
        .into_iter()
        .filter(|p| {
            if let Some(ref src) = source_lc {
                let psrc = p
                    .get("source")
                    .and_then(|v| v.as_str())
                    .unwrap_or("external")
                    .to_ascii_lowercase();
                if &psrc != src {
                    return false;
                }
            }
            if let Some(ref q) = search_lc
                && !q.is_empty()
            {
                let haystack = [
                    p.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                    p.get("version").and_then(|v| v.as_str()).unwrap_or(""),
                    p.get("release").and_then(|v| v.as_str()).unwrap_or(""),
                    p.get("arch").and_then(|v| v.as_str()).unwrap_or(""),
                    p.get("checksum").and_then(|v| v.as_str()).unwrap_or(""),
                ]
                .join(" ")
                .to_ascii_lowercase();
                if !haystack.contains(q) {
                    return false;
                }
            }
            true
        })
        .collect();
    let count = filtered.len();
    obj.insert("count".to_string(), json!(count));
    obj.insert("installed_packages".to_string(), json!(filtered));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_new_snapshot_and_inventory_subcommands() {
        let cli = Cli::try_parse_from([
            "buildit",
            "repo-snapshots",
            "--distro",
            "fedora-44",
            "--arch",
            "x86_64",
            "--tag",
            "demo-build",
        ])
        .unwrap();
        match cli.command {
            Commands::RepoSnapshots { distro, arch, tag } => {
                assert_eq!(distro.as_deref(), Some("fedora-44"));
                assert_eq!(arch.as_deref(), Some("x86_64"));
                assert_eq!(tag.as_deref(), Some("demo-build"));
            }
            _ => panic!("expected RepoSnapshots"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "create-tag",
            "--name",
            "demo-build",
            "--distro",
            "fedora-44",
            "--parent-tags",
            "demo-release,demo-updates",
        ])
        .unwrap();
        match cli.command {
            Commands::CreateTag {
                name,
                distro,
                parent_tags,
                ..
            } => {
                assert_eq!(name, "demo-build");
                assert_eq!(distro, "fedora-44");
                assert_eq!(parent_tags, vec!["demo-release", "demo-updates"]);
            }
            _ => panic!("expected CreateTag"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "create-target",
            "--name",
            "demo-target",
            "--distro",
            "fedora-44",
            "--build-tag",
            "demo-build",
            "--dest-tag",
            "demo-candidate",
            "--arches",
            "x86_64,aarch64",
        ])
        .unwrap();
        match cli.command {
            Commands::CreateTarget {
                name,
                distro,
                build_tag,
                dest_tag,
                arches,
            } => {
                assert_eq!(name, "demo-target");
                assert_eq!(distro, "fedora-44");
                assert_eq!(build_tag, "demo-build");
                assert_eq!(dest_tag, "demo-candidate");
                assert_eq!(arches, vec!["x86_64", "aarch64"]);
            }
            _ => panic!("expected CreateTarget"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "refresh-snapshots",
            "--distro",
            "alpine-3.24",
            "--force-pinned",
        ])
        .unwrap();
        match cli.command {
            Commands::RefreshSnapshots {
                distro,
                force_pinned,
                ..
            } => {
                assert_eq!(distro.as_deref(), Some("alpine-3.24"));
                assert!(force_pinned);
            }
            _ => panic!("expected RefreshSnapshots"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "env-packages",
            "abc123",
            "--source",
            "internal",
            "--search",
            "glibc",
        ])
        .unwrap();
        match cli.command {
            Commands::EnvPackages {
                env_key,
                source,
                search,
            } => {
                assert_eq!(env_key, "abc123");
                assert_eq!(source.as_deref(), Some("internal"));
                assert_eq!(search.as_deref(), Some("glibc"));
            }
            _ => panic!("expected EnvPackages"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "impacted-builds",
            "libstdc++",
            "--version",
            "15.1.0",
            "--release",
            "1.fc44",
            "--arch",
            "x86_64",
            "--distro",
            "fedora-44",
        ])
        .unwrap();
        match cli.command {
            Commands::ImpactedBuilds {
                pkg_name,
                version,
                release,
                arch,
                distro,
            } => {
                assert_eq!(pkg_name, "libstdc++");
                assert_eq!(version.as_deref(), Some("15.1.0"));
                assert_eq!(release.as_deref(), Some("1.fc44"));
                assert_eq!(arch.as_deref(), Some("x86_64"));
                assert_eq!(distro.as_deref(), Some("fedora-44"));
            }
            _ => panic!("expected ImpactedBuilds"),
        }
    }

    #[test]
    fn encodes_special_chars_in_package_names() {
        assert_eq!(encode_path_segment("libstdc++"), "libstdc%2B%2B");
        assert_eq!(encode_path_segment("openssl-libs_1.0"), "openssl-libs_1.0");
    }

    #[test]
    fn filters_env_packages_payload_by_source_and_search() {
        let mut payload = json!({
            "env_key": "k1",
            "count": 2,
            "installed_packages": [
                { "name": "glibc", "version": "2.43", "source": "external" },
                { "name": "my-lib", "version": "1.0.0", "source": "internal" }
            ]
        });
        filter_env_packages_json(&mut payload, Some("internal"), Some("my-"));
        assert_eq!(payload["count"], 1);
        assert_eq!(payload["installed_packages"][0]["name"], "my-lib");
    }

    #[test]
    fn parses_global_json_flag_before_and_after_subcommand() {
        let default_cli = Cli::try_parse_from(["buildit", "builds"]).unwrap();
        assert!(!default_cli.json);

        let short_before = Cli::try_parse_from(["buildit", "-j", "builds"]).unwrap();
        assert!(short_before.json);

        let long_before = Cli::try_parse_from(["buildit", "--json", "overview"]).unwrap();
        assert!(long_before.json);

        let short_after = Cli::try_parse_from(["buildit", "builds", "-j"]).unwrap();
        assert!(short_after.json);

        let long_after_args = Cli::try_parse_from([
            "buildit",
            "env-packages",
            "abc123",
            "--source",
            "internal",
            "--json",
        ])
        .unwrap();
        assert!(long_after_args.json);
        match long_after_args.command {
            Commands::EnvPackages {
                env_key, source, ..
            } => {
                assert_eq!(env_key, "abc123");
                assert_eq!(source.as_deref(), Some("internal"));
            }
            _ => panic!("expected EnvPackages"),
        }
    }

    #[test]
    fn parses_webhook_subcommands() {
        let cli = Cli::try_parse_from([
            "buildit",
            "webhook",
            "create",
            "--name",
            "demo-hook",
            "--provider",
            "github",
            "--repo-url",
            "https://github.com/org/repo",
            "--package-name",
            "demo",
            "--branch-pattern",
            "main,release/*",
            "--target",
            "f44-release",
            "--secret",
            "s3cr3t",
            "--formal-on-push",
        ])
        .unwrap();
        match cli.command {
            Commands::Webhook {
                action:
                    WebhookAction::Create {
                        name,
                        provider,
                        package_name,
                        formal_on_pr,
                        formal_on_push,
                        ..
                    },
            } => {
                assert_eq!(name, "demo-hook");
                assert_eq!(provider, "github");
                assert_eq!(package_name.as_deref(), Some("demo"));
                assert!(!formal_on_pr);
                assert!(formal_on_push);
            }
            _ => panic!("expected Webhook Create"),
        }
    }

    #[test]
    fn parses_package_tag_packages_tag_repo_and_builds_filters() {
        let cli = Cli::try_parse_from(["buildit", "package", "demo"]).unwrap();
        match cli.command {
            Commands::Package { name } => assert_eq!(name, "demo"),
            _ => panic!("expected Package"),
        }

        let cli = Cli::try_parse_from(["buildit", "tag-packages", "f44-candidate"]).unwrap();
        match cli.command {
            Commands::TagPackages { tag } => assert_eq!(tag, "f44-candidate"),
            _ => panic!("expected TagPackages"),
        }

        let cli = Cli::try_parse_from([
            "buildit",
            "tag-repo",
            "f44-candidate",
            "--arch",
            "x86_64",
            "--kind",
            "pkg",
            "--search",
            "demo",
            "--metadata",
        ])
        .unwrap();
        match cli.command {
            Commands::TagRepo {
                tag,
                arch,
                kind,
                search,
                metadata,
                ..
            } => {
                assert_eq!(tag.as_deref(), Some("f44-candidate"));
                assert_eq!(arch.as_deref(), Some("x86_64"));
                assert_eq!(kind.as_deref(), Some("pkg"));
                assert_eq!(search.as_deref(), Some("demo"));
                assert!(metadata);
            }
            _ => panic!("expected TagRepo"),
        }

        let all_repos = Cli::try_parse_from([
            "buildit",
            "tag-repo",
            "--distro",
            "alpine-3.24",
            "--include-archived",
        ])
        .unwrap();
        match all_repos.command {
            Commands::TagRepo {
                tag,
                distro,
                include_archived,
                ..
            } => {
                assert!(tag.is_none());
                assert_eq!(distro.as_deref(), Some("alpine-3.24"));
                assert!(include_archived);
            }
            _ => panic!("expected TagRepo"),
        }

        let builds = Cli::try_parse_from([
            "buildit",
            "builds",
            "--tag",
            "f44-candidate",
            "--package",
            "demo",
        ])
        .unwrap();
        match builds.command {
            Commands::Builds { tag, package, .. } => {
                assert_eq!(tag.as_deref(), Some("f44-candidate"));
                assert_eq!(package.as_deref(), Some("demo"));
            }
            _ => panic!("expected Builds"),
        }
    }
}
