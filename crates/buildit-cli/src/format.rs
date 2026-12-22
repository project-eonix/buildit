use std::io::IsTerminal;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{Commands, WebhookAction};

#[derive(Debug, Clone, Copy)]
pub struct Style {
    pub color: bool,
}

impl Style {
    pub fn detect() -> Self {
        let is_tty = std::io::stdout().is_terminal();
        let no_color = std::env::var_os("NO_COLOR").is_some();
        let dumb_term = std::env::var("TERM")
            .map(|t| t.eq_ignore_ascii_case("dumb"))
            .unwrap_or(false);
        Self {
            color: is_tty && !no_color && !dumb_term,
        }
    }

    #[cfg(test)]
    pub fn plain() -> Self {
        Self { color: false }
    }

    fn paint(self, text: &str, color: Option<Color>) -> String {
        match (self.color, color) {
            (true, Some(c)) => format!("{}{text}\x1b[0m", c.code()),
            _ => text.to_string(),
        }
    }

    fn bold(self, text: &str) -> String {
        self.paint(text, Some(Color::Bold))
    }

    fn dim(self, text: &str) -> String {
        self.paint(text, Some(Color::Dim))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Color {
    Bold,
    Dim,
    Green,
    Red,
    Yellow,
    Cyan,
    BoldGreen,
    BoldRed,
    BoldYellow,
    BoldCyan,
}

impl Color {
    fn code(self) -> &'static str {
        match self {
            Self::Bold => "\x1b[1m",
            Self::Dim => "\x1b[2m",
            Self::Green => "\x1b[32m",
            Self::Red => "\x1b[31m",
            Self::Yellow => "\x1b[33m",
            Self::Cyan => "\x1b[36m",
            Self::BoldGreen => "\x1b[1;32m",
            Self::BoldRed => "\x1b[1;31m",
            Self::BoldYellow => "\x1b[1;33m",
            Self::BoldCyan => "\x1b[1;36m",
        }
    }
}

fn state_color(state: &str) -> Option<Color> {
    match state {
        "succeeded" | "online" | "active" | "match" | "hit" | "yes" | "allowed"
        | "REPRODUCIBLE" => Some(Color::Green),
        "failed" | "offline" | "blocked" | "mismatch" | "missing" | "NON-REPRODUCIBLE" => {
            Some(Color::Red)
        }
        "queued" | "preparing" | "env_building" | "building" | "signing" | "indexing"
        | "running" | "leased" | "pending" | "scratch" | "scheduled" | "base-hit" | "env-hit"
        | "dry-run" => Some(Color::Yellow),
        "canceled" | "archived" | "merged" | "locked" | "pinned" | "internal" => {
            Some(Color::Cyan)
        }
        _ => None,
    }
}

fn bold_state_color(state: &str) -> Option<Color> {
    match state_color(state) {
        Some(Color::Green) => Some(Color::BoldGreen),
        Some(Color::Red) => Some(Color::BoldRed),
        Some(Color::Yellow) => Some(Color::BoldYellow),
        Some(Color::Cyan) => Some(Color::BoldCyan),
        other => other,
    }
}

#[derive(Debug, Clone)]
struct Cell {
    text: String,
    color: Option<Color>,
}

impl Cell {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: sanitize_cell(&text.into()),
            color: None,
        }
    }

    fn colored(text: impl Into<String>, color: Option<Color>) -> Self {
        Self {
            text: sanitize_cell(&text.into()),
            color,
        }
    }

    fn state(text: impl Into<String>) -> Self {
        let s = sanitize_cell(&text.into());
        let color = state_color(&s);
        Self { text: s, color }
    }
}

fn sanitize_cell(s: &str) -> String {
    let cleaned = s.replace(['\r', '\n', '\t'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "-".to_string()
    } else {
        trimmed.to_string()
    }
}

struct Table {
    headers: Vec<String>,
    right_align: Vec<bool>,
    rows: Vec<Vec<Cell>>,
    indent: usize,
}

impl Table {
    fn new(headers: &[&str]) -> Self {
        Self {
            headers: headers.iter().map(|h| (*h).to_string()).collect(),
            right_align: vec![false; headers.len()],
            rows: Vec::new(),
            indent: 0,
        }
    }

    fn indent(mut self, spaces: usize) -> Self {
        self.indent = spaces;
        self
    }

    fn right_align(mut self, indices: &[usize]) -> Self {
        for &idx in indices {
            if let Some(slot) = self.right_align.get_mut(idx) {
                *slot = true;
            }
        }
        self
    }

    fn add_row(&mut self, row: Vec<Cell>) {
        self.rows.push(row);
    }

    fn render(&self, style: Style) -> String {
        let ncols = self.headers.len();
        let mut widths: Vec<usize> = self.headers.iter().map(|h| h.chars().count()).collect();
        for row in &self.rows {
            for (idx, cell) in row.iter().enumerate().take(ncols) {
                widths[idx] = widths[idx].max(cell.text.chars().count());
            }
        }

        let pad_prefix = " ".repeat(self.indent);
        let mut lines = Vec::with_capacity(self.rows.len() + 1);

        let mut header_line = String::new();
        header_line.push_str(&pad_prefix);
        for (idx, header) in self.headers.iter().enumerate() {
            if idx > 0 {
                header_line.push_str("  ");
            }
            let is_last = idx + 1 == ncols;
            let len = header.chars().count();
            let width = widths[idx];
            if self.right_align[idx] {
                header_line.push_str(&" ".repeat(width.saturating_sub(len)));
                header_line.push_str(&style.bold(header));
            } else {
                header_line.push_str(&style.bold(header));
                if !is_last {
                    header_line.push_str(&" ".repeat(width.saturating_sub(len)));
                }
            }
        }
        lines.push(header_line);

        for row in &self.rows {
            let mut line = String::new();
            line.push_str(&pad_prefix);
            for (idx, &width) in widths.iter().enumerate() {
                if idx > 0 {
                    line.push_str("  ");
                }
                let cell = row
                    .get(idx)
                    .cloned()
                    .unwrap_or_else(|| Cell::plain("-"));
                let is_last = idx + 1 == ncols;
                let len = cell.text.chars().count();
                let painted = style.paint(&cell.text, cell.color);
                if self.right_align[idx] {
                    line.push_str(&" ".repeat(width.saturating_sub(len)));
                    line.push_str(&painted);
                } else {
                    line.push_str(&painted);
                    if !is_last {
                        line.push_str(&" ".repeat(width.saturating_sub(len)));
                    }
                }
            }
            lines.push(line);
        }

        lines.join("\n")
    }
}

struct KeyValues {
    indent: usize,
    entries: Vec<(String, String, Option<Color>)>,
}

impl KeyValues {
    fn new(indent: usize) -> Self {
        Self {
            indent,
            entries: Vec::new(),
        }
    }

    fn push(&mut self, key: &str, value: impl Into<String>) {
        self.entries.push((key.to_string(), value.into(), None));
    }

    fn push_colored(&mut self, key: &str, value: impl Into<String>, color: Option<Color>) {
        self.entries.push((key.to_string(), value.into(), color));
    }

    fn push_if_non_empty(&mut self, key: &str, value: Option<&str>) {
        if let Some(v) = value
            && !v.trim().is_empty()
        {
            self.push(key, v.trim());
        }
    }

    fn render(&self, style: Style) -> String {
        let max_key = self
            .entries
            .iter()
            .map(|(k, _, _)| k.chars().count())
            .max()
            .unwrap_or(0);
        let prefix = " ".repeat(self.indent);
        let mut lines = Vec::with_capacity(self.entries.len());
        for (k, v, color) in &self.entries {
            let label = format!("{k}:");
            let pad = " ".repeat((max_key + 1).saturating_sub(label.chars().count()) + 1);
            lines.push(format!(
                "{prefix}{}{pad}{}",
                style.dim(&label),
                style.paint(v, *color)
            ));
        }
        lines.join("\n")
    }
}

pub fn format_http_error(status: reqwest::StatusCode, text: &str) -> anyhow::Error {
    if let Ok(val) = serde_json::from_str::<Value>(text)
        && let Some(msg) = val
            .get("error")
            .or_else(|| val.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        return anyhow::anyhow!("HTTP {status}: {msg}");
    }
    let trimmed = text.trim();
    if !trimmed.is_empty() {
        anyhow::anyhow!("HTTP {status}: {trimmed}")
    } else {
        anyhow::anyhow!("request failed with HTTP {status}")
    }
}

#[cfg(test)]
pub fn format_response(
    command: &Commands,
    val: Option<&Value>,
    raw_text: &str,
    style: Style,
) -> String {
    format_response_with_base(command, val, raw_text, None, style)
}

pub fn format_response_with_base(
    command: &Commands,
    val: Option<&Value>,
    raw_text: &str,
    hub_base: Option<&str>,
    style: Style,
) -> String {
    match command {
        Commands::Metrics => raw_text.trim_end_matches('\n').to_string(),
        Commands::DeleteWorker { worker_id } => {
            format!("{} worker {worker_id}", style.paint("Deleted", Some(Color::Green)))
        }
        Commands::Webhook {
            action: WebhookAction::Delete { id },
        } => {
            format!("{} webhook {id}", style.paint("Deleted", Some(Color::Green)))
        }
        _ => match val {
            Some(v) => format_json_command(command, v, hub_base, style)
                .unwrap_or_else(|| serde_json::to_string_pretty(v).unwrap_or_else(|_| raw_text.to_string())),
            None => raw_text.trim_end_matches('\n').to_string(),
        },
    }
}

fn format_json_command(
    command: &Commands,
    val: &Value,
    hub_base: Option<&str>,
    style: Style,
) -> Option<String> {
    match command {
        Commands::Overview => format_overview(val, style),
        Commands::Metrics => None,
        Commands::Packages => format_packages(val, style),
        Commands::Package { .. } => format_package_detail(val, hub_base, style),
        Commands::CreatePkg { .. } => format_create_pkg(val, style),
        Commands::Tags => format_tags(val, hub_base, style),
        Commands::CreateTag { .. } => format_create_tag(val, style),
        Commands::Targets => format_targets(val, style),
        Commands::CreateTarget { .. } => format_create_target(val, style),
        Commands::AddPkg { .. } => format_add_pkg(val, style),
        Commands::TagPackages { tag } => format_tag_packages(val, tag, style),
        Commands::TagRepo { metadata, .. } => format_tag_repo(val, *metadata, hub_base, style),
        Commands::Builds { .. } => format_builds(val, style),
        Commands::Build { .. } => format_build_detail(val, hub_base, style),
        Commands::Logs { build_id } => format_logs(val, build_id, style),
        Commands::Submit { .. } => format_submit(val, style),
        Commands::Promote { .. } => format_promote(val, style),
        Commands::Sbom { .. } => format_sbom(val, style),
        Commands::Provenance { .. } => format_provenance(val, style),
        Commands::Diagnostics { .. } => format_diagnostics(val, style),
        Commands::VerifyRepro { .. } => format_verify_repro(val, style),
        Commands::SideTags => format_side_tags(val, style),
        Commands::CreateSideTag { .. } => format_create_side_tag(val, style),
        Commands::MergeSideTag { .. } => format_merge_side_tag(val, style),
        Commands::Chains => format_chains(val, style),
        Commands::MassRebuilds => format_mass_rebuilds(val, style),
        Commands::Mirrors => format_mirrors(val, style),
        Commands::SyncMirror { .. } => format_sync_mirror(val, style),
        Commands::Env => format_env_images(val, style),
        Commands::EnvPackages { .. } => format_env_packages(val, style),
        Commands::RepoSnapshots { .. } => format_repo_snapshots(val, style),
        Commands::RefreshSnapshots { .. } => format_refresh_snapshots(val, style),
        Commands::ImpactedBuilds { .. } => format_impacted_builds(val, style),
        Commands::WarmEnv { .. } => format_warm_env(val, style),
        Commands::GcEnv { .. } => format_gc_env(val, style),
        Commands::Profiles => format_profiles(val, style),
        Commands::Workers => format_workers(val, style),
        Commands::DeleteWorker { .. } => None,
        Commands::Webhook { action } => match action {
            WebhookAction::List => format_webhooks(val, style),
            WebhookAction::Create { .. } => format_webhook_saved(val, "Webhook created:", style),
            WebhookAction::Update { .. } => format_webhook_saved(val, "Webhook updated:", style),
            WebhookAction::Delete { .. } => None,
        },
    }
}

fn resolve_url(hub_base: Option<&str>, path_or_url: &str) -> String {
    if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
        return path_or_url.to_string();
    }
    if let Some(base) = hub_base.map(|b| b.trim_end_matches('/')).filter(|b| !b.is_empty()) {
        if path_or_url.starts_with('/') {
            format!("{base}{path_or_url}")
        } else {
            format!("{base}/{path_or_url}")
        }
    } else {
        path_or_url.to_string()
    }
}

fn encode_url_segment(segment: &str) -> String {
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

fn format_tag_repo_url(distro: &str, tag: &str, hub_base: Option<&str>) -> String {
    let path = format!(
        "/repo/{}/{}/",
        encode_url_segment(distro),
        encode_url_segment(tag)
    );
    resolve_url(hub_base, &path)
}

fn format_overview(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let version = get_str(obj, "version").unwrap_or("unknown");
    let total_builds = get_u64(obj, "total_builds");
    let succeeded = get_u64(obj, "succeeded_builds");
    let active = get_u64(obj, "active_builds");
    let active_tasks = get_u64(obj, "active_tasks");
    let hit_rate = obj
        .get("cache_hit_rate")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let env_count = get_u64(obj, "env_image_count");
    let env_bytes = get_u64(obj, "env_storage_bytes");
    let workers = get_u64(obj, "online_workers");
    let distros = get_u64(obj, "distro_count");
    let packages = get_u64(obj, "package_count");

    let mut kv = KeyValues::new(2);
    kv.push(
        "Builds",
        format!("{total_builds} total ({succeeded} succeeded, {active} active)"),
    );
    kv.push("Active Tasks", active_tasks.to_string());
    kv.push("Cache Hit Rate", format!("{hit_rate:.1}%"));
    kv.push(
        "Env Images",
        format!(
            "{env_count} ({})",
            format_bytes(env_bytes)
        ),
    );
    kv.push_colored(
        "Online Workers",
        workers.to_string(),
        if workers > 0 {
            Some(Color::Green)
        } else {
            Some(Color::Yellow)
        },
    );
    kv.push("Distros", distros.to_string());
    kv.push("Packages", packages.to_string());

    Some(format!(
        "{}\n{}",
        style.bold(&format!("buildit hub v{version}")),
        kv.render(style)
    ))
}

fn format_packages(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No packages registered.".to_string());
    }
    let mut table = Table::new(&["NAME", "OWNER", "REF", "BUILDS", "ALLOWED TAGS", "REPO"])
        .right_align(&[3]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let total = get_u64(obj, "build_count");
        let ok = get_u64(obj, "succeeded_count");
        let builds = if total == 0 {
            "0".to_string()
        } else {
            format!("{ok}/{total}")
        };
        let tags = join_str_array(obj.get("allowed_tags"));
        table.add_row(vec![
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "owner").unwrap_or("-")),
            Cell::plain(get_str(obj, "default_ref").unwrap_or("-")),
            Cell::plain(builds),
            Cell::plain(tags),
            Cell::plain(get_str(obj, "upstream_repo_url").unwrap_or("-")),
        ]);
    }
    Some(table.render(style))
}

fn format_create_pkg(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let name = get_str(obj, "name")?;
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("ID", get_str(obj, "id"));
    kv.push_if_non_empty("Owner", get_str(obj, "owner"));
    let repo = get_str(obj, "upstream_repo_url").unwrap_or("");
    let default_ref = get_str(obj, "default_ref").unwrap_or("main");
    if !repo.is_empty() {
        kv.push("Repo", format!("{repo} (ref: {default_ref})"));
    } else {
        kv.push("Default Ref", default_ref);
    }
    kv.push_if_non_empty("Description", get_str(obj, "description"));
    if let Some(prep) = obj.get("source_prep").and_then(Value::as_object)
        && !prep.is_empty()
    {
        let keys: Vec<&str> = prep.keys().map(String::as_str).collect();
        kv.push("Source Prep", keys.join(", "));
    }
    Some(format!(
        "{} {name}\n{}",
        style.paint("Package saved:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_package_detail(val: &Value, hub_base: Option<&str>, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let pkg = obj.get("package")?.as_object()?;
    let name = get_str(pkg, "name")?;

    let mut sections = Vec::new();
    let header = format!("{} {}", style.bold("Package"), style.bold(name));
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Owner", get_str(pkg, "owner"));
    kv.push_if_non_empty("Default Ref", get_str(pkg, "default_ref"));
    kv.push_if_non_empty("Upstream Repo", get_str(pkg, "upstream_repo_url"));
    kv.push_if_non_empty("Description", get_str(pkg, "description"));
    let web_url = resolve_url(hub_base, &format!("/#/packages/{}", encode_url_segment(name)));
    kv.push("Web UI", web_url);
    sections.push(format!("{header}\n{}", kv.render(style)));

    if let Some(bindings) = obj.get("tag_bindings").and_then(Value::as_array)
        && !bindings.is_empty()
    {
        let mut table = Table::new(&["TAG", "STATUS", "OWNER", "ADDED"]).indent(2);
        for item in bindings {
            let Some(tb) = item.as_object() else {
                continue;
            };
            let status = if get_bool(tb, "blocked") {
                "blocked"
            } else {
                "allowed"
            };
            table.add_row(vec![
                Cell::plain(get_str(tb, "tag_name").unwrap_or("-")),
                Cell::colored(status, state_color(status)),
                Cell::plain(get_str(tb, "owner").unwrap_or("-")),
                Cell::plain(format_timestamp(get_str(tb, "added_at"))),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Tag Bindings ({})", bindings.len())),
            table.render(style)
        ));
    }

    if let Some(builds) = obj.get("builds").and_then(Value::as_array)
        && !builds.is_empty()
    {
        if let Some(latest_with_arts) = builds.iter().find(|b| {
            b.get("state").and_then(Value::as_str) == Some("succeeded")
                && b.get("artifacts")
                    .and_then(Value::as_array)
                    .is_some_and(|a| !a.is_empty())
        }) && let Some(arts) = latest_with_arts.get("artifacts").and_then(Value::as_array)
        {
            let latest_nvr = latest_with_arts
                .get("nvr")
                .and_then(Value::as_str)
                .unwrap_or(name);
            let build_id = latest_with_arts.get("id").and_then(Value::as_str);
            let mut art_table =
                Table::new(&["FILENAME", "KIND", "ARCH", "SIZE", "SIGNED", "URL"])
                    .indent(2)
                    .right_align(&[3]);
            for art in arts {
                let Some(a) = art.as_object() else {
                    continue;
                };
                let filename = get_str(a, "filename").unwrap_or("-");
                let signed = if get_bool(a, "signed") { "yes" } else { "no" };
                let url = artifact_download_url(a, build_id, filename, hub_base);
                art_table.add_row(vec![
                    Cell::plain(filename),
                    Cell::plain(get_str(a, "kind").unwrap_or("-")),
                    Cell::plain(get_str(a, "arch").unwrap_or("-")),
                    Cell::plain(format_bytes(get_u64(a, "size_bytes"))),
                    Cell::colored(signed, state_color(signed)),
                    Cell::plain(url),
                ]);
            }
            sections.push(format!(
                "{}\n{}",
                style.bold(&format!("Latest Artifacts ({latest_nvr})")),
                art_table.render(style)
            ));
        }

        let mut btable = Table::new(&["ID", "NVR", "DISTRO", "STATE", "TAGS", "CREATED"]).indent(2);
        for item in builds {
            let Some(b) = item.as_object() else {
                continue;
            };
            btable.add_row(vec![
                Cell::plain(get_str(b, "id").unwrap_or("-")),
                Cell::plain(get_str(b, "nvr").unwrap_or("-")),
                Cell::plain(get_str(b, "distro_profile_id").unwrap_or("-")),
                Cell::state(get_str(b, "state").unwrap_or("-")),
                Cell::plain(join_str_array(b.get("tags"))),
                Cell::plain(format_timestamp(get_str(b, "created_at"))),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Builds ({})", builds.len())),
            btable.render(style)
        ));
    }

    Some(sections.join("\n\n"))
}

fn artifact_download_url(
    art: &serde_json::Map<String, Value>,
    build_id: Option<&str>,
    filename: &str,
    hub_base: Option<&str>,
) -> String {
    if let Some(dl) = get_str(art, "download_url").filter(|s| !s.trim().is_empty()) {
        resolve_url(hub_base, dl)
    } else if let Some(bid) = build_id.filter(|s| !s.trim().is_empty())
        && filename != "-"
    {
        resolve_url(
            hub_base,
            &format!("/artifacts/{}/{}", encode_url_segment(bid), encode_url_segment(filename)),
        )
    } else {
        "-".to_string()
    }
}

fn format_tags(val: &Value, hub_base: Option<&str>, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No tags configured.".to_string());
    }
    let mut table = Table::new(&[
        "NAME",
        "DISTRO",
        "PARENTS",
        "FLAGS",
        "DESCRIPTION",
        "REPO URL",
    ]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let mut flags = Vec::new();
        if get_bool(obj, "is_side_tag") {
            flags.push("side-tag");
        }
        if get_bool(obj, "locked") {
            flags.push("locked");
        }
        if get_bool(obj, "archived") {
            flags.push("archived");
        }
        let flag_text = if flags.is_empty() {
            "-".to_string()
        } else {
            flags.join(",")
        };
        let flag_color = if flags.is_empty() {
            None
        } else {
            Some(Color::Cyan)
        };
        let name = get_str(obj, "name").unwrap_or("-");
        let distro = get_str(obj, "distro_profile_id").unwrap_or("-");
        let desc = truncate_str(get_str(obj, "description").unwrap_or(""), 40);
        let repo_url = if name != "-" && distro != "-" {
            format_tag_repo_url(distro, name, hub_base)
        } else {
            "-".to_string()
        };
        table.add_row(vec![
            Cell::plain(name),
            Cell::plain(distro),
            Cell::plain(join_str_array(obj.get("parent_tags"))),
            Cell::colored(flag_text, flag_color),
            Cell::plain(desc),
            Cell::plain(repo_url),
        ]);
    }
    Some(table.render(style))
}

fn format_tag_packages(val: &Value, tag: &str, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some(format!("No packages configured for tag {tag}."));
    }
    let mut table = Table::new(&["PACKAGE", "STATUS", "OWNER", "ADDED"]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let status = if get_bool(obj, "blocked") {
            "blocked"
        } else {
            "allowed"
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "package_name").unwrap_or("-")),
            Cell::colored(status, state_color(status)),
            Cell::plain(get_str(obj, "owner").unwrap_or("-")),
            Cell::plain(format_timestamp(get_str(obj, "added_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_tag_repo(
    val: &Value,
    show_metadata: bool,
    hub_base: Option<&str>,
    style: Style,
) -> Option<String> {
    let obj = val.as_object()?;
    if let Some(repos) = obj.get("repos").and_then(Value::as_array) {
        if repos.is_empty() {
            return Some("No tag repositories found.".to_string());
        }
        let mut rendered = Vec::with_capacity(repos.len());
        for repo in repos {
            if let Some(r_obj) = repo.as_object()
                && let Some(block) = format_single_tag_repo(r_obj, show_metadata, hub_base, style)
            {
                rendered.push(block);
            }
        }
        return Some(rendered.join("\n\n"));
    }
    format_single_tag_repo(obj, show_metadata, hub_base, style)
}

fn format_single_tag_repo(
    obj: &serde_json::Map<String, Value>,
    show_metadata: bool,
    hub_base: Option<&str>,
    style: Style,
) -> Option<String> {
    let tag = get_str(obj, "tag")?;
    let distro = get_str(obj, "distro_profile_id").unwrap_or("-");
    let family = get_str(obj, "family");
    let effective_base = hub_base.or_else(|| get_str(obj, "public_base_url"));

    let header = match family {
        Some(fam) => format!(
            "{} {} ({distro}, {fam})",
            style.bold("Tag Repo"),
            style.bold(tag)
        ),
        None => format!("{} {} ({distro})", style.bold("Tag Repo"), style.bold(tag)),
    };

    let mut kv = KeyValues::new(2);
    if let Some(repo_url) = get_str(obj, "repo_url") {
        kv.push("Repo URL", resolve_url(effective_base, repo_url));
    }
    if let Some(mirrorlist_url) = get_str(obj, "mirrorlist_url") {
        kv.push("Mirrorlist", resolve_url(effective_base, mirrorlist_url));
    }
    let pkg_count = get_u64(obj, "package_count");
    let total_size = get_u64(obj, "total_size_bytes");
    let pkg_summary = if pkg_count > 0 && total_size > 0 {
        format!("{pkg_count} ({})", format_bytes(total_size))
    } else {
        pkg_count.to_string()
    };
    kv.push("Packages", pkg_summary);
    let meta_count = get_u64(obj, "metadata_count");
    if meta_count > 0 {
        kv.push("Metadata", format!("{meta_count} files"));
    }

    let mut sections = vec![format!("{header}\n{}", kv.render(style))];

    let pkgs = obj
        .get("packages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if pkgs.is_empty() {
        sections.push(format!(
            "  {}",
            style.dim("No published packages in this tag repository.")
        ));
    } else {
        let mut table = Table::new(&["FILENAME", "ARCH", "KIND", "SIZE", "SIGNED", "NVR", "URL"])
            .indent(2)
            .right_align(&[3]);
        for item in pkgs {
            let Some(p) = item.as_object() else {
                continue;
            };
            let size = p
                .get("size_bytes")
                .and_then(Value::as_u64)
                .map(format_bytes)
                .unwrap_or_else(|| "-".to_string());
            let (signed_text, signed_color) = match p.get("signed").and_then(Value::as_bool) {
                Some(true) => ("yes", state_color("yes")),
                Some(false) => ("no", state_color("no")),
                None => ("-", None),
            };
            let url = get_str(p, "download_url")
                .map(|u| resolve_url(effective_base, u))
                .unwrap_or_else(|| "-".to_string());
            table.add_row(vec![
                Cell::plain(get_str(p, "filename").unwrap_or("-")),
                Cell::plain(get_str(p, "arch").unwrap_or("-")),
                Cell::plain(get_str(p, "kind").unwrap_or("-")),
                Cell::plain(size),
                Cell::colored(signed_text, signed_color),
                Cell::plain(get_str(p, "nvr").unwrap_or("-")),
                Cell::plain(url),
            ]);
        }
        sections.push(table.render(style));
    }

    if show_metadata
        && let Some(meta) = obj.get("metadata_files").and_then(Value::as_array)
        && !meta.is_empty()
    {
        let mut mtable = Table::new(&["PATH", "SIZE", "URL"])
            .indent(2)
            .right_align(&[1]);
        for item in meta {
            let Some(m) = item.as_object() else {
                continue;
            };
            let size = m
                .get("size_bytes")
                .and_then(Value::as_u64)
                .map(format_bytes)
                .unwrap_or_else(|| "-".to_string());
            let url = get_str(m, "download_url")
                .map(|u| resolve_url(effective_base, u))
                .unwrap_or_else(|| "-".to_string());
            mtable.add_row(vec![
                Cell::plain(get_str(m, "path").unwrap_or("-")),
                Cell::plain(size),
                Cell::plain(url),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Metadata Files ({})", meta.len())),
            mtable.render(style)
        ));
    }

    Some(sections.join("\n"))
}

fn format_create_tag(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let name = get_str(obj, "name")?;
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Distro", get_str(obj, "distro_profile_id"));
    let parents = join_str_array(obj.get("parent_tags"));
    if parents != "-" {
        kv.push("Parents", parents);
    }
    kv.push("Locked", if get_bool(obj, "locked") { "yes" } else { "no" });
    kv.push_if_non_empty("Description", get_str(obj, "description"));
    Some(format!(
        "{} {name}\n{}",
        style.paint("Tag saved:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_targets(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No targets configured.".to_string());
    }
    let mut table = Table::new(&["NAME", "DISTRO", "BUILD TAG", "DEST TAG", "ARCHES"]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(get_str(obj, "build_tag").unwrap_or("-")),
            Cell::plain(get_str(obj, "dest_tag").unwrap_or("-")),
            Cell::plain(join_str_array(obj.get("enabled_arches"))),
        ]);
    }
    Some(table.render(style))
}

fn format_create_target(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let name = get_str(obj, "name")?;
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Distro", get_str(obj, "distro_profile_id"));
    kv.push_if_non_empty("Build Tag", get_str(obj, "build_tag"));
    kv.push_if_non_empty("Dest Tag", get_str(obj, "dest_tag"));
    kv.push("Arches", join_str_array(obj.get("enabled_arches")));
    Some(format!(
        "{} {name}\n{}",
        style.paint("Target saved:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_add_pkg(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let tag = get_str(obj, "tag_name")?;
    let pkg = get_str(obj, "package_name")?;
    let owner = get_str(obj, "owner").unwrap_or("-");
    let blocked = get_bool(obj, "blocked");
    let status = if blocked { "blocked" } else { "allowed" };
    Some(format!(
        "{} {pkg} in {tag} ({}, owner: {owner})",
        style.paint("Tag package updated:", Some(Color::BoldGreen)),
        style.paint(status, state_color(status))
    ))
}

fn format_builds(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No builds found.".to_string());
    }
    let mut table = Table::new(&[
        "ID", "NVR", "DISTRO", "ARCH", "STATE", "TYPE", "CACHE", "CREATED",
    ]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let state = get_str(obj, "state").unwrap_or("-");
        let kind = if get_bool(obj, "is_scratch") {
            "scratch"
        } else {
            "formal"
        };
        let cache = format_cache_summary(
            obj.get("base_cache_hit").and_then(Value::as_bool),
            obj.get("env_cache_hit").and_then(Value::as_bool),
        );
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "nvr").unwrap_or("-")),
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(join_str_array(obj.get("arches"))),
            Cell::state(state),
            Cell::colored(kind, state_color(kind)),
            Cell::colored(&cache, state_color(&cache)),
            Cell::plain(format_timestamp(get_str(obj, "created_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_build_detail(val: &Value, hub_base: Option<&str>, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let nvr = get_str(obj, "nvr")?;
    let state = get_str(obj, "state").unwrap_or("unknown");

    let mut sections = Vec::new();
    let header = format!(
        "{} {}  [{}]",
        style.bold("Build"),
        style.bold(nvr),
        style.paint(state, bold_state_color(state))
    );

    let mut kv = KeyValues::new(2);
    let build_id = get_str(obj, "id");
    kv.push_if_non_empty("ID", build_id);
    kv.push_if_non_empty("Package", get_str(obj, "package_name"));
    let target = get_str(obj, "target_name").unwrap_or("-");
    let distro = get_str(obj, "distro_profile_id").unwrap_or("-");
    kv.push("Target", format!("{target} ({distro})"));
    let build_type = if get_bool(obj, "is_scratch") {
        "scratch"
    } else {
        "formal"
    };
    let cc_mode = get_str(obj, "compile_cache_mode").unwrap_or("strict");
    kv.push("Type", format!("{build_type} (compile-cache: {cc_mode})"));
    kv.push("Arches", join_str_array(obj.get("arches")));
    let tags = join_str_array(obj.get("tags"));
    if tags != "-" {
        kv.push("Tags", tags);
        if distro != "-"
            && let Some(tag_arr) = obj.get("tags").and_then(Value::as_array)
        {
            let repo_urls: Vec<String> = tag_arr
                .iter()
                .filter_map(Value::as_str)
                .filter(|t| !t.trim().is_empty())
                .map(|t| format_tag_repo_url(distro, t, hub_base))
                .collect();
            if !repo_urls.is_empty() {
                kv.push("Repo URL", repo_urls.join(", "));
            }
        }
    }
    let src_type = get_str(obj, "source_type").unwrap_or("git");
    let src_uri = get_str(obj, "source_uri").unwrap_or("-");
    let src_ref = get_str(obj, "source_ref").unwrap_or("");
    let mut source_line = if src_ref.is_empty() {
        format!("{src_type} {src_uri}")
    } else {
        format!("{src_type} {src_uri} @ {src_ref}")
    };
    if let Some(commit) = get_str(obj, "source_commit").filter(|s| !s.is_empty()) {
        source_line.push_str(&format!(" ({})", short_hash(commit, 12)));
    }
    kv.push("Source", source_line);
    kv.push_if_non_empty("Created By", get_str(obj, "created_by"));
    let created_raw = get_str(obj, "created_at");
    let finished_raw = get_str(obj, "finished_at");
    kv.push("Created At", format_timestamp(created_raw));
    if let Some(fin) = finished_raw {
        let dur = format_duration_between(created_raw, Some(fin));
        let fin_fmt = format_timestamp(Some(fin));
        if let Some(d) = dur {
            kv.push("Finished At", format!("{fin_fmt} ({d})"));
        } else {
            kv.push("Finished At", fin_fmt);
        }
    }
    let base_hit = obj.get("base_cache_hit").and_then(Value::as_bool);
    let env_hit = obj.get("env_cache_hit").and_then(Value::as_bool);
    if base_hit.is_some() || env_hit.is_some() {
        let mut parts = Vec::new();
        if let Some(b) = base_hit {
            parts.push(format!("base={}", if b { "hit" } else { "miss" }));
        }
        if let Some(e) = env_hit {
            parts.push(format!("env={}", if e { "hit" } else { "miss" }));
        }
        kv.push("Cache", parts.join(", "));
    }
    kv.push_if_non_empty("Env Key", get_str(obj, "env_key"));
    kv.push_if_non_empty("Repo Index", get_str(obj, "repo_index_sha256"));
    if let Some(err) = get_str(obj, "error_summary").filter(|s| !s.trim().is_empty()) {
        kv.push_colored("Error", err.trim(), Some(Color::Red));
    }
    sections.push(format!("{header}\n{}", kv.render(style)));

    if let Some(manifest) = obj.get("manifest").and_then(Value::as_object) {
        let mut mkv = KeyValues::new(2);
        let mode = get_str(manifest, "buildroot_mode").unwrap_or("-");
        let isolated = if get_bool(manifest, "network_isolated") {
            "yes"
        } else {
            "no"
        };
        mkv.push("Mode", format!("{mode} (network-isolated: {isolated})"));
        if let Some(base_key) = get_str(manifest, "base_env_key") {
            let size = manifest
                .get("base_image_size_bytes")
                .and_then(Value::as_u64)
                .map(|b| format!(" ({})", format_bytes(b)))
                .unwrap_or_default();
            mkv.push("Base Env Key", format!("{base_key}{size}"));
        }
        if let Some(env_key) = get_str(manifest, "env_key") {
            let size = manifest
                .get("env_image_size_bytes")
                .and_then(Value::as_u64)
                .map(|b| format!(" ({})", format_bytes(b)))
                .unwrap_or_default();
            mkv.push("Buildroot Key", format!("{env_key}{size}"));
        }
        mkv.push_if_non_empty("Env Image", get_str(manifest, "env_image_ref"));
        mkv.push_if_non_empty("Env Digest", get_str(manifest, "env_image_digest"));
        mkv.push_if_non_empty("Base Snapshot", get_str(manifest, "base_repo_snapshot_id"));
        mkv.push_if_non_empty("Full Snapshot", get_str(manifest, "repo_snapshot_id"));
        if let Some(epoch) = manifest.get("source_date_epoch").and_then(Value::as_i64) {
            mkv.push("Source Epoch", epoch.to_string());
        }
        if let Some(deps) = manifest.get("resolved_build_deps").and_then(Value::as_array) {
            let dep_names: Vec<&str> = deps.iter().filter_map(Value::as_str).collect();
            if dep_names.is_empty() {
                mkv.push("Build Deps", "none");
            } else if dep_names.len() <= 10 {
                mkv.push(
                    "Build Deps",
                    format!("{} ({})", dep_names.len(), dep_names.join(", ")),
                );
            } else {
                mkv.push(
                    "Build Deps",
                    format!(
                        "{} ({}, +{} more)",
                        dep_names.len(),
                        dep_names[..10].join(", "),
                        dep_names.len() - 10
                    ),
                );
            }
        }
        let br_pkgs = manifest
            .get("installed_packages")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let base_pkgs = manifest
            .get("base_installed_packages")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        if br_pkgs > 0 || base_pkgs > 0 {
            mkv.push(
                "Installed Pkgs",
                format!("{br_pkgs} buildroot, {base_pkgs} base"),
            );
        }
        if let Some(int_repos) = manifest.get("internal_repos").and_then(Value::as_array)
            && !int_repos.is_empty()
        {
            let formatted: Vec<String> = int_repos
                .iter()
                .filter_map(Value::as_object)
                .map(|r| {
                    let tag = get_str(r, "tag").unwrap_or("-");
                    let prio = get_u64(r, "priority");
                    let dig = short_hash(get_str(r, "index_digest").unwrap_or("-"), 12);
                    format!("{tag} (priority {prio}, {dig})")
                })
                .collect();
            mkv.push("Internal Repos", formatted.join(", "));
        }
        sections.push(format!("{}\n{}", style.bold("Environment"), mkv.render(style)));
    }

    if let Some(arts) = obj.get("artifacts").and_then(Value::as_array)
        && !arts.is_empty()
    {
        let mut table = Table::new(&["FILENAME", "KIND", "ARCH", "SIZE", "SIGNED", "SHA256", "URL"])
            .indent(2)
            .right_align(&[3]);
        for art in arts {
            let Some(a) = art.as_object() else {
                continue;
            };
            let filename = get_str(a, "filename").unwrap_or("-");
            let signed = if get_bool(a, "signed") { "yes" } else { "no" };
            let url = artifact_download_url(a, build_id, filename, hub_base);
            table.add_row(vec![
                Cell::plain(filename),
                Cell::plain(get_str(a, "kind").unwrap_or("-")),
                Cell::plain(get_str(a, "arch").unwrap_or("-")),
                Cell::plain(format_bytes(get_u64(a, "size_bytes"))),
                Cell::colored(signed, state_color(signed)),
                Cell::plain(short_hash(get_str(a, "sha256").unwrap_or("-"), 16)),
                Cell::plain(url),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Artifacts ({})", arts.len())),
            table.render(style)
        ));
    }

    Some(sections.join("\n\n"))
}

fn format_logs(val: &Value, build_id: &str, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some(format!("No logs recorded for build {build_id}."));
    }
    let mut lines = Vec::with_capacity(arr.len());
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let ts = format_timestamp(get_str(obj, "timestamp"));
        let stage = get_str(obj, "stage").unwrap_or("log");
        let stream = get_str(obj, "stream").unwrap_or("stdout");
        let raw_line = get_str(obj, "line").unwrap_or("");
        let dup_prefix = format!("[{stage}] ");
        let body = raw_line.strip_prefix(&dup_prefix).unwrap_or(raw_line);
        let is_err = stream == "stderr" || stage == "error";
        let tag = if stream == "stderr" {
            format!("[{stage}:stderr]")
        } else {
            format!("[{stage}]")
        };
        let tag_color = if is_err {
            Some(Color::Red)
        } else {
            Some(Color::Cyan)
        };
        lines.push(format!(
            "{} {} {}",
            style.dim(&ts),
            style.paint(&tag, tag_color),
            if is_err {
                style.paint(body, Some(Color::Red))
            } else {
                body.to_string()
            }
        ));
    }
    Some(lines.join("\n"))
}

fn format_submit(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let nvr = get_str(obj, "nvr")?;
    let state = get_str(obj, "state").unwrap_or("queued");
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("ID", get_str(obj, "id"));
    kv.push_colored("State", state, state_color(state));
    let target = get_str(obj, "target_name").unwrap_or("-");
    let distro = get_str(obj, "distro_profile_id").unwrap_or("-");
    kv.push("Target", format!("{target} ({distro})"));
    let kind = if get_bool(obj, "is_scratch") {
        "scratch"
    } else {
        "formal"
    };
    let cc = get_str(obj, "compile_cache_mode").unwrap_or("strict");
    kv.push("Type", format!("{kind} (compile-cache: {cc})"));
    kv.push("Arches", join_str_array(obj.get("arches")));
    let src_uri = get_str(obj, "source_uri").unwrap_or("-");
    let src_ref = get_str(obj, "source_ref").unwrap_or("");
    if src_ref.is_empty() {
        kv.push("Source", src_uri);
    } else {
        kv.push("Source", format!("{src_uri} @ {src_ref}"));
    }
    Some(format!(
        "{} {nvr}\n{}",
        style.paint("Build submitted:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_promote(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let nvr = get_str(obj, "nvr")?;
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("ID", get_str(obj, "id"));
    kv.push("Tags", join_str_array(obj.get("tags")));
    kv.push_if_non_empty("Repo Index", get_str(obj, "repo_index_sha256"));
    Some(format!(
        "{} {nvr}\n{}",
        style.paint("Build promoted:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_sbom(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    if get_str(obj, "bomFormat") == Some("CycloneDX") {
        return format_cyclonedx_sbom(obj, style);
    }
    if obj.contains_key("spdxVersion") {
        return format_spdx_sbom(obj, style);
    }
    None
}

fn format_spdx_sbom(
    obj: &serde_json::Map<String, Value>,
    style: Style,
) -> Option<String> {
    let ver = get_str(obj, "spdxVersion").unwrap_or("SPDX");
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Document", get_str(obj, "name"));
    kv.push_if_non_empty("Namespace", get_str(obj, "documentNamespace"));
    if let Some(info) = obj.get("creationInfo").and_then(Value::as_object) {
        if let Some(created) = get_str(info, "created") {
            kv.push("Created", format_timestamp(Some(created)));
        }
        let creators = join_str_array(info.get("creators"));
        if creators != "-" {
            kv.push("Creators", creators);
        }
    }

    let pkgs = obj
        .get("packages")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut primary = 0usize;
    let mut artifacts = Vec::new();
    let mut deps = 0usize;
    let mut internal_deps = 0usize;
    for p in pkgs {
        let Some(po) = p.as_object() else {
            continue;
        };
        let spdx_id = get_str(po, "SPDXID").unwrap_or("");
        if spdx_id.starts_with("SPDXRef-Package-") {
            primary += 1;
        } else if spdx_id.starts_with("SPDXRef-Artifact-") {
            artifacts.push(po);
        } else {
            deps += 1;
            if get_str(po, "comment").is_some_and(|c| c.contains("source=internal")) {
                internal_deps += 1;
            }
        }
    }
    let dep_detail = if internal_deps > 0 {
        format!("{deps} build deps ({internal_deps} internal)")
    } else {
        format!("{deps} build deps")
    };
    kv.push(
        "Packages",
        format!(
            "{} total ({primary} primary, {} artifacts, {dep_detail})",
            pkgs.len(),
            artifacts.len()
        ),
    );
    let rels = obj
        .get("relationships")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    kv.push("Relationships", rels.to_string());

    let mut sections = vec![format!(
        "{}\n{}",
        style.bold(&format!("SPDX SBOM ({ver})")),
        kv.render(style)
    )];

    if !artifacts.is_empty() {
        let mut table = Table::new(&["ARTIFACT", "VERSION", "SHA256", "DETAILS"]).indent(2);
        for art in &artifacts {
            let sha = art
                .get("checksums")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|c| c.get("checksumValue"))
                .and_then(Value::as_str)
                .unwrap_or("-");
            table.add_row(vec![
                Cell::plain(get_str(art, "name").unwrap_or("-")),
                Cell::plain(get_str(art, "versionInfo").unwrap_or("-")),
                Cell::plain(short_hash(sha, 16)),
                Cell::plain(get_str(art, "comment").unwrap_or("-")),
            ]);
        }
        sections.push(format!("{}\n{}", style.bold("Artifacts"), table.render(style)));
    }

    sections.push(style.dim("Tip: pass -j/--json for the full SPDX JSON document."));
    Some(sections.join("\n\n"))
}

fn format_cyclonedx_sbom(
    obj: &serde_json::Map<String, Value>,
    style: Style,
) -> Option<String> {
    let ver = get_str(obj, "specVersion").unwrap_or("1.5");
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Serial", get_str(obj, "serialNumber"));
    if let Some(meta) = obj.get("metadata").and_then(Value::as_object) {
        if let Some(ts) = get_str(meta, "timestamp") {
            kv.push("Timestamp", format_timestamp(Some(ts)));
        }
        if let Some(comp) = meta.get("component").and_then(Value::as_object) {
            let cname = get_str(comp, "name").unwrap_or("-");
            let cver = get_str(comp, "version").unwrap_or("-");
            kv.push("Component", format!("{cname} @ {cver}"));
            kv.push_if_non_empty("PURL", get_str(comp, "purl"));
        }
    }

    let comps = obj
        .get("components")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut artifacts = Vec::new();
    let mut libs = 0usize;
    for c in comps {
        let Some(co) = c.as_object() else {
            continue;
        };
        if get_str(co, "type") == Some("application") {
            artifacts.push(co);
        } else {
            libs += 1;
        }
    }
    kv.push(
        "Components",
        format!(
            "{} total ({} artifacts, {libs} libraries)",
            comps.len(),
            artifacts.len()
        ),
    );

    let mut sections = vec![format!(
        "{}\n{}",
        style.bold(&format!("CycloneDX SBOM ({ver})")),
        kv.render(style)
    )];

    if !artifacts.is_empty() {
        let mut table = Table::new(&["ARTIFACT", "VERSION", "KIND", "ARCH", "SIGNED", "SHA256"])
            .indent(2);
        for art in &artifacts {
            let sha = art
                .get("hashes")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|h| h.get("content"))
                .and_then(Value::as_str)
                .unwrap_or("-");
            let kind = cdx_prop(art, "buildit:kind").unwrap_or("-");
            let arch = cdx_prop(art, "buildit:arch").unwrap_or("-");
            let signed = match cdx_prop(art, "buildit:signed") {
                Some("true") => "yes",
                Some("false") => "no",
                Some(other) => other,
                None => "-",
            };
            table.add_row(vec![
                Cell::plain(get_str(art, "name").unwrap_or("-")),
                Cell::plain(get_str(art, "version").unwrap_or("-")),
                Cell::plain(kind),
                Cell::plain(arch),
                Cell::colored(signed, state_color(signed)),
                Cell::plain(short_hash(sha, 16)),
            ]);
        }
        sections.push(format!("{}\n{}", style.bold("Artifacts"), table.render(style)));
    }

    sections.push(style.dim("Tip: pass -j/--json for the full CycloneDX JSON document."));
    Some(sections.join("\n\n"))
}

fn cdx_prop<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get("properties")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|p| {
            let po = p.as_object()?;
            if get_str(po, "name") == Some(key) {
                get_str(po, "value")
            } else {
                None
            }
        })
}

fn format_provenance(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let pred = obj.get("predicate").and_then(Value::as_object)?;
    let def = pred.get("buildDefinition").and_then(Value::as_object);
    let run = pred.get("runDetails").and_then(Value::as_object);

    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Statement", get_str(obj, "_type"));
    kv.push_if_non_empty("Predicate", get_str(obj, "predicateType"));
    if let Some(d) = def {
        kv.push_if_non_empty("Build Type", get_str(d, "buildType"));
    }
    if let Some(r) = run {
        if let Some(builder) = r.get("builder").and_then(Value::as_object) {
            kv.push_if_non_empty("Builder", get_str(builder, "id"));
        }
        if let Some(meta) = r.get("metadata").and_then(Value::as_object) {
            kv.push_if_non_empty("Invocation", get_str(meta, "invocationId"));
            if let Some(s) = get_str(meta, "startedOn") {
                kv.push("Started", format_timestamp(Some(s)));
            }
            if let Some(f) = get_str(meta, "finishedOn") {
                kv.push("Finished", format_timestamp(Some(f)));
            }
        }
    }
    if let Some(ext) = def
        .and_then(|d| d.get("externalParameters"))
        .and_then(Value::as_object)
    {
        if let (Some(pkg), Some(nvr)) = (get_str(ext, "packageName"), get_str(ext, "nvr")) {
            kv.push("Package", format!("{pkg} ({nvr})"));
        }
        if let (Some(target), Some(distro)) = (get_str(ext, "target"), get_str(ext, "distroProfile"))
        {
            kv.push("Target", format!("{target} ({distro})"));
        }
        let arches = join_str_array(ext.get("arches"));
        if arches != "-" {
            kv.push("Arches", arches);
        }
        kv.push(
            "Scratch",
            if get_bool(ext, "isScratch") {
                "yes"
            } else {
                "no"
            },
        );
    }
    if let Some(intp) = def
        .and_then(|d| d.get("internalParameters"))
        .and_then(Value::as_object)
    {
        kv.push(
            "Isolated",
            if get_bool(intp, "networkIsolated") {
                "yes"
            } else {
                "no"
            },
        );
        kv.push_if_non_empty("Env Key", get_str(intp, "envKey"));
        kv.push_if_non_empty("Repo Index", get_str(intp, "repoIndexSha256"));
    }

    let mut sections = vec![format!("{}\n{}", style.bold("SLSA Provenance"), kv.render(style))];

    if let Some(subjects) = obj.get("subject").and_then(Value::as_array)
        && !subjects.is_empty()
    {
        let mut table = Table::new(&["SUBJECT", "SHA256"]).indent(2);
        for s in subjects {
            let Some(so) = s.as_object() else {
                continue;
            };
            let sha = so
                .get("digest")
                .and_then(|d| d.get("sha256"))
                .and_then(Value::as_str)
                .unwrap_or("-");
            table.add_row(vec![
                Cell::plain(get_str(so, "name").unwrap_or("-")),
                Cell::plain(short_hash(sha, 16)),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Subjects ({})", subjects.len())),
            table.render(style)
        ));
    }

    if let Some(deps) = def
        .and_then(|d| d.get("resolvedDependencies"))
        .and_then(Value::as_array)
        && !deps.is_empty()
    {
        let mut table = Table::new(&["NAME", "URI", "DIGEST"]).indent(2);
        for dep in deps {
            let Some(do_) = dep.as_object() else {
                continue;
            };
            let digest = do_
                .get("digest")
                .and_then(Value::as_object)
                .map(|m| {
                    m.iter()
                        .filter_map(|(k, v)| {
                            let s = v.as_str().filter(|s| !s.is_empty())?;
                            Some(format!("{k}:{}", short_hash(s, 12)))
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "-".to_string());
            table.add_row(vec![
                Cell::plain(get_str(do_, "name").unwrap_or("-")),
                Cell::plain(get_str(do_, "uri").unwrap_or("-")),
                Cell::plain(digest),
            ]);
        }
        sections.push(format!(
            "{}\n{}",
            style.bold(&format!("Resolved Dependencies ({})", deps.len())),
            table.render(style)
        ));
    }

    sections.push(style.dim("Tip: pass -j/--json for the full SLSA provenance JSON document."));
    Some(sections.join("\n\n"))
}

fn format_diagnostics(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let build_id = get_str(obj, "build_id")?;
    let state = get_str(obj, "state").unwrap_or("unknown");

    let mut sections = Vec::new();
    let header = format!(
        "{} {build_id}  [{}]",
        style.bold("Diagnostics for build"),
        style.paint(state, bold_state_color(state))
    );
    let mut kv = KeyValues::new(2);
    if let Some(err) = get_str(obj, "error_summary").filter(|s| !s.trim().is_empty()) {
        kv.push_colored("Error", err.trim(), Some(Color::Red));
    }
    match (get_str(obj, "last_good_nvr"), get_str(obj, "last_good_build_id")) {
        (Some(nvr), Some(id)) => kv.push("Last Good", format!("{nvr} ({id})")),
        (Some(nvr), None) => kv.push("Last Good", nvr),
        _ => kv.push("Last Good", "none"),
    }
    sections.push(format!("{header}\n{}", kv.render(style)));

    if let Some(issues) = obj.get("detected_issues").and_then(Value::as_array)
        && !issues.is_empty()
    {
        let mut lines = vec![style.bold("Detected Issues")];
        for issue in issues.iter().filter_map(Value::as_str) {
            lines.push(format!("  {} {issue}", style.paint("-", Some(Color::Yellow))));
        }
        sections.push(lines.join("\n"));
    }

    let added: Vec<&str> = obj
        .get("deps_added")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let removed: Vec<&str> = obj
        .get("deps_removed")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !added.is_empty() || !removed.is_empty() {
        let mut lines = vec![style.bold("Dependency Diff vs Last Good")];
        for d in added {
            lines.push(format!("  {}", style.paint(&format!("+ {d}"), Some(Color::Green))));
        }
        for d in removed {
            lines.push(format!("  {}", style.paint(&format!("- {d}"), Some(Color::Red))));
        }
        sections.push(lines.join("\n"));
    }

    if let Some(tail) = obj.get("failure_log_tail").and_then(Value::as_array)
        && !tail.is_empty()
    {
        let mut lines = vec![style.bold(&format!("Failure Log Tail ({} lines)", tail.len()))];
        for line in tail.iter().filter_map(Value::as_str) {
            lines.push(format!("  {line}"));
        }
        sections.push(lines.join("\n"));
    }

    Some(sections.join("\n\n"))
}

fn format_verify_repro(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    if let Some(report) = obj.get("report").and_then(Value::as_object) {
        let repro = get_bool(report, "reproducible");
        let badge = if repro {
            "REPRODUCIBLE"
        } else {
            "NON-REPRODUCIBLE"
        };
        let mut kv = KeyValues::new(2);
        kv.push_if_non_empty("Summary", get_str(report, "summary"));
        kv.push_if_non_empty("Build ID", get_str(report, "build_id"));
        kv.push_if_non_empty("Rebuild ID", get_str(report, "rebuild_id"));
        if let Some(ts) = get_str(report, "created_at") {
            kv.push("Checked At", format_timestamp(Some(ts)));
        }
        let mut sections = vec![format!(
            "{}  [{}]\n{}",
            style.bold("Reproducibility Report"),
            style.paint(badge, bold_state_color(badge)),
            kv.render(style)
        )];

        if let Some(diffs) = report.get("artifact_diffs").and_then(Value::as_array)
            && !diffs.is_empty()
        {
            let mut table = Table::new(&["ARTIFACT", "ARCH", "RESULT", "DETAIL"]).indent(2);
            for d in diffs {
                let Some(do_) = d.as_object() else {
                    continue;
                };
                let matched = get_bool(do_, "matched");
                let res = if matched { "match" } else { "mismatch" };
                table.add_row(vec![
                    Cell::plain(get_str(do_, "filename").unwrap_or("-")),
                    Cell::plain(get_str(do_, "arch").unwrap_or("-")),
                    Cell::state(res),
                    Cell::plain(get_str(do_, "diff_summary").unwrap_or("-")),
                ]);
            }
            sections.push(format!(
                "{}\n{}",
                style.bold("Artifact Comparison"),
                table.render(style)
            ));
        }

        if let Some(diffoscope) = get_str(report, "diffoscope_output").filter(|s| !s.trim().is_empty()) {
            sections.push(format!("{}\n{}", style.bold("Diffoscope Output"), diffoscope.trim_end()));
        }

        return Some(sections.join("\n\n"));
    }

    if get_str(obj, "status") == Some("scheduled") {
        let mut kv = KeyValues::new(2);
        kv.push_if_non_empty("Build ID", get_str(obj, "build_id"));
        kv.push_if_non_empty("Rebuild ID", get_str(obj, "rebuild_id"));
        return Some(format!(
            "{}\n{}",
            style.paint("Reproducibility check scheduled", Some(Color::BoldYellow)),
            kv.render(style)
        ));
    }

    None
}

fn format_side_tags(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No side-tags found.".to_string());
    }
    let mut table = Table::new(&["NAME", "DISTRO", "BASE TAG", "STATUS", "BUILDS", "MERGED AT"])
        .right_align(&[4]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let status = if get_str(obj, "merged_at").is_some() {
            "merged"
        } else if get_bool(obj, "archived") {
            "archived"
        } else if get_bool(obj, "locked") {
            "locked"
        } else {
            "active"
        };
        let total = get_u64(obj, "build_count");
        let ok = get_u64(obj, "succeeded_count");
        let builds = if total == 0 {
            "0".to_string()
        } else {
            format!("{ok}/{total}")
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(get_str(obj, "base_tag").unwrap_or("-")),
            Cell::state(status),
            Cell::plain(builds),
            Cell::plain(format_timestamp(get_str(obj, "merged_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_create_side_tag(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let tag = obj.get("tag").and_then(Value::as_object)?;
    let name = get_str(tag, "name")?;
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("Distro", get_str(tag, "distro_profile_id"));
    kv.push_if_non_empty("Base Tag", get_str(tag, "base_tag"));
    if let Some(target) = obj.get("target").and_then(Value::as_object) {
        let tname = get_str(target, "name").unwrap_or(name);
        let arches = join_str_array(target.get("enabled_arches"));
        kv.push("Target", format!("{tname} (arches: {arches})"));
    }
    Some(format!(
        "{} {name}\n{}",
        style.paint("Side-tag created:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_merge_side_tag(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let side = get_str(obj, "side_tag")?;
    let dest = get_str(obj, "merged_into")?;
    let count = get_u64(obj, "merged_build_count");
    let mut kv = KeyValues::new(2);
    kv.push("Merged Builds", count.to_string());
    kv.push_if_non_empty("Repo Index", get_str(obj, "repo_index_sha256"));
    let ids = join_str_array(obj.get("merged_build_ids"));
    if ids != "-" {
        kv.push("Build IDs", ids);
    }
    Some(format!(
        "{} {side} -> {dest}\n{}",
        style.paint("Side-tag merged:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_chains(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No chain builds found.".to_string());
    }
    let mut table = Table::new(&[
        "ID",
        "NAME",
        "TARGET",
        "STATE",
        "NODES",
        "CREATED BY",
        "CREATED",
    ]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let nodes = obj
            .get("nodes")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let total = nodes.len();
        let ok = nodes
            .iter()
            .filter(|n| n.get("state").and_then(Value::as_str) == Some("succeeded"))
            .count();
        let failed = nodes
            .iter()
            .filter(|n| {
                matches!(
                    n.get("state").and_then(Value::as_str),
                    Some("failed" | "blocked")
                )
            })
            .count();
        let node_summary = if failed > 0 {
            format!("{ok}/{total} ok, {failed} fail")
        } else {
            format!("{ok}/{total} ok")
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "target_name").unwrap_or("-")),
            Cell::state(get_str(obj, "state").unwrap_or("-")),
            Cell::plain(node_summary),
            Cell::plain(get_str(obj, "created_by").unwrap_or("-")),
            Cell::plain(format_timestamp(get_str(obj, "created_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_mass_rebuilds(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No mass rebuilds found.".to_string());
    }
    let mut table = Table::new(&[
        "ID", "NAME", "TARGET", "SIDE TAG", "STATE", "PROGRESS", "WAVES", "CREATED",
    ])
    .right_align(&[6]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let total = get_u64(obj, "total_packages");
        let ok = get_u64(obj, "succeeded_packages");
        let failed = get_u64(obj, "failed_packages");
        let progress = if failed > 0 {
            format!("{ok}/{total} ok, {failed} fail")
        } else {
            format!("{ok}/{total} ok")
        };
        let waves = obj
            .get("waves")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "target_name").unwrap_or("-")),
            Cell::plain(get_str(obj, "side_tag").unwrap_or("-")),
            Cell::state(get_str(obj, "state").unwrap_or("-")),
            Cell::plain(progress),
            Cell::plain(waves.to_string()),
            Cell::plain(format_timestamp(get_str(obj, "created_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_mirrors(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No mirrors configured.".to_string());
    }
    let mut table = Table::new(&[
        "ID",
        "NAME",
        "REGION",
        "MODE",
        "ENABLED",
        "STATUS",
        "LAST SYNC",
        "BASE URL",
    ]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let enabled = if get_bool(obj, "enabled") {
            "yes"
        } else {
            "no"
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "region").unwrap_or("-")),
            Cell::plain(get_str(obj, "sync_mode").unwrap_or("-")),
            Cell::colored(enabled, state_color(enabled)),
            Cell::plain(get_str(obj, "last_status").unwrap_or("-")),
            Cell::plain(format_timestamp(get_str(obj, "last_synced_at"))),
            Cell::plain(get_str(obj, "base_url").unwrap_or("-")),
        ]);
    }
    Some(table.render(style))
}

fn format_sync_mirror(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let name = get_str(obj, "name")?;
    let region = get_str(obj, "region").unwrap_or("-");
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("ID", get_str(obj, "id"));
    kv.push_if_non_empty("Status", get_str(obj, "last_status"));
    if let Some(ts) = get_str(obj, "last_synced_at") {
        kv.push("Synced At", format_timestamp(Some(ts)));
    }
    kv.push_if_non_empty("Base URL", get_str(obj, "base_url"));
    Some(format!(
        "{} {name} ({region})\n{}",
        style.paint("Mirror synced:", Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn format_env_images(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No cached environment images.".to_string());
    }
    let mut table = Table::new(&[
        "ENV KEY",
        "LAYER",
        "DISTRO",
        "ARCH",
        "SIZE",
        "PKGS",
        "HITS",
        "PINNED",
        "LAST USED",
    ])
    .right_align(&[4, 5, 6]);
    let mut total_bytes = 0u64;
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let size = get_u64(obj, "size_bytes");
        total_bytes = total_bytes.saturating_add(size);
        let pkg_count = obj
            .get("installed_packages")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let pinned = if get_bool(obj, "pinned") {
            "yes"
        } else {
            "no"
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "env_key").unwrap_or("-")),
            Cell::plain(get_str(obj, "layer_kind").unwrap_or("-")),
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(get_str(obj, "arch").unwrap_or("-")),
            Cell::plain(format_bytes(size)),
            Cell::plain(pkg_count.to_string()),
            Cell::plain(get_u64(obj, "hit_count").to_string()),
            Cell::colored(pinned, if pinned == "yes" { Some(Color::Cyan) } else { None }),
            Cell::plain(format_timestamp(get_str(obj, "last_used_at"))),
        ]);
    }
    let footer = format!(
        "Total: {} {} ({})",
        arr.len(),
        plural(arr.len(), "image", "images"),
        format_bytes(total_bytes)
    );
    Some(format!("{}\n\n{}", table.render(style), style.dim(&footer)))
}

fn format_env_packages(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let env_key = get_str(obj, "env_key")?;
    let layer = get_str(obj, "layer_kind").unwrap_or("-");
    let distro = get_str(obj, "distro_profile_id").unwrap_or("-");
    let arch = get_str(obj, "arch").unwrap_or("-");
    let pkgs = obj.get("installed_packages").and_then(Value::as_array)?;
    let count = obj
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(pkgs.len() as u64);

    let mut kv = KeyValues::new(2);
    kv.push("Env Key", env_key);
    kv.push("Layer", format!("{layer} ({distro} / {arch})"));
    kv.push_if_non_empty("Snapshot", get_str(obj, "repo_snapshot_id"));
    kv.push("Packages", count.to_string());

    let header = format!("{}\n{}", style.bold("Environment Packages"), kv.render(style));
    if pkgs.is_empty() {
        return Some(format!("{header}\n\nNo matching installed packages."));
    }

    let mut table = Table::new(&["NAME", "VERSION", "ARCH", "SOURCE", "CHECKSUM"]);
    for pkg in pkgs {
        let Some(po) = pkg.as_object() else {
            continue;
        };
        let src = get_str(po, "source").unwrap_or("external");
        let checksum = get_str(po, "checksum")
            .map(|c| short_hash(c, 12))
            .unwrap_or_else(|| "-".to_string());
        table.add_row(vec![
            Cell::plain(get_str(po, "name").unwrap_or("-")),
            Cell::plain(format_pkg_version(po)),
            Cell::plain(get_str(po, "arch").unwrap_or("-")),
            Cell::colored(src, state_color(src)),
            Cell::plain(checksum),
        ]);
    }
    Some(format!("{header}\n\n{}", table.render(style)))
}

fn format_snapshot_table(snaps: &[Value], style: Style) -> String {
    let mut table = Table::new(&[
        "SNAPSHOT ID",
        "DISTRO",
        "TAG",
        "ARCH",
        "EXT REPOS",
        "INT REPOS",
        "CREATED",
    ])
    .right_align(&[4, 5]);
    for item in snaps {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let ext_count = obj
            .get("external_repos")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let int_count = obj
            .get("internal_repos")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(get_str(obj, "tag_name").unwrap_or("-")),
            Cell::plain(get_str(obj, "arch").unwrap_or("-")),
            Cell::plain(ext_count.to_string()),
            Cell::plain(int_count.to_string()),
            Cell::plain(format_timestamp(get_str(obj, "created_at"))),
        ]);
    }
    table.render(style)
}

fn format_repo_snapshots(val: &Value, style: Style) -> Option<String> {
    let snaps = val.get("snapshots").and_then(Value::as_array)?;
    if snaps.is_empty() {
        return Some("No repository snapshots recorded.".to_string());
    }
    Some(format_snapshot_table(snaps, style))
}

fn format_refresh_snapshots(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let snaps = obj.get("snapshots").and_then(Value::as_array)?;
    let count = obj
        .get("refreshed")
        .and_then(Value::as_u64)
        .unwrap_or(snaps.len() as u64) as usize;
    let lazy = get_bool(obj, "lazy_base_build");
    let headline = format!(
        "{} {count} repository {} (lazy base build: {})",
        style.paint("Refreshed", Some(Color::BoldGreen)),
        plural(count, "snapshot", "snapshots"),
        if lazy { "enabled" } else { "disabled" }
    );
    if snaps.is_empty() {
        return Some(headline);
    }
    Some(format!("{headline}\n\n{}", format_snapshot_table(snaps, style)))
}

fn format_impacted_builds(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let query = obj.get("query").and_then(Value::as_object);
    let pkg = query
        .and_then(|q| get_str(q, "package"))
        .unwrap_or("package");
    let mut filters = Vec::new();
    if let Some(q) = query {
        for key in ["version", "release", "arch", "distro"] {
            if let Some(v) = get_str(q, key) {
                filters.push(format!("{key}={v}"));
            }
        }
    }
    let filter_suffix = if filters.is_empty() {
        String::new()
    } else {
        format!(" ({})", filters.join(", "))
    };
    let rows = obj.get("impacted_builds").and_then(Value::as_array)?;
    let count = obj
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(rows.len() as u64) as usize;
    if rows.is_empty() {
        return Some(format!("No builds impacted by {pkg}{filter_suffix}."));
    }

    let header = style.bold(&format!(
        "Impacted builds for {pkg}{filter_suffix} ({count} {})",
        plural(count, "match", "matches")
    ));
    let mut table = Table::new(&[
        "BUILD ID",
        "NVR",
        "DISTRO",
        "STATE",
        "LAYERS",
        "MATCHED PACKAGES",
        "CREATED",
    ]);
    for item in rows {
        let Some(r) = item.as_object() else {
            continue;
        };
        let matched = r
            .get("matched_packages")
            .and_then(Value::as_array)
            .map(|pkgs| {
                pkgs.iter()
                    .filter_map(Value::as_object)
                    .map(format_pkg_nevra)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "-".to_string());
        table.add_row(vec![
            Cell::plain(get_str(r, "build_id").unwrap_or("-")),
            Cell::plain(get_str(r, "nvr").unwrap_or("-")),
            Cell::plain(get_str(r, "distro_profile_id").unwrap_or("-")),
            Cell::state(get_str(r, "state").unwrap_or("-")),
            Cell::plain(join_str_array(r.get("matched_layers"))),
            Cell::plain(matched),
            Cell::plain(format_timestamp(get_str(r, "created_at"))),
        ]);
    }
    Some(format!("{header}\n\n{}", table.render(style)))
}

fn format_warm_env(val: &Value, style: Style) -> Option<String> {
    let warmed = val.get("warmed").and_then(Value::as_array)?;
    if warmed.is_empty() {
        return Some("No base environment images matched.".to_string());
    }
    let header = format!(
        "{} {} base environment {}",
        style.paint("Warmed", Some(Color::BoldGreen)),
        warmed.len(),
        plural(warmed.len(), "image", "images")
    );
    let mut table = Table::new(&["DISTRO", "ARCH", "BASE ENV KEY", "OCI REF"]);
    for item in warmed {
        let Some(obj) = item.as_object() else {
            continue;
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "distro_profile_id").unwrap_or("-")),
            Cell::plain(get_str(obj, "arch").unwrap_or("-")),
            Cell::plain(get_str(obj, "base_env_key").unwrap_or("-")),
            Cell::plain(get_str(obj, "oci_ref").unwrap_or("-")),
        ]);
    }
    Some(format!("{header}\n\n{}", table.render(style)))
}

fn format_gc_env(val: &Value, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let dry_run = get_bool(obj, "dry_run");
    let count = get_u64(obj, "reclaimable_count") as usize;
    let bytes = get_u64(obj, "reclaimable_bytes");
    let retained = get_u64(obj, "retained_count") as usize;

    let title = if dry_run {
        format!(
            "{} {}",
            style.bold("Environment Cache GC"),
            style.paint("(dry-run)", Some(Color::BoldYellow))
        )
    } else {
        style.paint("Environment Cache GC complete", Some(Color::BoldGreen))
    };
    let mut kv = KeyValues::new(2);
    let action_label = if dry_run { "Reclaimable" } else { "Evicted" };
    kv.push(
        action_label,
        format!(
            "{count} {} ({})",
            plural(count, "image", "images"),
            format_bytes(bytes)
        ),
    );
    kv.push(
        "Retained",
        format!("{retained} {}", plural(retained, "image", "images")),
    );

    let mut out = format!("{title}\n{}", kv.render(style));
    if let Some(keys) = obj.get("keys").and_then(Value::as_array)
        && !keys.is_empty()
    {
        out.push_str(&format!("\n\n{}", style.bold("Keys")));
        for k in keys.iter().filter_map(Value::as_str) {
            out.push_str(&format!("\n  - {k}"));
        }
    }
    Some(out)
}

fn format_profiles(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No distribution profiles loaded.".to_string());
    }
    let mut table = Table::new(&[
        "ID",
        "DISPLAY NAME",
        "FAMILY",
        "MODE",
        "ARCHES",
        "REPOS",
        "BASE PKGS",
    ])
    .right_align(&[5, 6]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let buildroot = obj.get("buildroot").and_then(Value::as_object);
        let mode = buildroot
            .and_then(|b| get_str(b, "mode"))
            .unwrap_or("-");
        let base_pkgs = buildroot
            .and_then(|b| b.get("base_packages"))
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let repos = obj
            .get("repositories")
            .and_then(Value::as_array)
            .map(|rs| {
                let total = rs.len();
                let enabled = rs
                    .iter()
                    .filter(|r| {
                        r.get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(true)
                    })
                    .count();
                if enabled == total {
                    total.to_string()
                } else {
                    format!("{enabled}/{total}")
                }
            })
            .unwrap_or_else(|| "0".to_string());
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "display_name").unwrap_or("-")),
            Cell::plain(get_str(obj, "family").unwrap_or("-")),
            Cell::plain(mode),
            Cell::plain(join_str_array(obj.get("arches"))),
            Cell::plain(repos),
            Cell::plain(base_pkgs.to_string()),
        ]);
    }
    Some(table.render(style))
}

fn format_workers(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No workers registered.".to_string());
    }
    let mut table = Table::new(&[
        "ID",
        "NAME",
        "ARCH",
        "RUNTIME",
        "STATUS",
        "TASKS",
        "LAST HEARTBEAT",
    ])
    .right_align(&[5]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let active = get_u64(obj, "active_tasks");
        let conc = get_u64(obj, "concurrency");
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "arch").unwrap_or("-")),
            Cell::plain(get_str(obj, "runtime_kind").unwrap_or("-")),
            Cell::state(get_str(obj, "status").unwrap_or("-")),
            Cell::plain(format!("{active}/{conc}")),
            Cell::plain(format_timestamp(get_str(obj, "last_heartbeat_at"))),
        ]);
    }
    Some(table.render(style))
}

fn format_webhook_policy(obj: &serde_json::Map<String, Value>) -> String {
    let pr = if get_bool(obj, "scratch_on_pr") {
        "scratch"
    } else {
        "formal"
    };
    let push = if get_bool(obj, "scratch_on_push") {
        "scratch"
    } else {
        "formal"
    };
    format!("pr={pr}, push={push}")
}

fn format_webhooks(val: &Value, style: Style) -> Option<String> {
    let arr = val.as_array()?;
    if arr.is_empty() {
        return Some("No webhooks configured.".to_string());
    }
    let mut table = Table::new(&[
        "ID",
        "NAME",
        "PROVIDER",
        "TARGET",
        "PACKAGE",
        "BRANCHES",
        "ENABLED",
        "POLICY",
        "REPO",
    ]);
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let enabled = if get_bool(obj, "enabled") {
            "yes"
        } else {
            "no"
        };
        table.add_row(vec![
            Cell::plain(get_str(obj, "id").unwrap_or("-")),
            Cell::plain(get_str(obj, "name").unwrap_or("-")),
            Cell::plain(get_str(obj, "provider").unwrap_or("-")),
            Cell::plain(get_str(obj, "target_name").unwrap_or("-")),
            Cell::plain(get_str(obj, "package_name").unwrap_or("-")),
            Cell::plain(get_str(obj, "branch_pattern").unwrap_or("-")),
            Cell::colored(enabled, state_color(enabled)),
            Cell::plain(format_webhook_policy(obj)),
            Cell::plain(get_str(obj, "repo_url").unwrap_or("-")),
        ]);
    }
    Some(table.render(style))
}

fn format_webhook_saved(val: &Value, heading: &str, style: Style) -> Option<String> {
    let obj = val.as_object()?;
    let name = get_str(obj, "name")?;
    let enabled = if get_bool(obj, "enabled") {
        "yes"
    } else {
        "no"
    };
    let has_status_token = get_bool(obj, "has_status_token");
    let mut kv = KeyValues::new(2);
    kv.push_if_non_empty("ID", get_str(obj, "id"));
    kv.push_if_non_empty("Provider", get_str(obj, "provider"));
    kv.push_colored("Enabled", enabled, state_color(enabled));
    kv.push_if_non_empty("Repo", get_str(obj, "repo_url"));
    kv.push_if_non_empty("Package", get_str(obj, "package_name"));
    kv.push_if_non_empty("Target", get_str(obj, "target_name"));
    kv.push_if_non_empty("Branches", get_str(obj, "branch_pattern"));
    kv.push("Policy", format_webhook_policy(obj));
    kv.push_colored(
        "Status Token",
        if has_status_token {
            "configured"
        } else {
            "none"
        },
        if has_status_token {
            Some(Color::Green)
        } else {
            Some(Color::Dim)
        },
    );
    kv.push_if_non_empty("API Base URL", get_str(obj, "api_base_url"));
    kv.push_if_non_empty("Callback", get_str(obj, "callback_path"));
    if let Some(ts) = get_str(obj, "created_at") {
        kv.push("Created", format_timestamp(Some(ts)));
    }
    Some(format!(
        "{} {name}\n{}",
        style.paint(heading, Some(Color::BoldGreen)),
        kv.render(style)
    ))
}

fn get_str<'a>(obj: &'a serde_json::Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn get_u64(obj: &serde_json::Map<String, Value>, key: &str) -> u64 {
    obj.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn get_bool(obj: &serde_json::Map<String, Value>, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn join_str_array(val: Option<&Value>) -> String {
    let Some(arr) = val.and_then(Value::as_array) else {
        return "-".to_string();
    };
    let parts: Vec<&str> = arr
        .iter()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        "-".to_string()
    } else {
        parts.join(", ")
    }
}

fn format_cache_summary(base_hit: Option<bool>, env_hit: Option<bool>) -> String {
    match (base_hit, env_hit) {
        (Some(true), Some(true)) | (None, Some(true)) => "hit".to_string(),
        (Some(true), Some(false)) => "base-hit".to_string(),
        (Some(false), Some(true)) => "env-hit".to_string(),
        (Some(false), Some(false)) | (None, Some(false)) => "miss".to_string(),
        (Some(true), None) => "base-hit".to_string(),
        (Some(false), None) => "miss".to_string(),
        (None, None) => "-".to_string(),
    }
}

fn format_pkg_version(obj: &serde_json::Map<String, Value>) -> String {
    let mut out = String::new();
    if let Some(epoch) = get_str(obj, "epoch")
        && !epoch.is_empty()
        && epoch != "0"
    {
        out.push_str(epoch);
        out.push(':');
    }
    out.push_str(get_str(obj, "version").unwrap_or("-"));
    if let Some(rel) = get_str(obj, "release")
        && !rel.is_empty()
    {
        out.push('-');
        out.push_str(rel);
    }
    out
}

fn format_pkg_nevra(obj: &serde_json::Map<String, Value>) -> String {
    let name = get_str(obj, "name").unwrap_or("-");
    let ver = format_pkg_version(obj);
    match get_str(obj, "arch").filter(|a| !a.is_empty()) {
        Some(arch) => format!("{name}-{ver}.{arch}"),
        None => format!("{name}-{ver}"),
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        return format!("{kb:.1} KB");
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        return format!("{mb:.1} MB");
    }
    format!("{:.2} GB", mb / 1024.0)
}

fn format_timestamp(raw: Option<&str>) -> String {
    let Some(s) = raw.filter(|s| !s.trim().is_empty()) else {
        return "-".to_string();
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        dt.with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M:%SZ")
            .to_string()
    } else {
        s.to_string()
    }
}

fn format_duration_between(start: Option<&str>, end: Option<&str>) -> Option<String> {
    let s = DateTime::parse_from_rfc3339(start?).ok()?;
    let e = DateTime::parse_from_rfc3339(end?).ok()?;
    let ms = (e - s).num_milliseconds();
    if ms < 0 {
        return None;
    }
    if ms < 1000 {
        return Some(format!("{ms}ms"));
    }
    let total_secs = ms / 1000;
    if total_secs < 60 {
        return Some(format!("{total_secs}s"));
    }
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    if mins < 60 {
        return Some(format!("{mins}m {secs}s"));
    }
    let hours = mins / 60;
    let rem_mins = mins % 60;
    Some(format!("{hours}h {rem_mins}m"))
}

fn short_hash(hash: &str, head: usize) -> String {
    if hash.is_empty() || hash == "-" {
        return "-".to_string();
    }
    if let Some(rest) = hash.strip_prefix("sha256:") {
        if rest.chars().count() > head + 3 {
            let prefix: String = rest.chars().take(head).collect();
            return format!("sha256:{prefix}…");
        }
        return hash.to_string();
    }
    if hash.chars().count() > head + 3 {
        let prefix: String = hash.chars().take(head).collect();
        format!("{prefix}…")
    } else {
        hash.to_string()
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let cleaned = s.replace(['\r', '\n', '\t'], " ");
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return "-".to_string();
    }
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let prefix: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{prefix}…")
    }
}

fn plural<'a>(n: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if n == 1 { singular } else { plural }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn strip_ansi(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn formats_overview_and_metrics() {
        let val = json!({
            "version": "0.1.0",
            "total_builds": 12,
            "succeeded_builds": 10,
            "active_builds": 1,
            "active_tasks": 2,
            "cache_hit_rate": 75.0,
            "env_image_count": 6,
            "env_storage_bytes": 1_524_713_390u64,
            "online_workers": 2,
            "distro_count": 2,
            "package_count": 4,
        });
        let out = format_response(&Commands::Overview, Some(&val), "", Style::plain());
        assert!(out.contains("buildit hub v0.1.0"));
        assert!(out.contains("12 total (10 succeeded, 1 active)"));
        assert!(out.contains("75.0%"));
        assert!(out.contains("6 (1.42 GB)"));
        assert!(out.contains("Online Workers:"));

        let metrics = "# HELP buildit_builds_active Active\nbuildit_builds_active 1\n";
        let mout = format_response(&Commands::Metrics, None, metrics, Style::plain());
        assert_eq!(mout, "# HELP buildit_builds_active Active\nbuildit_builds_active 1");
    }

    #[test]
    fn formats_list_commands_and_empty_states() {
        assert_eq!(
            format_response(&Commands::Packages, Some(&json!([])), "[]", Style::plain()),
            "No packages registered."
        );
        assert_eq!(
            format_response(&Commands::Tags, Some(&json!([])), "[]", Style::plain()),
            "No tags configured."
        );
        assert_eq!(
            format_response(&Commands::Targets, Some(&json!([])), "[]", Style::plain()),
            "No targets configured."
        );
        let empty_builds_cmd = Commands::Builds {
            distro: None,
            target: None,
            tag: None,
            package: None,
            arch: None,
            state: None,
        };
        assert_eq!(
            format_response(&empty_builds_cmd, Some(&json!([])), "[]", Style::plain()),
            "No builds found."
        );
        assert_eq!(
            format_response(&Commands::SideTags, Some(&json!([])), "[]", Style::plain()),
            "No side-tags found."
        );
        assert_eq!(
            format_response(&Commands::Chains, Some(&json!([])), "[]", Style::plain()),
            "No chain builds found."
        );
        assert_eq!(
            format_response(&Commands::MassRebuilds, Some(&json!([])), "[]", Style::plain()),
            "No mass rebuilds found."
        );
        assert_eq!(
            format_response(&Commands::Mirrors, Some(&json!([])), "[]", Style::plain()),
            "No mirrors configured."
        );
        assert_eq!(
            format_response(&Commands::Env, Some(&json!([])), "[]", Style::plain()),
            "No cached environment images."
        );
        assert_eq!(
            format_response(&Commands::Profiles, Some(&json!([])), "[]", Style::plain()),
            "No distribution profiles loaded."
        );
        assert_eq!(
            format_response(&Commands::Workers, Some(&json!([])), "[]", Style::plain()),
            "No workers registered."
        );

        let builds = json!([
            {
                "id": "11111111-2222-3333-4444-555555555555",
                "nvr": "demo-1.0-1.fc44",
                "distro_profile_id": "fedora-44",
                "arches": ["x86_64"],
                "state": "succeeded",
                "is_scratch": false,
                "base_cache_hit": true,
                "env_cache_hit": false,
                "created_at": "2026-12-20T15:04:05.500Z"
            }
        ]);
        let plain = format_response(&empty_builds_cmd, Some(&builds), "", Style::plain());
        let colored = format_response(&empty_builds_cmd, Some(&builds), "", Style { color: true });
        assert_eq!(strip_ansi(&colored), plain);
        assert!(plain.contains("11111111-2222-3333-4444-555555555555"));
        assert!(plain.contains("base-hit"));
        assert!(plain.contains("2026-12-20 15:04:05Z"));
        for line in plain.lines() {
            assert!(!line.ends_with(' '), "unexpected trailing space in: {line:?}");
        }
    }

    #[test]
    fn formats_build_detail_logs_and_mutations() {
        let build = json!({
            "id": "11111111-2222-3333-4444-555555555555",
            "package_name": "demo",
            "target_name": "f44-release",
            "distro_profile_id": "fedora-44",
            "nvr": "demo-1.0-1.fc44",
            "is_scratch": false,
            "source_type": "git",
            "source_uri": "https://example.com/demo.git",
            "source_ref": "main",
            "source_commit": "abcdef1234567890abcdef1234567890",
            "arches": ["x86_64"],
            "tags": ["f44-candidate"],
            "state": "succeeded",
            "env_key": "envkey123",
            "base_cache_hit": true,
            "env_cache_hit": true,
            "compile_cache_mode": "strict",
            "created_by": "admin",
            "created_at": "2026-12-20T15:00:00Z",
            "finished_at": "2026-12-20T15:02:05Z",
            "repo_index_sha256": "deadbeef",
            "manifest": {
                "buildroot_mode": "repo-scratch",
                "network_isolated": true,
                "base_env_key": "basekey123",
                "env_key": "envkey123",
                "base_image_size_bytes": 104_857_600u64,
                "env_image_size_bytes": 209_715_200u64,
                "env_image_ref": "registry.local/env:envkey123",
                "base_repo_snapshot_id": "base-snap-0011223344556677",
                "repo_snapshot_id": "snap-8899aabbccddeeff",
                "resolved_build_deps": ["gcc", "make"],
                "installed_packages": [{"name": "gcc", "version": "15.0"}],
                "base_installed_packages": [{"name": "glibc", "version": "2.43"}],
                "internal_repos": [{
                    "tag": "f44-candidate",
                    "priority": 10,
                    "index_digest": "sha256:0123456789abcdef0123456789abcdef"
                }]
            },
            "artifacts": [{
                "filename": "demo-1.0-1.fc44.x86_64.rpm",
                "kind": "pkg",
                "arch": "x86_64",
                "size_bytes": 2048,
                "signed": true,
                "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef"
            }]
        });
        let detail = format_response(
            &Commands::Build {
                build_id: "11111111-2222-3333-4444-555555555555".into(),
            },
            Some(&build),
            "",
            Style::plain(),
        );
        assert!(detail.contains("Build demo-1.0-1.fc44  [succeeded]"));
        assert!(detail.contains("2m 5s"));
        assert!(detail.contains("100.0 MB"));
        assert!(detail.contains("200.0 MB"));
        assert!(detail.contains("1 buildroot, 1 base"));
        assert!(detail.contains("demo-1.0-1.fc44.x86_64.rpm"));
        assert!(detail.contains("2.0 KB"));

        let logs = json!([
            {
                "id": 1,
                "stage": "repo",
                "stream": "system",
                "line": "[repo] indexed 1 artifact(s)",
                "timestamp": "2026-12-20T15:02:00Z"
            },
            {
                "id": 2,
                "stage": "build",
                "stream": "stderr",
                "line": "warning: unused var",
                "timestamp": "2026-12-20T15:02:01Z"
            }
        ]);
        let log_out = format_response(
            &Commands::Logs {
                build_id: "11111111-2222-3333-4444-555555555555".into(),
            },
            Some(&logs),
            "",
            Style::plain(),
        );
        assert_eq!(
            log_out,
            "2026-12-20 15:02:00Z [repo] indexed 1 artifact(s)\n2026-12-20 15:02:01Z [build:stderr] warning: unused var"
        );

        let del = format_response(
            &Commands::DeleteWorker {
                worker_id: "w-123".into(),
            },
            None,
            "",
            Style::plain(),
        );
        assert_eq!(del, "Deleted worker w-123");
    }

    #[test]
    fn formats_sbom_provenance_diagnostics_and_repro() {
        let spdx = json!({
            "spdxVersion": "SPDX-2.3",
            "name": "buildit-fedora-44-demo-1.0-1.fc44",
            "documentNamespace": "https://hub.example/spdx/fedora-44/id1",
            "creationInfo": {
                "created": "2026-12-20T15:02:05Z",
                "creators": ["Tool: buildit-hub-0.1.0"]
            },
            "packages": [
                { "SPDXID": "SPDXRef-Package-demo", "name": "demo" },
                {
                    "SPDXID": "SPDXRef-Artifact-0",
                    "name": "demo.rpm",
                    "versionInfo": "demo-1.0-1.fc44",
                    "checksums": [{ "algorithm": "SHA256", "checksumValue": "0123456789abcdef0123456789abcdef" }],
                    "comment": "kind=pkg arch=x86_64 signed=true"
                },
                { "SPDXID": "SPDXRef-InstalledPkg-0", "name": "my-lib", "comment": "source=internal" }
            ],
            "relationships": [{}, {}]
        });
        let spdx_out = format_response(
            &Commands::Sbom {
                build_id: "id1".into(),
                format: "spdx".into(),
            },
            Some(&spdx),
            "",
            Style::plain(),
        );
        assert!(spdx_out.contains("SPDX SBOM (SPDX-2.3)"));
        assert!(spdx_out.contains("https://hub.example/spdx/fedora-44/id1"));
        assert!(spdx_out.contains("1 internal"));
        assert!(spdx_out.contains("demo.rpm"));

        let cdx = json!({
            "bomFormat": "CycloneDX",
            "specVersion": "1.5",
            "serialNumber": "urn:uuid:id1",
            "metadata": {
                "timestamp": "2026-12-20T15:02:05Z",
                "component": {
                    "name": "demo",
                    "version": "demo-1.0-1.fc44",
                    "purl": "pkg:rpm/demo?distro=fedora-44"
                }
            },
            "components": [
                {
                    "type": "application",
                    "name": "demo.rpm",
                    "version": "demo-1.0-1.fc44",
                    "hashes": [{ "alg": "SHA-256", "content": "aaaaaaaaaaaaaaaaaaaaaaaa" }],
                    "properties": [
                        { "name": "buildit:kind", "value": "pkg" },
                        { "name": "buildit:arch", "value": "x86_64" },
                        { "name": "buildit:signed", "value": "true" }
                    ]
                },
                { "type": "library", "name": "glibc" }
            ]
        });
        let cdx_out = format_response(
            &Commands::Sbom {
                build_id: "id1".into(),
                format: "cyclonedx".into(),
            },
            Some(&cdx),
            "",
            Style::plain(),
        );
        assert!(cdx_out.contains("CycloneDX SBOM (1.5)"));
        assert!(cdx_out.contains("1 artifacts, 1 libraries"));
        assert!(cdx_out.contains("demo.rpm"));

        let prov = json!({
            "_type": "https://in-toto.io/Statement/v1",
            "predicateType": "https://slsa.dev/provenance/v1",
            "subject": [{ "name": "demo.rpm", "digest": { "sha256": "aaaaaaaaaaaaaaaaaaaaaaaa" } }],
            "predicate": {
                "buildDefinition": {
                    "buildType": "https://hub.example/BuildrootPipeline/v1",
                    "externalParameters": {
                        "packageName": "demo",
                        "nvr": "demo-1.0-1.fc44",
                        "target": "f44-release",
                        "distroProfile": "fedora-44",
                        "arches": ["x86_64"],
                        "isScratch": false
                    },
                    "internalParameters": {
                        "networkIsolated": true,
                        "envKey": "env123"
                    },
                    "resolvedDependencies": [{
                        "name": "source-repository",
                        "uri": "https://example.com/demo.git",
                        "digest": { "gitCommit": "0123456789abcdef0123456789abcdef" }
                    }]
                },
                "runDetails": {
                    "builder": { "id": "https://hub.example/worker/v1" },
                    "metadata": {
                        "invocationId": "id1",
                        "startedOn": "2026-12-20T15:00:00Z",
                        "finishedOn": "2026-12-20T15:02:05Z"
                    }
                }
            }
        });
        let prov_out = format_response(
            &Commands::Provenance {
                build_id: "id1".into(),
            },
            Some(&prov),
            "",
            Style::plain(),
        );
        assert!(prov_out.contains("https://hub.example/worker/v1"));
        assert!(prov_out.contains("source-repository"));

        let diag = json!({
            "build_id": "id1",
            "state": "failed",
            "error_summary": "build exited 1",
            "last_good_build_id": "id0",
            "last_good_nvr": "demo-0.9-1.fc44",
            "detected_issues": ["Missing build dependency"],
            "deps_added": ["gcc-c++"],
            "deps_removed": ["clang"],
            "failure_log_tail": ["[build:stderr] error: missing header"]
        });
        let diag_out = format_response(
            &Commands::Diagnostics {
                build_id: "id1".into(),
            },
            Some(&diag),
            "",
            Style::plain(),
        );
        assert!(diag_out.contains("Missing build dependency"));
        assert!(diag_out.contains("+ gcc-c++"));
        assert!(diag_out.contains("- clang"));

        let repro_sched = json!({
            "status": "scheduled",
            "build_id": "id1",
            "rebuild_id": "id2"
        });
        let rs_out = format_response(
            &Commands::VerifyRepro {
                build_id: "id1".into(),
                compare_build_id: None,
            },
            Some(&repro_sched),
            "",
            Style::plain(),
        );
        assert!(rs_out.contains("Reproducibility check scheduled"));
        assert!(rs_out.contains("id2"));

        let repro_rep = json!({
            "report": {
                "build_id": "id1",
                "rebuild_id": "id2",
                "reproducible": true,
                "summary": "REPRODUCIBLE: 1/1 artifacts matched bit-for-bit",
                "created_at": "2026-12-20T15:10:00Z",
                "artifact_diffs": [{
                    "filename": "demo.rpm",
                    "arch": "x86_64",
                    "matched": true,
                    "diff_summary": "bit-for-bit identical (2048 bytes)"
                }]
            }
        });
        let rr_out = format_response(
            &Commands::VerifyRepro {
                build_id: "id1".into(),
                compare_build_id: Some("id2".into()),
            },
            Some(&repro_rep),
            "",
            Style::plain(),
        );
        assert!(rr_out.contains("[REPRODUCIBLE]"));
        assert!(rr_out.contains("demo.rpm"));
    }

    #[test]
    fn formats_env_inventory_snapshots_impacted_profiles_and_errors() {
        let env_pkgs = json!({
            "env_key": "abc123",
            "layer_kind": "buildroot",
            "distro_profile_id": "fedora-44",
            "arch": "x86_64",
            "repo_snapshot_id": "snap-0123456789abcdef",
            "count": 2,
            "installed_packages": [
                {
                    "name": "glibc",
                    "epoch": "0",
                    "version": "2.43",
                    "release": "1.fc44",
                    "arch": "x86_64",
                    "source": "external",
                    "checksum": "sha256:0123456789abcdef0123456789abcdef"
                },
                {
                    "name": "openssl-libs",
                    "epoch": "1",
                    "version": "3.5.0",
                    "release": "2.fc44",
                    "arch": "x86_64",
                    "source": "internal",
                    "checksum": null
                }
            ]
        });
        let ep_out = format_response(
            &Commands::EnvPackages {
                env_key: "abc123".into(),
                source: None,
                search: None,
            },
            Some(&env_pkgs),
            "",
            Style::plain(),
        );
        assert!(ep_out.contains("2.43-1.fc44"));
        assert!(ep_out.contains("1:3.5.0-2.fc44"));
        assert!(ep_out.contains("internal"));

        let impacted = json!({
            "query": { "package": "glibc", "distro": "fedora-44" },
            "count": 1,
            "impacted_builds": [{
                "build_id": "b-1",
                "nvr": "demo-1.0-1.fc44",
                "distro_profile_id": "fedora-44",
                "state": "succeeded",
                "matched_layers": ["base", "buildroot"],
                "matched_packages": [{
                    "name": "glibc",
                    "version": "2.43",
                    "release": "1.fc44",
                    "arch": "x86_64"
                }],
                "created_at": "2026-12-20T15:00:00Z"
            }]
        });
        let imp_out = format_response(
            &Commands::ImpactedBuilds {
                pkg_name: "glibc".into(),
                version: None,
                release: None,
                arch: None,
                distro: Some("fedora-44".into()),
            },
            Some(&impacted),
            "",
            Style::plain(),
        );
        assert!(imp_out.contains("Impacted builds for glibc (distro=fedora-44) (1 match)"));
        assert!(imp_out.contains("glibc-2.43-1.fc44.x86_64"));

        let profiles = json!([{
            "id": "fedora-44",
            "display_name": "Fedora 44",
            "family": "rpm",
            "arches": ["x86_64", "aarch64"],
            "buildroot": { "mode": "repo-scratch", "base_packages": ["bash", "rpm-build"] },
            "repositories": [{ "enabled": true }, { "enabled": false }],
            "raw_yaml": "HUGE_YAML_THAT_SHOULD_NOT_BE_SHOWN"
        }]);
        let prof_out = format_response(&Commands::Profiles, Some(&profiles), "", Style::plain());
        assert!(prof_out.contains("Fedora 44"));
        assert!(prof_out.contains("1/2"));
        assert!(!prof_out.contains("HUGE_YAML_THAT_SHOULD_NOT_BE_SHOWN"));

        let gc = json!({
            "dry_run": true,
            "reclaimable_count": 2,
            "reclaimable_bytes": 524_288_000u64,
            "retained_count": 3,
            "keys": ["k1", "k2"]
        });
        let gc_out = format_response(
            &Commands::GcEnv {
                dry_run: true,
                max_age_hours: None,
                max_total_bytes: None,
            },
            Some(&gc),
            "",
            Style::plain(),
        );
        assert!(gc_out.contains("(dry-run)"));
        assert!(gc_out.contains("500.0 MB"));
        assert!(gc_out.contains("- k1"));

        let err_json = format_http_error(
            reqwest::StatusCode::NOT_FOUND,
            r#"{"error":"tag 'foo' not found"}"#,
        );
        assert_eq!(err_json.to_string(), "HTTP 404 Not Found: tag 'foo' not found");

        let err_empty = format_http_error(reqwest::StatusCode::NOT_FOUND, "");
        assert_eq!(err_empty.to_string(), "request failed with HTTP 404 Not Found");
    }

    #[test]
    fn formats_remaining_subcommands_and_fallback() {
        let pkg = json!({
            "id": "p-1",
            "name": "samplepkg",
            "owner": "admin",
            "upstream_repo_url": "https://git.example.com/org/samplepkg",
            "default_ref": "main",
            "description": "demo",
            "source_prep": { "rpm": { "prep_cmd": "true" } }
        });
        let cp = format_response(
            &Commands::CreatePkg {
                name: "samplepkg".into(),
                description: String::new(),
                repo_url: String::new(),
                default_ref: "main".into(),
                owner: "admin".into(),
                source_prep_json: None,
            },
            Some(&pkg),
            "",
            Style::plain(),
        );
        assert!(cp.contains("Package saved: samplepkg"));
        assert!(cp.contains("Source Prep:"));

        let tag = json!({
            "name": "f44-build",
            "distro_profile_id": "fedora-44",
            "parent_tags": ["f44-candidate"],
            "locked": false,
            "description": "Build tag"
        });
        let ct = format_response(
            &Commands::CreateTag {
                name: "f44-build".into(),
                distro: "fedora-44".into(),
                parent_tags: vec![],
                locked: false,
                description: String::new(),
            },
            Some(&tag),
            "",
            Style::plain(),
        );
        assert!(ct.contains("Tag saved: f44-build"));
        assert!(ct.contains("f44-candidate"));

        let target = json!({
            "name": "f44-release",
            "distro_profile_id": "fedora-44",
            "build_tag": "f44-build",
            "dest_tag": "f44-candidate",
            "enabled_arches": ["x86_64", "aarch64"]
        });
        let ctg = format_response(
            &Commands::CreateTarget {
                name: "f44-release".into(),
                distro: "fedora-44".into(),
                build_tag: "f44-build".into(),
                dest_tag: "f44-candidate".into(),
                arches: vec![],
            },
            Some(&target),
            "",
            Style::plain(),
        );
        assert!(ctg.contains("Target saved: f44-release"));
        assert!(ctg.contains("x86_64, aarch64"));

        let ap = format_response(
            &Commands::AddPkg {
                tag: "f44-candidate".into(),
                package: "samplepkg".into(),
                owner: "admin".into(),
                blocked: true,
            },
            Some(&json!({
                "tag_name": "f44-candidate",
                "package_name": "samplepkg",
                "owner": "admin",
                "blocked": true
            })),
            "",
            Style::plain(),
        );
        assert_eq!(ap, "Tag package updated: samplepkg in f44-candidate (blocked, owner: admin)");

        let sub = format_response(
            &Commands::Submit {
                target: "f44-release".into(),
                package: "samplepkg".into(),
                nvr: "samplepkg-0.1.0-1.fc44".into(),
                source_uri: "https://example.com/samplepkg".into(),
                source_ref: "main".into(),
                deps: vec![],
                arch: vec![],
                scratch: true,
                compile_cache: "strict".into(),
                prep_cmd: None,
                recipe_subdir: None,
            },
            Some(&json!({
                "id": "b-1",
                "nvr": "samplepkg-0.1.0-1.fc44",
                "state": "queued",
                "target_name": "f44-release",
                "distro_profile_id": "fedora-44",
                "is_scratch": true,
                "compile_cache_mode": "strict",
                "arches": ["x86_64"],
                "source_uri": "https://example.com/samplepkg",
                "source_ref": "main"
            })),
            "",
            Style::plain(),
        );
        assert!(sub.contains("Build submitted: samplepkg-0.1.0-1.fc44"));
        assert!(sub.contains("scratch (compile-cache: strict)"));

        let prom = format_response(
            &Commands::Promote {
                build_id: "b-1".into(),
                tag: "f44-release".into(),
            },
            Some(&json!({
                "id": "b-1",
                "nvr": "samplepkg-0.1.0-1.fc44",
                "tags": ["f44-candidate", "f44-release"],
                "repo_index_sha256": "abc123"
            })),
            "",
            Style::plain(),
        );
        assert!(prom.contains("Build promoted: samplepkg-0.1.0-1.fc44"));
        assert!(prom.contains("f44-candidate, f44-release"));

        let cst = format_response(
            &Commands::CreateSideTag {
                base_tag: "f44-candidate".into(),
                name: None,
            },
            Some(&json!({
                "tag": {
                    "name": "f44-side-1",
                    "distro_profile_id": "fedora-44",
                    "base_tag": "f44-candidate"
                },
                "target": {
                    "name": "f44-side-1",
                    "enabled_arches": ["x86_64"]
                }
            })),
            "",
            Style::plain(),
        );
        assert!(cst.contains("Side-tag created: f44-side-1"));

        let mst = format_response(
            &Commands::MergeSideTag {
                name: "f44-side-1".into(),
            },
            Some(&json!({
                "side_tag": "f44-side-1",
                "merged_into": "f44-candidate",
                "merged_build_count": 2,
                "merged_build_ids": ["b-1", "b-2"],
                "repo_index_sha256": "deadbeef"
            })),
            "",
            Style::plain(),
        );
        assert!(mst.contains("Side-tag merged: f44-side-1 -> f44-candidate"));
        assert!(mst.contains("b-1, b-2"));

        let env_out = format_response(
            &Commands::Env,
            Some(&json!([{
                "env_key": "k1",
                "layer_kind": "base",
                "distro_profile_id": "fedora-44",
                "arch": "x86_64",
                "size_bytes": 1024,
                "installed_packages": [{"name": "bash"}],
                "hit_count": 3,
                "pinned": true,
                "last_used_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            Style::plain(),
        );
        assert!(env_out.contains("Total: 1 image (1.0 KB)"));

        let ref_snaps = format_response(
            &Commands::RefreshSnapshots {
                distro: None,
                tag: None,
                arch: None,
                force_pinned: false,
            },
            Some(&json!({
                "refreshed": 1,
                "lazy_base_build": true,
                "snapshots": [{
                    "id": "snap-0123456789abcdef",
                    "distro_profile_id": "fedora-44",
                    "tag_name": "f44-build",
                    "arch": "x86_64",
                    "external_repos": [{}],
                    "internal_repos": [],
                    "created_at": "2026-12-20T15:00:00Z"
                }]
            })),
            "",
            Style::plain(),
        );
        assert!(ref_snaps.contains("Refreshed 1 repository snapshot (lazy base build: enabled)"));
        assert!(ref_snaps.contains("snap-0123456789abcdef"));

        let warm = format_response(
            &Commands::WarmEnv {
                distro: None,
                arch: None,
            },
            Some(&json!({
                "warmed": [{
                    "distro_profile_id": "fedora-44",
                    "arch": "x86_64",
                    "base_env_key": "bk1",
                    "oci_ref": "reg/env:base-bk1"
                }]
            })),
            "",
            Style::plain(),
        );
        assert!(warm.contains("Warmed 1 base environment image"));

        let workers = format_response(
            &Commands::Workers,
            Some(&json!([{
                "id": "w-1",
                "name": "worker-1",
                "arch": "x86_64",
                "runtime_kind": "kubernetes",
                "status": "online",
                "active_tasks": 1,
                "concurrency": 2,
                "last_heartbeat_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            Style::plain(),
        );
        assert!(workers.contains("worker-1"));
        assert!(workers.contains("1/2"));

        let chains = format_response(
            &Commands::Chains,
            Some(&json!([{
                "id": "c-1",
                "name": "chain-1",
                "target_name": "f44-release",
                "state": "running",
                "nodes": [{"state": "succeeded"}, {"state": "failed"}],
                "created_by": "admin",
                "created_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            Style::plain(),
        );
        assert!(chains.contains("1/2 ok, 1 fail"));

        let mrs = format_response(
            &Commands::MassRebuilds,
            Some(&json!([{
                "id": "mr-1",
                "name": "mr-1",
                "target_name": "f44-release",
                "side_tag": "f44-side-1",
                "state": "running",
                "waves": [{}],
                "total_packages": 5,
                "succeeded_packages": 3,
                "failed_packages": 0,
                "created_by": "admin",
                "created_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            Style::plain(),
        );
        assert!(mrs.contains("3/5 ok"));

        let mirrors = format_response(
            &Commands::Mirrors,
            Some(&json!([{
                "id": "m-1",
                "name": "cn-east",
                "region": "cn",
                "sync_mode": "pull",
                "enabled": true,
                "last_status": "synced",
                "last_synced_at": "2026-12-20T15:00:00Z",
                "base_url": "https://mirror.example"
            }])),
            "",
            Style::plain(),
        );
        assert!(mirrors.contains("cn-east"));

        let sync = format_response(
            &Commands::SyncMirror { id: "m-1".into() },
            Some(&json!({
                "id": "m-1",
                "name": "cn-east",
                "region": "cn",
                "last_status": "synced (5 repo objects indexed)",
                "last_synced_at": "2026-12-20T15:00:00Z",
                "base_url": "https://mirror.example"
            })),
            "",
            Style::plain(),
        );
        assert!(sync.contains("Mirror synced: cn-east (cn)"));

        let hooks = format_response(
            &Commands::Webhook {
                action: WebhookAction::List,
            },
            Some(&json!([{
                "id": "wh-1",
                "name": "demo-gh",
                "provider": "github",
                "repo_url": "https://github.com/org/demo",
                "package_name": "demo",
                "branch_pattern": "main,release/*",
                "target_name": "f44-release",
                "has_status_token": true,
                "scratch_on_pr": true,
                "scratch_on_push": false,
                "enabled": true,
                "callback_path": "/api/v1/webhooks/github/wh-1",
                "created_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            Style::plain(),
        );
        assert!(hooks.contains("demo-gh"));
        assert!(hooks.contains("pr=scratch, push=formal"));

        let empty_hooks = format_response(
            &Commands::Webhook {
                action: WebhookAction::List,
            },
            Some(&json!([])),
            "",
            Style::plain(),
        );
        assert_eq!(empty_hooks, "No webhooks configured.");

        let created_hook = format_response(
            &Commands::Webhook {
                action: WebhookAction::Create {
                    name: "demo-gh".into(),
                    provider: "github".into(),
                    repo_url: "https://github.com/org/demo".into(),
                    package_name: Some("demo".into()),
                    branch_pattern: "main".into(),
                    target: "f44-release".into(),
                    secret: "s3cr3t".into(),
                    status_token: Some("tok".into()),
                    api_base_url: None,
                    formal_on_pr: false,
                    formal_on_push: true,
                },
            },
            Some(&json!({
                "id": "wh-1",
                "name": "demo-gh",
                "provider": "github",
                "repo_url": "https://github.com/org/demo",
                "package_name": "demo",
                "branch_pattern": "main",
                "target_name": "f44-release",
                "has_status_token": true,
                "scratch_on_pr": true,
                "scratch_on_push": false,
                "enabled": true,
                "callback_path": "/api/v1/webhooks/github/wh-1",
                "created_at": "2026-12-20T15:00:00Z"
            })),
            "",
            Style::plain(),
        );
        assert!(created_hook.contains("Webhook created: demo-gh"));
        assert!(created_hook.contains("Status Token:"));
        assert!(created_hook.contains("configured"));
        assert!(created_hook.contains("/api/v1/webhooks/github/wh-1"));

        let updated_hook = format_response(
            &Commands::Webhook {
                action: WebhookAction::Update {
                    id: "wh-1".into(),
                    name: None,
                    provider: None,
                    repo_url: None,
                    package_name: None,
                    branch_pattern: None,
                    target: None,
                    secret: None,
                    status_token: None,
                    clear_status_token: true,
                    api_base_url: None,
                    scratch_on_pr: None,
                    scratch_on_push: None,
                    enabled: Some(false),
                },
            },
            Some(&json!({
                "id": "wh-1",
                "name": "demo-gh",
                "provider": "github",
                "repo_url": "https://github.com/org/demo",
                "branch_pattern": "main",
                "target_name": "f44-release",
                "has_status_token": false,
                "scratch_on_pr": true,
                "scratch_on_push": false,
                "enabled": false,
                "callback_path": "/api/v1/webhooks/github/wh-1"
            })),
            "",
            Style::plain(),
        );
        assert!(updated_hook.contains("Webhook updated: demo-gh"));
        assert!(updated_hook.contains("none"));

        let deleted_hook = format_response(
            &Commands::Webhook {
                action: WebhookAction::Delete { id: "wh-1".into() },
            },
            None,
            "",
            Style::plain(),
        );
        assert_eq!(deleted_hook, "Deleted webhook wh-1");

        // Fallback to pretty JSON if response shape is unexpected.
        let unexpected = json!({ "unexpected": 1 });
        let fb = format_response(
            &Commands::Builds {
                distro: None,
                target: None,
                tag: None,
                package: None,
                arch: None,
                state: None,
            },
            Some(&unexpected),
            "",
            Style::plain(),
        );
        assert_eq!(fb, serde_json::to_string_pretty(&unexpected).unwrap());
    }

    #[test]
    fn formats_package_detail_tag_packages_tag_repo_and_full_urls() {
        let base = Some("https://buildit.example");

        // 1. Tags include REPO URL column resolved against hub base.
        let tags_out = format_response_with_base(
            &Commands::Tags,
            Some(&json!([{
                "name": "f44-candidate",
                "distro_profile_id": "fedora-44",
                "parent_tags": [],
                "locked": false,
                "description": "Candidate builds"
            }])),
            "",
            base,
            Style::plain(),
        );
        assert!(tags_out.contains("REPO URL"));
        assert!(tags_out.contains("https://buildit.example/repo/fedora-44/f44-candidate/"));

        // 2. Build detail shows full artifact URL and Repo URL.
        let build_out = format_response_with_base(
            &Commands::Build {
                build_id: "b-1".into(),
            },
            Some(&json!({
                "id": "b-1",
                "nvr": "demo-1.0-1.fc44",
                "package_name": "demo",
                "target_name": "f44-release",
                "distro_profile_id": "fedora-44",
                "state": "succeeded",
                "tags": ["f44-candidate"],
                "arches": ["x86_64"],
                "artifacts": [{
                    "filename": "demo-1.0-1.fc44.x86_64.rpm",
                    "kind": "pkg",
                    "arch": "x86_64",
                    "size_bytes": 4096,
                    "signed": true,
                    "sha256": "0123456789abcdef0123456789abcdef",
                    "download_url": "/artifacts/b-1/demo-1.0-1.fc44.x86_64.rpm"
                }]
            })),
            "",
            base,
            Style::plain(),
        );
        assert!(build_out.contains("https://buildit.example/repo/fedora-44/f44-candidate/"));
        assert!(build_out.contains("https://buildit.example/artifacts/b-1/demo-1.0-1.fc44.x86_64.rpm"));

        // 3. Package detail shows upstream repo, web URL, tag bindings, and latest artifact links.
        let pkg_out = format_response_with_base(
            &Commands::Package {
                name: "demo".into(),
            },
            Some(&json!({
                "package": {
                    "name": "demo",
                    "owner": "alice",
                    "default_ref": "main",
                    "upstream_repo_url": "https://git.example/org/demo",
                    "description": "Demo package"
                },
                "tag_bindings": [{
                    "tag_name": "f44-candidate",
                    "package_name": "demo",
                    "owner": "alice",
                    "blocked": false,
                    "added_at": "2026-12-20T15:00:00Z"
                }],
                "builds": [{
                    "id": "b-1",
                    "nvr": "demo-1.0-1.fc44",
                    "distro_profile_id": "fedora-44",
                    "state": "succeeded",
                    "tags": ["f44-candidate"],
                    "created_at": "2026-12-20T15:05:00Z",
                    "artifacts": [{
                        "filename": "demo-1.0-1.fc44.x86_64.rpm",
                        "kind": "pkg",
                        "arch": "x86_64",
                        "size_bytes": 4096,
                        "signed": true,
                        "download_url": "/artifacts/b-1/demo-1.0-1.fc44.x86_64.rpm"
                    }]
                }]
            })),
            "",
            base,
            Style::plain(),
        );
        assert!(pkg_out.contains("Package demo"));
        assert!(pkg_out.contains("https://git.example/org/demo"));
        assert!(pkg_out.contains("https://buildit.example/#/packages/demo"));
        assert!(pkg_out.contains("Latest Artifacts (demo-1.0-1.fc44)"));
        assert!(pkg_out.contains("https://buildit.example/artifacts/b-1/demo-1.0-1.fc44.x86_64.rpm"));

        // 4. Tag packages allowlist formatting.
        let tp_out = format_response_with_base(
            &Commands::TagPackages {
                tag: "f44-candidate".into(),
            },
            Some(&json!([{
                "tag_name": "f44-candidate",
                "package_name": "demo",
                "owner": "alice",
                "blocked": false,
                "added_at": "2026-12-20T15:00:00Z"
            }])),
            "",
            base,
            Style::plain(),
        );
        assert!(tp_out.contains("demo"));
        assert!(tp_out.contains("allowed"));

        // 5. Single tag-repo formatting with metadata.
        let single_repo_cmd = Commands::TagRepo {
            tag: Some("f44-candidate".into()),
            distro: None,
            arch: None,
            kind: None,
            package: None,
            search: None,
            metadata: true,
            include_archived: false,
        };
        let repo_out = format_response_with_base(
            &single_repo_cmd,
            Some(&json!({
                "tag": "f44-candidate",
                "distro_profile_id": "fedora-44",
                "family": "rpm",
                "repo_url": "/repo/fedora-44/f44-candidate/",
                "mirrorlist_url": "/repo/fedora-44/f44-candidate/mirrorlist",
                "package_count": 1,
                "metadata_count": 1,
                "total_size_bytes": 4096,
                "packages": [{
                    "filename": "demo-1.0-1.fc44.x86_64.rpm",
                    "path": "Packages/demo-1.0-1.fc44.x86_64.rpm",
                    "download_url": "/repo/fedora-44/f44-candidate/Packages/demo-1.0-1.fc44.x86_64.rpm",
                    "arch": "x86_64",
                    "kind": "pkg",
                    "size_bytes": 4096,
                    "signed": true,
                    "nvr": "demo-1.0-1.fc44"
                }],
                "metadata_files": [{
                    "filename": "repomd.xml",
                    "path": "repodata/repomd.xml",
                    "download_url": "/repo/fedora-44/f44-candidate/repodata/repomd.xml",
                    "size_bytes": 512
                }]
            })),
            "",
            base,
            Style::plain(),
        );
        assert!(repo_out.contains("Tag Repo f44-candidate (fedora-44, rpm)"));
        assert!(repo_out.contains("https://buildit.example/repo/fedora-44/f44-candidate/Packages/demo-1.0-1.fc44.x86_64.rpm"));
        assert!(repo_out.contains("Metadata Files (1)"));
        assert!(repo_out.contains("https://buildit.example/repo/fedora-44/f44-candidate/repodata/repomd.xml"));

        // 6. Multi-tag repo listing (`buildit tag-repo` with no tag arg).
        let multi_repo_cmd = Commands::TagRepo {
            tag: None,
            distro: None,
            arch: None,
            kind: None,
            package: None,
            search: None,
            metadata: false,
            include_archived: false,
        };
        let multi_out = format_response_with_base(
            &multi_repo_cmd,
            Some(&json!({
                "count": 2,
                "repos": [
                    {
                        "tag": "f44-candidate",
                        "distro_profile_id": "fedora-44",
                        "family": "rpm",
                        "repo_url": "/repo/fedora-44/f44-candidate/",
                        "mirrorlist_url": "/repo/fedora-44/f44-candidate/mirrorlist",
                        "package_count": 0,
                        "metadata_count": 0,
                        "total_size_bytes": 0,
                        "packages": [],
                        "metadata_files": []
                    },
                    {
                        "tag": "alpine-candidate",
                        "distro_profile_id": "alpine-3.24",
                        "family": "apk",
                        "repo_url": "/repo/alpine-3.24/alpine-candidate/",
                        "mirrorlist_url": "/repo/alpine-3.24/alpine-candidate/mirrorlist",
                        "package_count": 1,
                        "metadata_count": 1,
                        "total_size_bytes": 1024,
                        "packages": [{
                            "filename": "hello-1.0-r0.apk",
                            "path": "x86_64/hello-1.0-r0.apk",
                            "download_url": "/repo/alpine-3.24/alpine-candidate/x86_64/hello-1.0-r0.apk",
                            "arch": "x86_64",
                            "kind": "pkg",
                            "size_bytes": 1024,
                            "signed": true,
                            "nvr": "hello-1.0-r0"
                        }],
                        "metadata_files": []
                    }
                ]
            })),
            "",
            base,
            Style::plain(),
        );
        assert!(multi_out.contains("No published packages in this tag repository."));
        assert!(multi_out.contains("Tag Repo alpine-candidate (alpine-3.24, apk)"));
        assert!(multi_out.contains("https://buildit.example/repo/alpine-3.24/alpine-candidate/x86_64/hello-1.0-r0.apk"));
    }
}
