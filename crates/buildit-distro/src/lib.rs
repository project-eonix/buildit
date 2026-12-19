//! Distribution drivers and declarative YAML profiles (Fedora 44, Alpine 3.24, custom).

pub mod alpine;
pub mod custom;
pub mod fedora;
pub mod loader;

use std::sync::Arc;

use buildit_core::{DistroDriver, DistroFamily};

pub use alpine::AlpineDriver;
pub use custom::CustomYamlDriver;
pub use fedora::FedoraDriver;
pub use loader::{load_profile_file, load_profiles_dir, parse_and_validate_profile, validate_profile};

pub fn driver_for_family(family: DistroFamily) -> Arc<dyn DistroDriver> {
    match family {
        DistroFamily::Rpm => Arc::new(FedoraDriver),
        DistroFamily::Apk => Arc::new(AlpineDriver),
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
    fn fedora_44_renders_repo_scratch_with_tuna_mirror() {
        let profile = load_profile_file(profiles_dir().join("fedora-44.yaml")).unwrap();
        let driver = driver_for_family(profile.family);
        let base = BaseEnvCacheSpec::from_profile(
            &profile,
            "x86_64",
            "snap-f44-001",
            driver.driver_version(),
        );
        let base_df = driver.render_base_dockerfile(&base, &profile).unwrap();
        assert!(base_df.contains("FROM scratch"));
        assert!(base_df.contains("dnf5 --installroot=/rootfs"));
        assert!(base_df.contains("mirrors.tuna.tsinghua.edu.cn/fedora/releases/44/Everything/x86_64/os/"));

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

        let ctx = BuildContext {
            build_id: "b1".into(),
            arch: "x86_64".into(),
            package_name: "samplepkg".into(),
            source_dir: "/tmp/src".into(),
            output_dir: "/tmp/out".into(),
            repo_snapshot_id: "snap-f44-001".into(),
        };
        assert!(!driver.build_package_plan(&ctx, &profile).network_enabled);
    }

    #[test]
    fn alpine_3_24_renders_repo_scratch_with_tuna_mirror() {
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
        assert!(base_df.contains("mirrors.tuna.tsinghua.edu.cn/alpine/v3.24/main"));
        let deps = driver.parse_dep_output("python3  iproute2\npython3\n");
        assert_eq!(deps, vec!["iproute2", "python3"]);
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
}
