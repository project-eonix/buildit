//! Repository snapshot engine: lazy external metadata probing (`repomd.xml` /
//! `APKINDEX.tar.gz`) and internal tag inheritance chain resolution.
//!
//! Probing is strictly metadata-only: recording a new snapshot NEVER triggers
//! eager base image builds.

use std::collections::{BTreeSet, VecDeque};
use std::time::Duration;

use buildit_core::{
    DistroFamily, DistroProfile, ExternalRepoDigest, InternalRepoDef, RepoSnapshotRecord,
    RepoSyncPolicy, RepositoryDef,
};
use buildit_storage::ArtifactStore;
use chrono::Utc;
use sha2::{Digest, Sha256};
use tracing::{debug, info, warn};

use crate::state::AppState;

/// Compute the metadata URL for an external repository based on distro family.
pub fn external_metadata_url(family: DistroFamily, rendered_url: &str, arch: &str) -> String {
    let base = rendered_url.trim_end_matches('/');
    match family {
        DistroFamily::Rpm => format!("{base}/repodata/repomd.xml"),
        DistroFamily::Apk => format!("{base}/{arch}/APKINDEX.tar.gz"),
        DistroFamily::Custom => format!("{base}/SHA256SUMS"),
    }
}

/// Probe a single external repository metadata URL and return its SHA-256 hex digest.
pub async fn probe_metadata_sha256(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("request failed for {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {} for {url}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("failed reading body for {url}: {e}"))?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Walk `start_tag` and its `parent_tags` inheritance chain in priority order
/// (child tag first, then parents breadth-first, cycle-safe).
pub fn resolve_tag_chain(tags: &[crate::state::TagRecord], start_tag: &str) -> Vec<String> {
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    let mut ordered = Vec::new();

    if !start_tag.trim().is_empty() {
        queue.push_back(start_tag.to_string());
    }
    while let Some(name) = queue.pop_front() {
        if !visited.insert(name.clone()) {
            continue;
        }
        ordered.push(name.clone());
        if let Some(tag) = tags.iter().find(|t| t.name == name) {
            for parent in &tag.parent_tags {
                if !visited.contains(parent) {
                    queue.push_back(parent.clone());
                }
            }
        }
    }
    ordered
}

async fn sha256_store_key_if_exists(store: &dyn ArtifactStore, key: &str) -> Option<String> {
    let bytes = store.get_bytes(key).await.ok()?;
    Some(hex::encode(Sha256::digest(&bytes)))
}

/// Discover non-empty internal tag repositories in `tag_chain` that already have
/// a published repository index in the configured `ArtifactStore`.
pub async fn discover_internal_repos(
    store: &dyn ArtifactStore,
    internal_repo_base_url: &str,
    distro_profile_id: &str,
    family: DistroFamily,
    arch: &str,
    tag_chain: &[String],
    public_key_url: Option<&str>,
) -> Vec<InternalRepoDef> {
    let base = internal_repo_base_url.trim_end_matches('/');
    let mut out = Vec::new();
    for (idx, tag) in tag_chain.iter().enumerate() {
        let prefix = format!("repo/{distro_profile_id}/{tag}");
        let index_digest = match family {
            DistroFamily::Rpm => {
                match sha256_store_key_if_exists(store, &format!("{prefix}/repodata/repomd.xml"))
                    .await
                {
                    Some(d) => Some(d),
                    None => {
                        sha256_store_key_if_exists(
                            store,
                            &format!("{prefix}/{arch}/repodata/repomd.xml"),
                        )
                        .await
                    }
                }
            }
            DistroFamily::Apk => {
                match sha256_store_key_if_exists(store, &format!("{prefix}/{arch}/APKINDEX.tar.gz"))
                    .await
                {
                    Some(d) => Some(d),
                    None => {
                        sha256_store_key_if_exists(store, &format!("{prefix}/APKINDEX.tar.gz"))
                            .await
                    }
                }
            }
            DistroFamily::Custom => {
                sha256_store_key_if_exists(store, &format!("{prefix}/SHA256SUMS")).await
            }
        };
        if let Some(hex_digest) = index_digest {
            let url = format!("{base}/repo/{distro_profile_id}/{tag}");
            out.push(InternalRepoDef {
                tag: tag.clone(),
                url,
                index_digest: format!("sha256:{hex_digest}"),
                public_key_url: public_key_url.map(ToString::to_string),
                priority: 10 + (idx as u32) * 5,
            });
        }
    }
    out
}

/// Compute deterministic `base_snapshot_id` (external repos only) and full
/// `snapshot_id` (external + internal tag chain).
pub fn compute_snapshot_ids(
    distro_profile_id: &str,
    tag_name: &str,
    arch: &str,
    external_repos: &[ExternalRepoDigest],
    internal_repos: &[InternalRepoDef],
) -> (String, String) {
    let mut ext_canonical: Vec<(&str, &str, &str, &str)> = external_repos
        .iter()
        .map(|r| {
            (
                r.name.as_str(),
                r.url.as_str(),
                r.mutability.as_str(),
                r.metadata_sha256.as_str(),
            )
        })
        .collect();
    ext_canonical.sort();

    let base_payload = serde_json::to_vec(&(distro_profile_id, arch, &ext_canonical))
        .expect("base snapshot payload must serialize");
    let base_hex = hex::encode(Sha256::digest(&base_payload));
    let base_snapshot_id = format!("base-snap-{}", &base_hex[..16]);

    let full_payload = serde_json::to_vec(&(&base_snapshot_id, tag_name, internal_repos))
        .expect("full snapshot payload must serialize");
    let full_hex = hex::encode(Sha256::digest(&full_payload));
    let snapshot_id = format!("snap-{}", &full_hex[..16]);

    (base_snapshot_id, snapshot_id)
}

fn find_public_key_url(state: &AppState, family: DistroFamily) -> Option<String> {
    let base = state.cfg.internal_repo_base_url.trim_end_matches('/');
    let keys = state.keys.try_read().ok()?;
    let matching = keys.iter().find(|k| match family {
        DistroFamily::Rpm => k.algo == buildit_core::SignAlgo::GpgRpm,
        DistroFamily::Apk => k.algo == buildit_core::SignAlgo::AbuildRsa,
        DistroFamily::Custom => false,
    });
    matching.map(|k| format!("{base}/keys/{}.pub", k.id))
}

fn latest_external_digest(
    snapshots: &[RepoSnapshotRecord],
    distro_profile_id: &str,
    arch: &str,
    repo_name: &str,
    repo_url: &str,
) -> Option<ExternalRepoDigest> {
    snapshots
        .iter()
        .filter(|s| s.distro_profile_id == distro_profile_id && s.arch == arch)
        .max_by_key(|s| s.created_at)
        .and_then(|s| {
            s.external_repos
                .iter()
                .find(|r| r.name == repo_name && r.url == repo_url)
                .cloned()
        })
}

fn fallback_digest(repo: &RepositoryDef, url: &str) -> ExternalRepoDigest {
    let synthetic = hex::encode(Sha256::digest(format!("unprobed:{}:{}", repo.name, url).as_bytes()));
    ExternalRepoDigest {
        name: repo.name.clone(),
        url: url.to_string(),
        mutability: repo.mutability,
        sync_policy: repo.effective_sync_policy(),
        metadata_sha256: format!("unprobed:{}", &synthetic[..16]),
        checked_at: Utc::now(),
    }
}

/// Resolve (or refresh) the repository snapshot for `(distro_profile_id, tag_name, arch)`.
///
/// - `probe_tracking`: if true, probe `tracking` external repos over HTTP.
/// - `force_pinned`: if true, also re-probe `pinned` (including `immutable`) repos.
/// - Never triggers any base or buildroot image build.
pub async fn resolve_or_refresh_snapshot(
    state: &AppState,
    profile: &DistroProfile,
    tag_name: &str,
    arch: &str,
    probe_tracking: bool,
    force_pinned: bool,
) -> RepoSnapshotRecord {
    let distro_profile_id = profile.profile_key();
    let existing_snapshots = state.repo_snapshots.read().await.clone();
    let client = crate::state::build_outbound_http_client(
        &state.cfg.proxy,
        Duration::from_secs(15),
        concat!("buildit-hub/", env!("CARGO_PKG_VERSION")),
    );

    let mut external_repos = Vec::new();
    for repo in profile.repositories.iter().filter(|r| r.enabled) {
        let rendered_url = repo.render_url(&profile.version, arch);
        let policy = repo.effective_sync_policy();
        let cached = latest_external_digest(
            &existing_snapshots,
            &distro_profile_id,
            arch,
            &repo.name,
            &rendered_url,
        );

        let should_probe = match policy {
            RepoSyncPolicy::Pinned => {
                force_pinned
                    || cached
                        .as_ref()
                        .map(|c| c.metadata_sha256.starts_with("unprobed:"))
                        .unwrap_or(true)
            }
            RepoSyncPolicy::Tracking => {
                probe_tracking
                    || cached
                        .as_ref()
                        .map(|c| c.metadata_sha256.starts_with("unprobed:"))
                        .unwrap_or(true)
            }
        };

        let digest = if should_probe {
            let meta_url = external_metadata_url(profile.family, &rendered_url, arch);
            match probe_metadata_sha256(&client, &meta_url).await {
                Ok(sha) => ExternalRepoDigest {
                    name: repo.name.clone(),
                    url: rendered_url,
                    mutability: repo.mutability,
                    sync_policy: policy,
                    metadata_sha256: sha,
                    checked_at: Utc::now(),
                },
                Err(err) => {
                    warn!(
                        profile = %distro_profile_id,
                        arch = %arch,
                        repo = %repo.name,
                        error = %err,
                        "external repo metadata probe failed; retaining previous or fallback digest"
                    );
                    cached.unwrap_or_else(|| fallback_digest(repo, &rendered_url))
                }
            }
        } else {
            cached.unwrap_or_else(|| fallback_digest(repo, &rendered_url))
        };

        external_repos.push(digest);
    }

    let tags = state.tags.read().await.clone();
    let tag_chain = resolve_tag_chain(&tags, tag_name);
    let pubkey_url = find_public_key_url(state, profile.family);
    let internal_repos = discover_internal_repos(
        state.store.as_ref(),
        &state.cfg.internal_repo_base_url,
        &distro_profile_id,
        profile.family,
        arch,
        &tag_chain,
        pubkey_url.as_deref(),
    )
    .await;

    let (base_snapshot_id, id) = compute_snapshot_ids(
        &distro_profile_id,
        tag_name,
        arch,
        &external_repos,
        &internal_repos,
    );

    let mut snapshots = state.repo_snapshots.write().await;
    if let Some(existing) = snapshots.iter().find(|s| s.id == id).cloned() {
        return existing;
    }

    let record = RepoSnapshotRecord {
        id,
        base_snapshot_id,
        distro_profile_id: distro_profile_id.clone(),
        tag_name: tag_name.to_string(),
        arch: arch.to_string(),
        external_repos,
        internal_repos,
        created_at: Utc::now(),
    };
    snapshots.push(record.clone());
    drop(snapshots);

    if let Some(db) = &state.db {
        let _ = db.upsert_repo_snapshot(&record).await;
    }
    info!(
        snapshot_id = %record.id,
        base_snapshot_id = %record.base_snapshot_id,
        profile = %record.distro_profile_id,
        tag = %record.tag_name,
        arch = %record.arch,
        internal_repos = record.internal_repos.len(),
        "recorded repository snapshot (lazy, no eager base build)"
    );
    record
}

/// Spawn the background lazy external repository metadata prober.
/// Probes `tracking` repos periodically and records new snapshots without
/// triggering any image builds.
pub fn spawn_repo_snapshot_prober(state: AppState, interval_secs: u64) {
    if interval_secs == 0 {
        info!("background repo snapshot prober disabled (interval=0)");
        return;
    }
    info!(interval_secs, "starting lazy background repo snapshot prober");
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(interval_secs));
        // Skip immediate tick so startup stays fast; first probe runs after one interval.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            let targets = state.targets.read().await.clone();
            let profiles = state.profiles.read().await.clone();
            if targets.is_empty() {
                continue;
            }
            let task = state
                .start_hub_task(
                    "repo_refresh",
                    "refreshSnapshot",
                    "scheduler",
                    format!("periodic probe ({} target(s))", targets.len()),
                    "hub",
                    None,
                    None,
                    serde_json::json!({
                        "trigger": "scheduler",
                        "target_count": targets.len(),
                        "force_pinned": false,
                    }),
                )
                .await;
            let mut probed = 0usize;
            for target in &targets {
                let Some(pdto) = profiles.iter().find(|p| p.id == target.distro_profile_id) else {
                    continue;
                };
                for arch in &target.enabled_arches {
                    let snap = resolve_or_refresh_snapshot(
                        &state,
                        &pdto.profile,
                        &target.build_tag,
                        arch,
                        true,
                        false,
                    )
                    .await;
                    probed += 1;
                    state
                        .append_standalone_task_log(
                            task.id,
                            None,
                            "probe",
                            "system",
                            format!(
                                "[probe] target={} tag={} arch={} snapshot={}",
                                target.name, target.build_tag, arch, snap.id
                            ),
                        )
                        .await;
                    debug!(
                        target = %target.name,
                        arch = %arch,
                        snapshot_id = %snap.id,
                        "periodic lazy repo probe completed"
                    );
                }
            }
            state
                .finish_hub_task(
                    task.id,
                    serde_json::json!({
                        "targets": targets.len(),
                        "probed": probed,
                    }),
                )
                .await;
        }
    });
}

/// Check whether an installed package matches an internal tag's published artifact filenames
/// or build records so we can label `source = internal | external`.
pub fn tag_internal_package_names(state_builds: &[crate::state::BuildRecord], tag_chain: &[String]) -> BTreeSet<String> {
    let tag_set: BTreeSet<&str> = tag_chain.iter().map(String::as_str).collect();
    state_builds
        .iter()
        .filter(|b| b.state == buildit_core::BuildState::Succeeded && b.tags.iter().any(|t| tag_set.contains(t.as_str())))
        .map(|b| b.package_name.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::TagRecord;
    use buildit_core::RepoMutability;

    #[test]
    fn resolves_tag_inheritance_chain_in_priority_order_and_breaks_cycles() {
        let tags = vec![
            TagRecord {
                id: uuid::Uuid::new_v4(),
                name: "f44-side-1".into(),
                distro_profile_id: "fedora-44".into(),
                description: String::new(),
                parent_tags: vec!["f44-build".into()],
                locked: false,
                is_side_tag: true,
                base_tag: Some("f44-build".into()),
                merged_at: None,
                archived: false,
            },
            TagRecord {
                id: uuid::Uuid::new_v4(),
                name: "f44-build".into(),
                distro_profile_id: "fedora-44".into(),
                description: String::new(),
                parent_tags: vec!["f44-stable".into()],
                locked: false,
                is_side_tag: false,
                base_tag: None,
                merged_at: None,
                archived: false,
            },
            TagRecord {
                id: uuid::Uuid::new_v4(),
                name: "f44-stable".into(),
                distro_profile_id: "fedora-44".into(),
                description: String::new(),
                parent_tags: vec!["f44-side-1".into()], // cycle
                locked: false,
                is_side_tag: false,
                base_tag: None,
                merged_at: None,
                archived: false,
            },
        ];
        let chain = resolve_tag_chain(&tags, "f44-side-1");
        assert_eq!(chain, vec!["f44-side-1", "f44-build", "f44-stable"]);
    }

    #[test]
    fn snapshot_ids_decouple_external_base_from_internal_tag_changes() {
        let ext = vec![ExternalRepoDigest {
            name: "fedora".into(),
            url: "https://mirrors.tuna.tsinghua.edu.cn/fedora/releases/44/Everything/x86_64/os/".into(),
            mutability: RepoMutability::Immutable,
            sync_policy: RepoSyncPolicy::Pinned,
            metadata_sha256: "aaaa".into(),
            checked_at: Utc::now(),
        }];
        let (base1, full1) = compute_snapshot_ids("fedora-44", "f44-build", "x86_64", &ext, &[]);
        let internal = vec![InternalRepoDef {
            tag: "f44-build".into(),
            url: "http://host.docker.internal:8080/repo/fedora-44/f44-build".into(),
            index_digest: "sha256:bbbb".into(),
            public_key_url: None,
            priority: 10,
        }];
        let (base2, full2) =
            compute_snapshot_ids("fedora-44", "f44-build", "x86_64", &ext, &internal);

        assert_eq!(base1, base2);
        assert_ne!(full1, full2);
    }

    #[tokio::test]
    async fn discovers_non_empty_internal_repos_only() {
        let dir = std::env::temp_dir().join(format!("buildit-snap-test-{}", uuid::Uuid::new_v4()));
        let store = buildit_storage::LocalArtifactStore::new(&dir);
        store
            .put_bytes("repo/fedora-44/f44-build/repodata/repomd.xml", b"<repomd/>")
            .await
            .unwrap();

        let found = discover_internal_repos(
            &store,
            "http://host.docker.internal:8080",
            "fedora-44",
            DistroFamily::Rpm,
            "x86_64",
            &["f44-side".into(), "f44-build".into(), "f44-stable".into()],
            Some("http://host.docker.internal:8080/keys/rpm.pub"),
        )
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].tag, "f44-build");
        assert_eq!(found[0].priority, 15);
        assert!(found[0].index_digest.starts_with("sha256:"));
    }

    struct MemoryOnlyStore {
        objects: std::sync::Mutex<std::collections::HashMap<String, Vec<u8>>>,
    }

    impl MemoryOnlyStore {
        fn new() -> Self {
            Self {
                objects: std::sync::Mutex::new(std::collections::HashMap::new()),
            }
        }
    }

    #[async_trait::async_trait]
    impl ArtifactStore for MemoryOnlyStore {
        async fn put_bytes(
            &self,
            key: &str,
            bytes: &[u8],
        ) -> Result<buildit_storage::StoredObjectMeta, buildit_storage::StorageError> {
            self.objects
                .lock()
                .unwrap()
                .insert(key.to_string(), bytes.to_vec());
            Ok(buildit_storage::StoredObjectMeta {
                key: key.to_string(),
                size_bytes: bytes.len() as u64,
                sha256: hex::encode(Sha256::digest(bytes)),
            })
        }

        async fn get_bytes(&self, key: &str) -> Result<Vec<u8>, buildit_storage::StorageError> {
            self.objects
                .lock()
                .unwrap()
                .get(key)
                .cloned()
                .ok_or_else(|| buildit_storage::StorageError::Backend(format!("missing: {key}")))
        }

        async fn exists(&self, key: &str) -> Result<bool, buildit_storage::StorageError> {
            Ok(self.objects.lock().unwrap().contains_key(key))
        }

        async fn list_prefix(&self, prefix: &str) -> Result<Vec<String>, buildit_storage::StorageError> {
            let mut out: Vec<String> = self
                .objects
                .lock()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with(prefix))
                .cloned()
                .collect();
            out.sort();
            Ok(out)
        }

        fn resolve_local_path(&self, _key: &str) -> Option<std::path::PathBuf> {
            None
        }
    }

    #[tokio::test]
    async fn discovers_internal_repos_from_remote_store_without_local_paths() {
        let store = MemoryOnlyStore::new();
        store
            .put_bytes(
                "repo/alpine-3.24/alpine-3.24-build/x86_64/APKINDEX.tar.gz",
                b"apkindex-bytes",
            )
            .await
            .unwrap();
        store
            .put_bytes(
                "repo/custom-1/c1-release/SHA256SUMS",
                b"deadbeef  pkg.tar\n",
            )
            .await
            .unwrap();

        let apk_found = discover_internal_repos(
            &store,
            "http://hub.local",
            "alpine-3.24",
            DistroFamily::Apk,
            "x86_64",
            &["alpine-3.24-build".into(), "alpine-3.24-release".into()],
            Some("http://hub.local/keys/apk.pub"),
        )
        .await;
        assert_eq!(apk_found.len(), 1);
        assert_eq!(apk_found[0].tag, "alpine-3.24-build");
        assert_eq!(
            apk_found[0].index_digest,
            format!("sha256:{}", hex::encode(Sha256::digest(b"apkindex-bytes")))
        );

        let custom_found = discover_internal_repos(
            &store,
            "http://hub.local",
            "custom-1",
            DistroFamily::Custom,
            "x86_64",
            &["c1-release".into()],
            None,
        )
        .await;
        assert_eq!(custom_found.len(), 1);
        assert_eq!(custom_found[0].tag, "c1-release");
    }
}
