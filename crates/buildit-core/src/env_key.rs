use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{BuildrootMode, DistroProfile};

pub const ENV_KEY_SCHEMA_VERSION: u32 = 1;

/// Normalize dependency list: trim whitespace, drop empty/comment lines,
/// deduplicate, and sort lexicographically for deterministic hashing.
pub fn normalize_deps<I, S>(deps: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut set = BTreeSet::new();
    for raw in deps {
        let trimmed = raw.as_ref().trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        set.insert(trimmed.to_string());
    }
    set.into_iter().collect()
}

/// Specification hashed to produce the L2 base buildroot image key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BaseEnvCacheSpec {
    pub schema_version: u32,
    pub distro_id: String,
    pub distro_version: String,
    pub arch: String,
    pub driver_version: String,
    pub buildroot_mode: BuildrootMode,
    pub bootstrap_image: Option<String>,
    pub base_image_digest: Option<String>,
    pub repo_snapshot_id: String,
    pub repos: Vec<(String, String)>,
    pub sorted_base_packages: Vec<String>,
}

/// Specification hashed to produce the L1 package-specific buildroot image key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvCacheSpec {
    pub schema_version: u32,
    pub base_env_key: String,
    pub distro_id: String,
    pub distro_version: String,
    pub arch: String,
    pub driver_version: String,
    pub buildroot_mode: BuildrootMode,
    pub repo_snapshot_id: String,
    pub sorted_build_deps: Vec<String>,
    pub env_flags: BTreeMap<String, String>,
}

impl BaseEnvCacheSpec {
    pub fn from_profile(
        profile: &DistroProfile,
        arch: &str,
        repo_snapshot_id: impl Into<String>,
        driver_version: impl Into<String>,
    ) -> Self {
        let mut repos = profile.rendered_repos(arch);
        repos.sort();
        Self {
            schema_version: ENV_KEY_SCHEMA_VERSION,
            distro_id: profile.id.clone(),
            distro_version: profile.version.clone(),
            arch: arch.to_string(),
            driver_version: driver_version.into(),
            buildroot_mode: profile.buildroot.mode,
            bootstrap_image: profile.buildroot.bootstrap_image.clone(),
            base_image_digest: profile.base_image_digest_for(arch).map(ToString::to_string),
            repo_snapshot_id: repo_snapshot_id.into(),
            repos,
            sorted_base_packages: normalize_deps(&profile.buildroot.base_packages),
        }
    }

    pub fn compute_key(&self) -> String {
        sha256_json_hex(self)
    }
}

impl EnvCacheSpec {
    pub fn from_base_and_deps(
        base: &BaseEnvCacheSpec,
        build_deps: &[String],
        env_flags: BTreeMap<String, String>,
    ) -> Self {
        Self {
            schema_version: ENV_KEY_SCHEMA_VERSION,
            base_env_key: base.compute_key(),
            distro_id: base.distro_id.clone(),
            distro_version: base.distro_version.clone(),
            arch: base.arch.clone(),
            driver_version: base.driver_version.clone(),
            buildroot_mode: base.buildroot_mode,
            repo_snapshot_id: base.repo_snapshot_id.clone(),
            sorted_build_deps: normalize_deps(build_deps),
            env_flags,
        }
    }

    pub fn compute_key(&self) -> String {
        sha256_json_hex(self)
    }
}

pub fn format_oci_ref(registry: &str, distro_profile_id: &str, arch: &str, tag: &str) -> String {
    let reg = registry.trim_end_matches('/');
    format!("{reg}/buildit-env/{distro_profile_id}/{arch}:{tag}")
}

pub fn sha256_json_hex<T: Serialize>(value: &T) -> String {
    let bytes = serde_json::to_vec(value).expect("cache spec must be JSON serializable");
    hex::encode(Sha256::digest(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn sample_alpine_profile() -> DistroProfile {
        DistroProfile {
            id: "alpine".into(),
            version: "3.24".into(),
            family: DistroFamily::Apk,
            display_name: "Alpine 3.24".into(),
            arches: vec!["x86_64".into(), "aarch64".into()],
            buildroot: BuildrootConfig {
                mode: BuildrootMode::RepoScratch,
                bootstrap_image: Some("docker.io/library/alpine:3.24".into()),
                base_image_digests: BTreeMap::new(),
                base_packages: vec!["sudo".into(), "abuild".into(), "alpine-base".into()],
            },
            repositories: vec![RepositoryDef {
                name: "main".into(),
                url_template: "https://mirrors.tuna.tsinghua.edu.cn/alpine/v{version}/main".into(),
                enabled: true,
            }],
            source: SourceConfig {
                recipe_file: "APKBUILD".into(),
                dep_extract_cmd: "echo python3".into(),
            },
            build: BuildConfig {
                user: "builder".into(),
                cmd: "abuild -r -K".into(),
                artifact_globs: vec!["packages/**/*.apk".into()],
                env: BTreeMap::new(),
            },
            repo: RepoConfig {
                index_cmd: "apk index -o APKINDEX.tar.gz *.apk".into(),
                sign_algo: SignAlgo::AbuildRsa,
            },
        }
    }

    #[test]
    fn env_key_is_order_independent_and_deduplicates_deps() {
        let profile = sample_alpine_profile();
        let base = BaseEnvCacheSpec::from_profile(&profile, "x86_64", "snap-001", "1");
        let k1 = EnvCacheSpec::from_base_and_deps(
            &base,
            &["python3".into(), "gcc".into(), "python3".into(), " ".into()],
            BTreeMap::new(),
        )
        .compute_key();
        let k2 = EnvCacheSpec::from_base_and_deps(
            &base,
            &["gcc".into(), "python3".into(), "# comment".into()],
            BTreeMap::new(),
        )
        .compute_key();
        assert_eq!(k1, k2);
        assert_eq!(k1.len(), 64);
    }

    #[test]
    fn env_key_changes_when_snapshot_or_dep_changes() {
        let profile = sample_alpine_profile();
        let base1 = BaseEnvCacheSpec::from_profile(&profile, "x86_64", "snap-001", "1");
        let base2 = BaseEnvCacheSpec::from_profile(&profile, "x86_64", "snap-002", "1");
        let k1 = EnvCacheSpec::from_base_and_deps(&base1, &["python3".into()], BTreeMap::new())
            .compute_key();
        let k2 = EnvCacheSpec::from_base_and_deps(&base2, &["python3".into()], BTreeMap::new())
            .compute_key();
        let k3 = EnvCacheSpec::from_base_and_deps(
            &base1,
            &["python3".into(), "make".into()],
            BTreeMap::new(),
        )
        .compute_key();
        assert_ne!(k1, k2);
        assert_ne!(k1, k3);
    }
}
