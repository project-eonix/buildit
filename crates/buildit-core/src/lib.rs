//! Core domain types, traits, and deterministic cache hashing for buildit.

pub mod auth;
pub mod config;
pub mod driver;
pub mod env_key;
pub mod model;
pub mod runtime;

pub use auth::{AuthError, AuthProvider, Principal, Role};
pub use config::{
    ConfigError, DockerMountMode, DockerRuntimeConfig, HubFileConfig, KubernetesRuntimeConfig,
    OidcFileConfig, ProxyConfig, PvcAccessMode, RuntimeConfig, RuntimeKind, S3FileConfig,
    SignerFileConfig, WorkerCompileCacheConfig, WorkerFileConfig, WorkerLimitsConfig,
    default_worker_arch, expand_pod_template,
};
pub use driver::{
    BuildContext, ContainerStep, DistroDriver, DriverError, RenderedCommand, RepoIndexRequest,
    SignRequest,
};
pub use env_key::{
    BaseEnvCacheSpec, ENV_KEY_SCHEMA_VERSION, EnvCacheSpec, format_oci_ref, normalize_deps,
};
pub use model::{
    ArtifactRecord, BuildConfig, BuildManifest, BuildState, BuildrootConfig, BuildrootMode,
    CompileCacheConfig, CompileCacheMode, DistroFamily, DistroProfile, EnvImageRecord,
    EnvLayerKind, ExternalRepoDigest, InstalledPackage, InstalledPackageSource, InternalRepoDef,
    LogEntry, RepoBuilditManifest, RepoConfig, RepoMutability, RepoSnapshotRecord, RepoSyncPolicy,
    RepositoryDef, SignAlgo, SourceConfig, SourcePrepOverride, SourceType, TaskKind, TaskState,
};
pub use runtime::{
    BindMount, ContainerRuntime, ImageBuildSpec, RunOptions, RuntimeError, RuntimeLogLine,
    SecretMount,
};
