//! Generic distribution family drivers (RPM, APK, custom YAML) and profile loader.

pub mod alpine;
pub mod custom;
pub mod fedora;
pub mod loader;

use std::sync::Arc;

use buildit_core::{DistroDriver, DistroFamily};

pub use alpine::{AlpineDriver, ApkDriver};
pub use custom::CustomYamlDriver;
pub use fedora::{FedoraDriver, RpmDriver};
pub use loader::{load_profile_file, load_profiles_dir, parse_and_validate_profile, validate_profile};

pub fn driver_for_family(family: DistroFamily) -> Arc<dyn DistroDriver> {
    match family {
        DistroFamily::Rpm => Arc::new(RpmDriver),
        DistroFamily::Apk => Arc::new(ApkDriver),
        DistroFamily::Custom => Arc::new(CustomYamlDriver),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use buildit_core::{BaseEnvCacheSpec, BuildContext, EnvCacheSpec};

    use super::*;

    fn profiles_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("profiles")
    }

    #[test]
    fn bundled_profiles_load_and_validate() {
        let profiles = load_profiles_dir(profiles_dir()).expect("bundled profiles must be valid");
        let keys: Vec<String> = profiles.iter().map(|p| p.profile_key()).collect();
        assert!(keys.contains(&"fedora-44".to_string()));
        assert!(keys.contains(&"alpine-3.24".to_string()));
        assert!(keys.contains(&"myos-1.0".to_string()));
    }

    #[test]
    fn rpm_driver_respects_package_manager_and_renders_repo_scratch() {
        let mut profile = load_profile_file(profiles_dir().join("fedora-44.yaml")).unwrap();
        profile.buildroot.package_manager = Some("dnf5".into());
        let driver = driver_for_family(profile.family);
        let base = BaseEnvCacheSpec::from_profile(
            &profile,
            "x86_64",
            "snap-rpm-001",
            driver.driver_version(),
        );
        let base_df = driver.render_base_dockerfile(&base, &profile).unwrap();
        assert!(base_df.contains("FROM scratch"));
        assert!(base_df.contains("dnf5 --installroot=/rootfs"));

        let env = EnvCacheSpec::from_base_and_deps(
            &base,
            &["python3".into(), "iproute".into()],
            BTreeMap::new(),
        );
        let buildroot_df = driver
            .render_buildroot_dockerfile("localhost:5000/buildit-env/fedora-44/x86_64:base-abc", &env, &profile)
            .unwrap();
        assert!(buildroot_df.contains("dnf5 --setopt=install_weak_deps=False"));
        assert!(buildroot_df.contains("'python3'"));

        // Switching package_manager to `dnf` renders `dnf` (e.g. RHEL/Rocky/Alma).
        profile.buildroot.package_manager = Some("dnf".into());
        let base_dnf = BaseEnvCacheSpec::from_profile(
            &profile,
            "x86_64",
            "snap-rpm-001",
            driver.driver_version(),
        );
        assert_ne!(base.compute_key(), base_dnf.compute_key());
        let base_df_dnf = driver.render_base_dockerfile(&base_dnf, &profile).unwrap();
        assert!(base_df_dnf.contains("dnf --installroot=/rootfs"));
        assert!(!base_df_dnf.contains("dnf5 --installroot=/rootfs"));

        let ctx = BuildContext {
            build_id: "b1".into(),
            arch: "x86_64".into(),
            package_name: "sample-pkg".into(),
            source_dir: "/tmp/src".into(),
            output_dir: "/tmp/out".into(),
            repo_snapshot_id: "snap-rpm-001".into(),
        };
        assert!(!driver.build_package_plan(&ctx, &profile).network_enabled);
    }

    #[test]
    fn apk_driver_renders_repo_scratch_and_parses_deps() {
        let profile = load_profile_file(profiles_dir().join("alpine-3.24.yaml")).unwrap();
        let driver = driver_for_family(profile.family);
        let base = BaseEnvCacheSpec::from_profile(
            &profile,
            "aarch64",
            "snap-alp-001",
            driver.driver_version(),
        );
        let base_df = driver.render_base_dockerfile(&base, &profile).unwrap();
        assert!(base_df.contains("FROM scratch"));
        assert!(base_df.contains("apk --root /rootfs --initdb"));
        let deps = driver.parse_dep_output("python3  iproute2\npython3\n");
        assert_eq!(deps, vec!["iproute2", "python3"]);
    }

    #[test]
    fn custom_driver_renders_declarative_install_deps_cmd() {
        let mut profile = load_profile_file(profiles_dir().join("example-custom.yaml")).unwrap();
        profile.buildroot.install_deps_cmd = Some("my-pkg install -y {deps}".into());
        let driver = driver_for_family(profile.family);
        let base = BaseEnvCacheSpec::from_profile(&profile, "x86_64", "snap-c1", driver.driver_version());
        let base_df = driver.render_base_dockerfile(&base, &profile).unwrap();
        assert!(base_df.contains("RUN my-pkg install -y 'build-base'"));

        let env = EnvCacheSpec::from_base_and_deps(&base, &["gcc".into(), "make".into()], BTreeMap::new());
        let br_df = driver.render_buildroot_dockerfile("reg/base:1", &env, &profile).unwrap();
        assert!(br_df.contains("RUN my-pkg install -y 'gcc' 'make'"));
    }

    #[test]
    fn base_image_mode_rejects_unpinned_tag() {
        let raw = r#"
id: bad
version: "1"
family: rpm
display_name: Bad
arches: [x86_64]
buildroot:
  mode: base-image
  base_image_digests:
    x86_64: "quay.io/fedora/fedora:44"
repositories:
  - name: main
    url_template: "https://example.com/{arch}"
source:
  recipe_file: "*.spec"
  dep_extract_cmd: "true"
build:
  user: mockbuild
  cmd: "true"
repo:
  index_cmd: "true"
  sign_algo: none
"#;
        assert!(parse_and_validate_profile(raw).is_err());
    }

    #[test]
    fn stage1_injects_internal_repos_with_higher_priority_and_parses_installed_packages() {
        use buildit_core::{BaseEnvCacheSpec, EnvCacheSpec, InternalRepoDef};
        use std::collections::BTreeMap;

        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles");
        let profiles = load_profiles_dir(&dir).unwrap();

        let fedora = profiles.iter().find(|p| p.id == "fedora").unwrap();
        let f_driver = driver_for_family(fedora.family);
        let f_base = BaseEnvCacheSpec::from_profile(fedora, "x86_64", "base-snap-1", "1");
        let f_env = EnvCacheSpec::from_base_deps_and_repos(
            &f_base,
            "snap-1",
            &["libfoo-devel".into()],
            vec![InternalRepoDef {
                tag: "f44-build".into(),
                url: "http://host.docker.internal:8080/repo/fedora-44/f44-build".into(),
                index_digest: "sha256:abcd".into(),
                public_key_url: Some("http://host.docker.internal:8080/keys/dev-gpg-rpm.pub".into()),
                priority: 10,
            }],
            BTreeMap::new(),
        );
        let f_df = f_driver
            .render_buildroot_dockerfile("reg/base:1", &f_env, fedora)
            .unwrap();
        assert!(f_df.contains("buildit-internal.repo"));
        assert!(f_df.contains("priority=10"));
        assert!(f_df.contains("RPM-GPG-KEY-buildit"));

        let rpm_pkgs = f_driver.parse_installed_packages(
            "zlib\t0\t1.3.1\t2.fc44\tx86_64\tabcd1234\ngcc\t0\t14.2.1\t1.fc44\tx86_64\tdeadbeef\n",
        );
        assert_eq!(rpm_pkgs.len(), 2);
        assert_eq!(rpm_pkgs[0].name, "gcc");
        assert_eq!(rpm_pkgs[0].nevra(), "gcc-14.2.1-1.fc44.x86_64");
        assert_eq!(rpm_pkgs[1].checksum.as_deref(), Some("sha256:abcd1234"));

        let alpine = profiles.iter().find(|p| p.id == "alpine").unwrap();
        let a_driver = driver_for_family(alpine.family);
        let a_base = BaseEnvCacheSpec::from_profile(alpine, "aarch64", "base-snap-2", "1");
        let a_env = EnvCacheSpec::from_base_deps_and_repos(
            &a_base,
            "snap-2",
            &["libbar-dev".into()],
            vec![InternalRepoDef {
                tag: "alpine-3.24-build".into(),
                url: "http://hub.example.internal:8080/repo/alpine-3.24/alpine-3.24-build".into(),
                index_digest: "sha256:ef01".into(),
                public_key_url: Some("http://hub.example.internal:8080/keys/org-release.pub".into()),
                priority: 10,
            }],
            BTreeMap::new(),
        );
        let a_df = a_driver
            .render_buildroot_dockerfile("reg/base:2", &a_env, alpine)
            .unwrap();
        assert!(a_df.contains("org-release.rsa.pub"));
        assert!(a_df.contains("/etc/apk/repositories"));

        let apk_pkgs = a_driver.parse_installed_packages(
            "C:Q1abc==\nP:musl\nV:1.2.5-r9\nA:aarch64\n\nC:Q1def==\nP:busybox\nV:1.37.0-r4\nA:aarch64\n",
        );
        assert_eq!(apk_pkgs.len(), 2);
        assert_eq!(apk_pkgs[0].name, "busybox");
        assert_eq!(apk_pkgs[0].version, "1.37.0");
        assert_eq!(apk_pkgs[0].release.as_deref(), Some("r4"));
        assert_eq!(apk_pkgs[1].name, "musl");
        assert_eq!(apk_pkgs[1].checksum.as_deref(), Some("Q1abc=="));
    }
}
