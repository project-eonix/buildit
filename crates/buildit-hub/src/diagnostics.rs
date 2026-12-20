//! Build failure diagnostics (log tail + dep diff vs last good build) and
//! reference-counted LRU eviction for cached buildroot/base OCI images.

use std::collections::BTreeSet;

use buildit_core::{BuildState, EnvImageRecord, EnvLayerKind, LogEntry};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::state::BuildRecord;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildDiagnostics {
    pub build_id: Uuid,
    pub state: BuildState,
    pub error_summary: Option<String>,
    pub failure_log_tail: Vec<String>,
    pub detected_issues: Vec<String>,
    pub last_good_build_id: Option<Uuid>,
    pub last_good_nvr: Option<String>,
    pub deps_added: Vec<String>,
    pub deps_removed: Vec<String>,
}

/// Produce failure diagnostics and dependency diff against the last succeeded
/// build for the same `(package_name, distro_profile_id)`.
pub fn analyze_build_diagnostics(
    build: &BuildRecord,
    all_builds: &[BuildRecord],
    logs: &[LogEntry],
) -> BuildDiagnostics {
    let tail: Vec<String> = logs
        .iter()
        .filter(|l| l.stream == "stderr" || l.stage == "error" || l.line.contains("ERROR"))
        .rev()
        .take(40)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|l| format!("[{}:{}] {}", l.stage, l.stream, l.line))
        .collect();

    let combined_tail = if tail.is_empty() {
        logs.iter()
            .rev()
            .take(25)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|l| format!("[{}:{}] {}", l.stage, l.stream, l.line))
            .collect()
    } else {
        tail
    };

    let mut issues = Vec::new();
    let joined = format!(
        "{}\n{}",
        build.error_summary.as_deref().unwrap_or(""),
        combined_tail.join("\n")
    )
    .to_ascii_lowercase();
    if joined.contains("network is unreachable") || joined.contains("temporary failure in name resolution") {
        issues.push("Offline build isolation triggered: package tried to access the network during Stage 2 (--network=none)".into());
    }
    if (joined.contains("abuild") || joined.contains("apkbuild")) && joined.contains("url") {
        issues.push("APKBUILD recipe validation failed (e.g. missing url or invalid field)".into());
    }
    if joined.contains("no match for argument") || joined.contains("unable to select packages") {
        issues.push("Missing build dependency in configured distro repositories".into());
    }
    if joined.contains("timed out") {
        issues.push("Build container exceeded execution timeout".into());
    }

    let last_good = all_builds
        .iter()
        .filter(|b| {
            b.id != build.id
                && b.package_name == build.package_name
                && b.distro_profile_id == build.distro_profile_id
                && b.state == BuildState::Succeeded
        })
        .max_by_key(|b| b.created_at);

    let current_deps: BTreeSet<String> = build
        .manifest
        .as_ref()
        .map(|m| m.resolved_build_deps.iter().cloned().collect())
        .unwrap_or_default();
    let prev_deps: BTreeSet<String> = last_good
        .and_then(|b| b.manifest.as_ref())
        .map(|m| m.resolved_build_deps.iter().cloned().collect())
        .unwrap_or_default();

    let deps_added: Vec<String> = current_deps.difference(&prev_deps).cloned().collect();
    let deps_removed: Vec<String> = prev_deps.difference(&current_deps).cloned().collect();

    BuildDiagnostics {
        build_id: build.id,
        state: build.state,
        error_summary: build.error_summary.clone(),
        failure_log_tail: combined_tail,
        detected_issues: issues,
        last_good_build_id: last_good.map(|b| b.id),
        last_good_nvr: last_good.map(|b| b.nvr.clone()),
        deps_added,
        deps_removed,
    }
}

#[derive(Debug, Clone)]
pub struct LruGcPlan {
    pub evict_keys: Vec<String>,
    pub reclaimable_bytes: u64,
    pub retained_count: usize,
}

/// Reference-counted LRU eviction planner:
/// 1. Never evicts `pinned == true` images.
/// 2. Evaluates `Buildroot` images oldest-used first (`last_used_at` ascending)
///    against `max_age_hours` and `max_total_bytes`.
/// 3. Only evicts unpinned `Base` images when zero retained `Buildroot` images
///    reference them via `parent_env_key`.
pub fn plan_env_image_gc(
    images: &[EnvImageRecord],
    now: DateTime<Utc>,
    max_age_hours: Option<u64>,
    max_total_bytes: Option<u64>,
) -> LruGcPlan {
    let mut evict_set: BTreeSet<String> = BTreeSet::new();
    let mut total_bytes: u64 = images.iter().map(|i| i.size_bytes).sum();

    // Sort unpinned buildroots by LRU (oldest last_used_at first, then lowest hit_count).
    let mut buildroots: Vec<&EnvImageRecord> = images
        .iter()
        .filter(|i| !i.pinned && i.layer_kind == EnvLayerKind::Buildroot)
        .collect();
    buildroots.sort_by(|a, b| {
        a.last_used_at
            .cmp(&b.last_used_at)
            .then_with(|| a.hit_count.cmp(&b.hit_count))
    });

    let cutoff = max_age_hours.map(|h| now - Duration::hours(h as i64));

    for br in buildroots {
        let too_old = cutoff.is_some_and(|c| br.last_used_at < c);
        let over_budget = max_total_bytes.is_some_and(|budget| total_bytes > budget);
        let default_cold = max_age_hours.is_none() && max_total_bytes.is_none() && br.hit_count <= 1;
        if too_old || over_budget || default_cold {
            evict_set.insert(br.env_key.clone());
            total_bytes = total_bytes.saturating_sub(br.size_bytes);
        }
    }

    // Collect base_env_keys still referenced by retained buildroots.
    let referenced_bases: BTreeSet<String> = images
        .iter()
        .filter(|i| i.layer_kind == EnvLayerKind::Buildroot && !evict_set.contains(&i.env_key))
        .filter_map(|i| i.parent_env_key.clone())
        .collect();

    // Consider unpinned, unreferenced base images by LRU.
    let mut bases: Vec<&EnvImageRecord> = images
        .iter()
        .filter(|i| {
            !i.pinned
                && i.layer_kind == EnvLayerKind::Base
                && !referenced_bases.contains(&i.env_key)
        })
        .collect();
    bases.sort_by(|a, b| a.last_used_at.cmp(&b.last_used_at));

    for base in bases {
        let too_old = cutoff.is_some_and(|c| base.last_used_at < c);
        let over_budget = max_total_bytes.is_some_and(|budget| total_bytes > budget);
        if too_old || over_budget {
            evict_set.insert(base.env_key.clone());
            total_bytes = total_bytes.saturating_sub(base.size_bytes);
        }
    }

    let reclaimable_bytes: u64 = images
        .iter()
        .filter(|i| evict_set.contains(&i.env_key))
        .map(|i| i.size_bytes)
        .sum();
    let evict_keys: Vec<String> = evict_set.into_iter().collect();
    let retained_count = images.len().saturating_sub(evict_keys.len());

    LruGcPlan {
        evict_keys,
        reclaimable_bytes,
        retained_count,
    }
}

#[cfg(test)]
mod tests {
    use buildit_core::BuildrootMode;

    use super::*;

    fn img(
        key: &str,
        kind: EnvLayerKind,
        parent: Option<&str>,
        size: u64,
        age_hours: i64,
        pinned: bool,
    ) -> EnvImageRecord {
        let ts = Utc::now() - Duration::hours(age_hours);
        EnvImageRecord {
            env_key: key.into(),
            layer_kind: kind,
            parent_env_key: parent.map(ToString::to_string),
            distro_profile_id: "alpine-3.24".into(),
            arch: "aarch64".into(),
            buildroot_mode: BuildrootMode::RepoScratch,
            repo_snapshot_id: None,
            oci_ref: format!("127.0.0.1:5000/env:{key}"),
            oci_digest: None,
            deps: vec![],
            installed_packages: vec![],
            size_bytes: size,
            hit_count: 2,
            pinned,
            last_used_at: ts,
            created_at: ts,
        }
    }

    #[test]
    fn lru_gc_protects_pinned_and_referenced_base_images() {
        let now = Utc::now();
        let images = vec![
            img("base-used", EnvLayerKind::Base, None, 100, 72, false),
            img("base-orphan", EnvLayerKind::Base, None, 100, 72, false),
            img("br-pinned", EnvLayerKind::Buildroot, Some("base-used"), 200, 72, true),
            img("br-old", EnvLayerKind::Buildroot, Some("base-orphan"), 200, 72, false),
            img("br-fresh", EnvLayerKind::Buildroot, Some("base-used"), 200, 1, false),
        ];

        let plan = plan_env_image_gc(&images, now, Some(24), None);
        // br-old and base-orphan should be evicted; base-used is protected by br-pinned & br-fresh!
        assert!(plan.evict_keys.contains(&"br-old".to_string()));
        assert!(plan.evict_keys.contains(&"base-orphan".to_string()));
        assert!(!plan.evict_keys.contains(&"base-used".to_string()));
        assert!(!plan.evict_keys.contains(&"br-pinned".to_string()));
        assert!(!plan.evict_keys.contains(&"br-fresh".to_string()));
        assert_eq!(plan.reclaimable_bytes, 300);
    }
}
