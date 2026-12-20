//! Reproducibility verification: double-build hash comparison and optional
//! `diffoscope` diff reporting.

use std::collections::BTreeMap;
use std::time::Duration;

use buildit_storage::ArtifactStore;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::process::Command;
use tokio::time::timeout;
use uuid::Uuid;

use crate::state::BuildRecord;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactReproDiff {
    pub filename: String,
    pub arch: String,
    pub original_sha256: Option<String>,
    pub rebuild_sha256: Option<String>,
    pub matched: bool,
    pub diff_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReproReport {
    pub id: Uuid,
    pub build_id: Uuid,
    pub rebuild_id: Option<Uuid>,
    pub reproducible: bool,
    pub summary: String,
    pub artifact_diffs: Vec<ArtifactReproDiff>,
    pub diffoscope_output: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Compare artifacts between an original build and a verification rebuild.
/// Runs `diffoscope --text -` if installed and local artifact files differ.
pub async fn compare_builds(
    orig: &BuildRecord,
    rebuild: &BuildRecord,
    store: &dyn ArtifactStore,
) -> ReproReport {
    let orig_map: BTreeMap<(String, String), &crate::state::BuildArtifactDto> = orig
        .artifacts
        .iter()
        .filter(|a| a.kind == "pkg" || a.kind == "debug")
        .map(|a| ((a.arch.clone(), a.filename.clone()), a))
        .collect();
    let rebuild_map: BTreeMap<(String, String), &crate::state::BuildArtifactDto> = rebuild
        .artifacts
        .iter()
        .filter(|a| a.kind == "pkg" || a.kind == "debug")
        .map(|a| ((a.arch.clone(), a.filename.clone()), a))
        .collect();

    let mut all_keys: Vec<(String, String)> = orig_map
        .keys()
        .chain(rebuild_map.keys())
        .cloned()
        .collect();
    all_keys.sort();
    all_keys.dedup();

    let mut diffs = Vec::new();
    let mut diffoscope_chunks = Vec::new();
    let mut matched_count = 0usize;
    let mut exact_count = 0usize;

    for (arch, filename) in &all_keys {
        let a = orig_map.get(&(arch.clone(), filename.clone())).copied();
        let b = rebuild_map.get(&(arch.clone(), filename.clone())).copied();
        match (a, b) {
            (Some(oa), Some(rb)) => {
                let exact_matched = oa.sha256 == rb.sha256;
                let unsigned_matched = matches!(
                    (&oa.unsigned_sha256, &rb.unsigned_sha256),
                    (Some(u1), Some(u2)) if u1 == u2
                );
                let matched = exact_matched || unsigned_matched;
                if exact_matched {
                    exact_count += 1;
                }
                if matched {
                    matched_count += 1;
                }
                let diff_summary = if exact_matched {
                    format!("bit-for-bit identical ({} bytes)", oa.size_bytes)
                } else if unsigned_matched {
                    let usha = oa.unsigned_sha256.as_deref().unwrap_or_default();
                    format!(
                        "unsigned build output identical (sha256={}); signed bytes differ ({} vs {})",
                        &usha[..usha.len().min(12)],
                        &oa.sha256[..oa.sha256.len().min(12)],
                        &rb.sha256[..rb.sha256.len().min(12)],
                    )
                } else {
                    if let Some(ds) = try_diffoscope(
                        store,
                        &format!("build-artifacts/{}/{}", orig.id, filename),
                        &format!("build-artifacts/{}/{}", rebuild.id, filename),
                    )
                    .await
                    {
                        diffoscope_chunks.push(format!("=== {filename} ({arch}) ===\n{ds}"));
                    }
                    format!(
                        "hash mismatch: orig={} ({} B) vs rebuild={} ({} B)",
                        &oa.sha256[..oa.sha256.len().min(12)],
                        oa.size_bytes,
                        &rb.sha256[..rb.sha256.len().min(12)],
                        rb.size_bytes,
                    )
                };
                diffs.push(ArtifactReproDiff {
                    filename: filename.clone(),
                    arch: arch.clone(),
                    original_sha256: Some(oa.sha256.clone()),
                    rebuild_sha256: Some(rb.sha256.clone()),
                    matched,
                    diff_summary,
                });
            }
            (Some(oa), None) => {
                diffs.push(ArtifactReproDiff {
                    filename: filename.clone(),
                    arch: arch.clone(),
                    original_sha256: Some(oa.sha256.clone()),
                    rebuild_sha256: None,
                    matched: false,
                    diff_summary: "missing in verification rebuild".into(),
                });
            }
            (None, Some(rb)) => {
                diffs.push(ArtifactReproDiff {
                    filename: filename.clone(),
                    arch: arch.clone(),
                    original_sha256: None,
                    rebuild_sha256: Some(rb.sha256.clone()),
                    matched: false,
                    diff_summary: "extra artifact produced in verification rebuild".into(),
                });
            }
            (None, None) => {}
        }
    }

    let reproducible = !diffs.is_empty() && matched_count == diffs.len();
    let summary = if diffs.is_empty() {
        "no package artifacts found to compare".into()
    } else if reproducible && exact_count == diffs.len() {
        format!(
            "REPRODUCIBLE: {matched_count}/{} artifacts matched bit-for-bit",
            diffs.len()
        )
    } else if reproducible {
        format!(
            "REPRODUCIBLE: {matched_count}/{} artifacts matched (unsigned output identical; signatures differ)",
            diffs.len()
        )
    } else {
        format!(
            "NON-REPRODUCIBLE: {matched_count}/{} artifacts matched bit-for-bit",
            diffs.len()
        )
    };

    ReproReport {
        id: Uuid::new_v4(),
        build_id: orig.id,
        rebuild_id: Some(rebuild.id),
        reproducible,
        summary,
        artifact_diffs: diffs,
        diffoscope_output: if diffoscope_chunks.is_empty() {
            None
        } else {
            Some(diffoscope_chunks.join("\n\n"))
        },
        created_at: Utc::now(),
    }
}

async fn try_diffoscope(
    store: &dyn ArtifactStore,
    key_a: &str,
    key_b: &str,
) -> Option<String> {
    let path_a = store.resolve_local_path(key_a)?;
    let path_b = store.resolve_local_path(key_b)?;
    if !path_a.exists() || !path_b.exists() {
        return None;
    }
    let fut = Command::new("diffoscope")
        .arg("--text")
        .arg("-")
        .arg(&path_a)
        .arg(&path_b)
        .output();
    let out = timeout(Duration::from_secs(30), fut).await.ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    if text.trim().is_empty() {
        None
    } else {
        Some(text.chars().take(16_384).collect())
    }
}

#[cfg(test)]
mod tests {
    use buildit_core::{BuildState, SourceType};
    use buildit_storage::LocalArtifactStore;

    use super::*;
    use crate::state::BuildArtifactDto;

    fn make_build(sha: &str) -> BuildRecord {
        BuildRecord {
            id: Uuid::new_v4(),
            package_id: None,
            target_name: "demo-release".into(),
            distro_profile_id: "fedora-44".into(),
            package_name: "sample-pkg".into(),
            nvr: "sample-pkg-0.1.0-1.fc44".into(),
            is_scratch: false,
            source_type: SourceType::Git,
            source_uri: "https://git.example.com/org/sample-pkg.git".into(),
            source_ref: "v0.1.0".into(),
            source_commit: None,
            arches: vec!["aarch64".into()],
            tags: vec![],
            state: BuildState::Succeeded,
            env_key: None,
            env_cache_hit: None,
            base_cache_hit: None,
            error_summary: None,
            manifest: None,
            artifacts: vec![BuildArtifactDto {
                filename: "sample-pkg-0.1.0-1.fc44.aarch64.rpm".into(),
                arch: "aarch64".into(),
                kind: "pkg".into(),
                size_bytes: 512,
                sha256: sha.into(),
                unsigned_sha256: None,
                signed: true,
                download_url: "/artifacts/x/sample-pkg.rpm".into(),
            }],
            repo_index_sha256: None,
            base_dockerfile: None,
            buildroot_dockerfile: None,
            compile_cache_mode: buildit_core::CompileCacheMode::Strict,
            created_by: "admin".into(),
            created_at: Utc::now(),
            finished_at: Some(Utc::now()),
        }
    }

    #[tokio::test]
    async fn compares_identical_and_divergent_builds() {
        let store = LocalArtifactStore::new(std::env::temp_dir());
        let b1 = make_build("aaaaaaaaaaaaaaaa");
        let b2 = make_build("aaaaaaaaaaaaaaaa");
        let r_ok = compare_builds(&b1, &b2, &store).await;
        assert!(r_ok.reproducible);
        assert_eq!(r_ok.artifact_diffs.len(), 1);
        assert!(r_ok.artifact_diffs[0].matched);

        let b3 = make_build("bbbbbbbbbbbbbbbb");
        let r_bad = compare_builds(&b1, &b3, &store).await;
        assert!(!r_bad.reproducible);
        assert!(!r_bad.artifact_diffs[0].matched);

        let mut b_sig_a = make_build("1111111111111111");
        b_sig_a.artifacts[0].unsigned_sha256 = Some("cccccccccccccccc".into());
        let mut b_sig_b = make_build("2222222222222222");
        b_sig_b.artifacts[0].unsigned_sha256 = Some("cccccccccccccccc".into());
        let r_unsigned = compare_builds(&b_sig_a, &b_sig_b, &store).await;
        assert!(r_unsigned.reproducible);
        assert!(r_unsigned.artifact_diffs[0].matched);
        assert!(r_unsigned.summary.contains("unsigned output identical"));
    }
}
