//! Container runtime adapters (Docker/BuildKit in Phase 1; Kubernetes Pod planned).

pub mod docker;
pub mod k8s;

pub use docker::DockerBuildKitRuntime;
pub use k8s::KubernetesPodRuntime;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use buildit_core::{BindMount, ContainerStep, RunOptions};

    use super::DockerBuildKitRuntime;

    #[test]
    fn run_args_enforce_network_none_and_limits() {
        let opts = RunOptions {
            image: "localhost:5000/buildit-env/alpine-3.24/x86_64:abc".into(),
            step: ContainerStep {
                name: "build-samplepkg".into(),
                command: vec!["sh".into(), "-c".into(), "abuild -r -K".into()],
                workdir: "/workspace/src".into(),
                user: Some("builder".into()),
                env: BTreeMap::from([("REPODEST".into(), "/workspace/out".into())]),
                network_enabled: false,
            },
            mounts: vec![BindMount {
                host_path: PathBuf::from("/tmp/src"),
                container_path: "/workspace/src".into(),
                read_only: true,
            }],
            memory_limit_mb: Some(2048),
            cpus: Some(2.0),
            timeout_secs: 600,
            platform: Some("linux/amd64".into()),
        };

        let args = DockerBuildKitRuntime::build_run_args(&opts, "buildit-test");
        assert!(args.windows(2).any(|w| w == ["--network", "none"]));
        assert!(args.windows(2).any(|w| w == ["--memory", "2048m"]));
        assert!(args.windows(2).any(|w| w == ["--platform", "linux/amd64"]));
        assert!(args.contains(&"/tmp/src:/workspace/src:ro".to_string()));
        assert!(args.contains(&"REPODEST=/workspace/out".to_string()));
    }
}
