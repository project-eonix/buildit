//! Container runtime backends (Docker/BuildKit and native Kubernetes Pods).

pub mod docker;
pub mod k8s;

use buildit_core::{ContainerRuntime, RuntimeConfig, RuntimeError, RuntimeKind};

pub use docker::DockerBuildKitRuntime;
pub use k8s::KubernetesPodRuntime;

/// Instantiate the configured `ContainerRuntime` backend from `RuntimeConfig`.
pub fn build_runtime(cfg: &RuntimeConfig) -> Result<Box<dyn ContainerRuntime>, RuntimeError> {
    match cfg.kind {
        RuntimeKind::Docker => Ok(Box::new(DockerBuildKitRuntime::from_config(&cfg.docker))),
        RuntimeKind::Kubernetes => Ok(Box::new(KubernetesPodRuntime::from_config(
            &cfg.kubernetes,
        ))),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use buildit_core::{BindMount, ContainerStep, RunOptions, SecretMount};

    use super::DockerBuildKitRuntime;

    #[test]
    fn docker_run_args_enforce_offline_network_and_mounts() {
        let opts = RunOptions {
            image: "registry.local:5000/buildit-env/fedora-44/x86_64:abc123".into(),
            step: ContainerStep {
                name: "stage2-build".into(),
                workdir: "/workspace/src".into(),
                user: Some("mockbuild".into()),
                user_uid: Some(1000),
                command: vec!["bash".into(), "-lc".into(), "rpmbuild -ba foo.spec".into()],
                env: BTreeMap::from([("SOURCE_DATE_EPOCH".into(), "1700000000".into())]),
                network_enabled: false,
            },
            mounts: vec![
                BindMount {
                    host_path: PathBuf::from("/tmp/src"),
                    container_path: "/workspace/src".into(),
                    read_only: true,
                },
                BindMount {
                    host_path: PathBuf::from("/tmp/out"),
                    container_path: "/workspace/out".into(),
                    read_only: false,
                },
            ],
            secret_mounts: vec![SecretMount {
                k8s_secret_name: "unused".into(),
                local_path: Some(PathBuf::from("/tmp/keys")),
                container_path: "/keys".into(),
            }],
            memory_limit_mb: Some(4096),
            cpus: Some(2.0),
            timeout_secs: 1800,
            platform: Some("linux/amd64".into()),
        };

        let args = DockerBuildKitRuntime::build_run_args(&opts, "buildit-test");
        assert!(args.windows(2).any(|w| w == ["--network", "none"]));
        assert!(args.windows(2).any(|w| w == ["--memory", "4096m"]));
        assert!(args.windows(2).any(|w| w == ["--user", "mockbuild"]));
        assert!(args.iter().any(|a| a == "/tmp/src:/workspace/src:ro"));
        assert!(args.iter().any(|a| a == "/tmp/out:/workspace/out:rw"));
        assert!(args.iter().any(|a| a == "/tmp/keys:/keys:ro"));

        let create_args = DockerBuildKitRuntime::build_create_args(&opts, "buildit-copy");
        assert_eq!(create_args[0], "create");
        assert!(create_args.windows(2).any(|w| w == ["--network", "none"]));
        assert!(!create_args.iter().any(|a| a == "-v"));
    }

    #[test]
    fn docker_copy_tar_assigns_owner_uid_to_writable_mounts_only() {
        let base = std::env::temp_dir().join(format!(
            "buildit-docker-copy-uid-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("demo.txt"), "hello").unwrap();

        let rw_tar =
            super::docker::pack_dir_for_copy(&base, "workspace/prepared", true, Some(1000))
                .unwrap();
        let mut rw_entries = Vec::new();
        for entry in tar::Archive::new(rw_tar.as_slice()).entries().unwrap() {
            let e = entry.unwrap();
            rw_entries.push((
                e.path().unwrap().to_string_lossy().into_owned(),
                e.header().uid().unwrap(),
                e.header().gid().unwrap(),
            ));
        }
        assert!(rw_entries.contains(&("workspace".into(), 0, 0)));
        assert!(rw_entries.contains(&("workspace/prepared".into(), 1000, 1000)));
        assert!(rw_entries.contains(&("workspace/prepared/demo.txt".into(), 1000, 1000)));

        let ro_tar =
            super::docker::pack_dir_for_copy(&base, "workspace/repo", false, Some(1000)).unwrap();
        for entry in tar::Archive::new(ro_tar.as_slice()).entries().unwrap() {
            let e = entry.unwrap();
            assert_eq!(e.header().uid().unwrap(), 0);
            assert_eq!(e.header().gid().unwrap(), 0);
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
