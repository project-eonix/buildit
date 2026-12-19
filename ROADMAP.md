# buildit Roadmap

The project name is always lowercase **`buildit`**.

## Phases

### Phase 1 - P0 Core Loop (Completed & Verified)
- [x] Requirements alignment and architecture design
- [x] **Stage 1**: Documentation baseline (`README.md`, `ROADMAP.md`, `TODO.md`,
  `AGENTS.md`, `docs/`), Cargo workspace, SQLx migration,
  `docker/compose.dev.yaml`, dev key script, and Fedora 44 / Alpine 3.24 /
  custom YAML profiles
- [x] **Stage 2**: `buildit-core` and `buildit-distro` (deterministic
  `env_key` / `base_env_key`, `AuthProvider` / `DistroDriver` /
  `ContainerRuntime` traits, profile validation, Dockerfile rendering, tests)
- [x] **Stage 3**: `buildit-runtime`, `buildit-storage`, and `buildit-worker`
  (`repo-scratch` bootstrap, base/buildroot OCI Registry cache, artifact store,
  Stage 0 sandboxed dependency parsing, Stage 2 `--network=none` offline builds)
- [x] **Stage 4**: `buildit-hub` and `buildit-signer` (REST/SSE API, pluggable
  `AuthProvider` enforcement, PostgreSQL adapter, task lease queue,
  Git/upload/webhook intake, isolated signing with `createrepo_c` and
  `apk index`, tag promotion with real re-indexing)
- [x] **Stage 5**: `buildit-web` (clean white-theme React UI with SSE logs and
  artifact downloads) and `buildit-cli`
- [x] **Stage 6**: Real E2E verification with Tsinghua TUNA mirrors and
  a sample package across Alpine 3.24 and
  Fedora 44 (base/buildroot cache hits, offline builds, isolated RSA256/GPG
  signing, promotion re-indexing, strict HTTP package installs in clean
  containers)

### Phase 2 - Developer Velocity and Supply Chain (P1 - Completed & Verified)
- [x] **Full Persistence and Object Storage**: migrate remaining `buildit-hub`
  entities (`builds`, `tasks`, `env_images`, `tags`, `targets`, `webhooks`) to
  PostgreSQL with startup hydration and implement the MinIO/S3 `ArtifactStore`
  backend (`S3ArtifactStore` with SigV4)
- [x] **Production Deployment Packaging**: production Dockerfiles for
  `buildit-hub` and `buildit-worker`, production Docker Compose stack, and
  systemd service units
- [x] **Chain Build / DAG**: orchestrate ordered multi-package builds once
  upstream artifacts enter the build tag and advance unblocked DAG waves
- [x] **Side-Tag**: isolated side tags for large toolchain or dependency
  rebuilds before atomic merge back into mainline tags
- [x] **Reproducibility Verification**: double-build hash comparison with
  optional `diffoscope` diff reports
- [x] **SBOM and SLSA Provenance**: generate SPDX 2.3 / CycloneDX 1.5 SBOMs
  and SLSA v1.0 provenance attestations
- [x] **Webhook Status Write-back and Diagnostics**: report GitHub/GitLab/Gitea
  PR/commit checks, surface failure log tails, and diff deps against last good
  build
- [x] **Debuginfo and Source Archival**: classify and retain `debuginfo` /
  `debugsource` packages alongside SRPMs and source tarballs
- [x] **Cache Warming and Automatic GC**: base image pre-warming and
  reference-counted LRU eviction for unpinned base/buildroot images

### Phase 3 - Scale and Multi-Tenancy (P2 - Completed & Verified)
- [x] **Kubernetes Deployment and Pod Runtime**: Kubernetes deployment
  manifests and Helm chart for `buildit-hub` and `buildit-worker`, plus
  `KubernetesPodRuntime` with rootless BuildKit, Kata Containers, or gVisor
  and deny-all egress NetworkPolicy
- [x] **OIDC / SSO Auth Plugin**: plug `OidcAuthProvider` (HS256/RS256 JWT +
  RBAC claim mapping) and `TrustedHeaderAuthProvider` into `AuthProvider`
- [x] **Distributed Compile Cache (`sccache` / `ccache`)**: S3/MinIO-backed
  object cache with an explicit strict-vs-fast toggle while keeping Stage 2
  offline (`--network=none`)
- [x] **Mass Rebuild**: distribution-wide rebuild and wave orchestration with
  optional side-tag isolation
- [x] **Observability and Distribution**: Prometheus `/metrics` exposition,
  OpenTelemetry tracing correlation, CDN `Cache-Control`/`ETag` headers, and
  multi-region mirrors / mirrorlist endpoints
