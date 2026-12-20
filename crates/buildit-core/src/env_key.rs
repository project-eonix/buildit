use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{BuildrootMode, DistroProfile, InternalRepoDef};

pub const ENV_KEY_SCHEMA_VERSION: u32 = 2;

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

fn default_env_build_uid() -> u32 {
    1000
}

/// Specification hashed to produce the base image key.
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
    #[serde(default)]
    pub package_manager: Option<String>,
    #[serde(default = "default_env_build_uid")]
    pub build_uid: u32,
    pub repo_snapshot_id: String,
    pub repos: Vec<(String, String)>,
    pub sorted_base_packages: Vec<String>,
}

/// Specification hashed to produce the package-specific buildroot image key.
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
    #[serde(default)]
    pub internal_repos: Vec<InternalRepoDef>,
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
            package_manager: profile.buildroot.package_manager.clone(),
            build_uid: profile.buildroot.build_uid,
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
        Self::from_base_deps_and_repos(
            base,
            base.repo_snapshot_id.clone(),
            build_deps,
            Vec::new(),
            env_flags,
        )
    }

    pub fn from_base_deps_and_repos(
        base: &BaseEnvCacheSpec,
        full_repo_snapshot_id: impl Into<String>,
        build_deps: &[String],
        internal_repos: Vec<InternalRepoDef>,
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
            repo_snapshot_id: full_repo_snapshot_id.into(),
            sorted_build_deps: normalize_deps(build_deps),
            internal_repos,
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
                package_manager: None,
                bootstrap_cmd: None,
                install_deps_cmd: None,
                inventory_cmd: None,
                build_uid: 1000,
            },
            repositories: vec![RepositoryDef {
                name: "main".into(),
                url_template: "https://repo.example.com/alpine/v{version}/main".into(),
                enabled: true,
                mutability: RepoMutability::Mutable,
                sync_policy: Some(RepoSyncPolicy::Tracking),
            }],
            source: SourceConfig {
                recipe_file: "APKBUILD".into(),
                dep_extract_cmd: "echo python3".into(),
                prep_cmd: None,
                recipe_subdir: None,
                fetch_cmd: None,
                package_cmd: None,
                source_artifact_globs: Vec::new(),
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

    #[test]
    fn internal_repo_change_invalidates_buildroot_but_preserves_base_key() {
        let profile = sample_alpine_profile();
        let base = BaseEnvCacheSpec::from_profile(&profile, "x86_64", "ext-snap-001", "1");
        let base_key = base.compute_key();

        let env_no_internal = EnvCacheSpec::from_base_deps_and_repos(
            &base,
            "full-snap-001",
            &["python3".into()],
            vec![],
            BTreeMap::new(),
        );
        let env_with_internal = EnvCacheSpec::from_base_deps_and_repos(
            &base,
            "full-snap-002",
            &["python3".into()],
            vec![InternalRepoDef {
                tag: "alpine-3.24-build".into(),
                url: "http://hub:8080/repo/alpine-3.24/alpine-3.24-build/x86_64".into(),
                index_digest: "sha256:abcd".into(),
                public_key_url: None,
                priority: 10,
            }],
            BTreeMap::new(),
        );
        assert_eq!(env_no_internal.base_env_key, base_key);
        assert_eq!(env_with_internal.base_env_key, base_key);
        assert_ne!(env_no_internal.compute_key(), env_with_internal.compute_key());
    }

    #[test]
    fn repo_mutability_defaults_sync_policy_and_nevra_formats_cleanly() {
        let imm = RepositoryDef {
            name: "fedora".into(),
            url_template: "https://example.com/{version}/{arch}".into(),
            enabled: true,
            mutability: RepoMutability::Immutable,
            sync_policy: None,
        };
        assert_eq!(imm.effective_sync_policy(), RepoSyncPolicy::Pinned);

        let mut_repo = RepositoryDef {
            name: "updates".into(),
            url_template: "https://example.com/{version}/{arch}".into(),
            enabled: true,
            mutability: RepoMutability::Mutable,
            sync_policy: None,
        };
        assert_eq!(mut_repo.effective_sync_policy(), RepoSyncPolicy::Tracking);

        let rpm = InstalledPackage {
            name: "gcc".into(),
            epoch: Some("0".into()),
            version: "14.2.1".into(),
            release: Some("1.fc44".into()),
            arch: Some("x86_64".into()),
            checksum: Some("sha256:1234".into()),
            source: InstalledPackageSource::External,
        };
        assert_eq!(rpm.nevra(), "gcc-14.2.1-1.fc44.x86_64");

        let rpm_epoch = InstalledPackage {
            epoch: Some("2".into()),
            ..rpm
        };
        assert_eq!(rpm_epoch.nevra(), "gcc-2:14.2.1-1.fc44.x86_64");
    }
}
