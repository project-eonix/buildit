# buildit Architecture

## 1. Component Boundaries

`buildit` separates the control plane from the execution plane:

- **`buildit-hub` (Control Plane)**:
  - Serves the REST API, SSE live log streams, Git webhook receivers, artifact
    downloads, and repository HTTP endpoints (`/repo/{distro}/{tag}/...`).
  - Loads declarative distribution profiles from `profiles_dir` and persists
    tags, targets, packages, builds, snapshots, and audit trails in PostgreSQL.
    It embeds zero hardcoded distro or package seed data.
  - Authenticates protected routes through the `AuthProvider` trait (API token,
    OIDC/JWT, and reverse-proxy SSO providers).
- **`buildit-worker` (Execution Plane)**:
  - Runs on native architecture nodes (`x86_64`, `aarch64`), registers its arch
    and concurrency, and sends periodic heartbeats.
  - Leases tasks matching its `arch`, clones pinned Git refs, ensures the
    `FROM scratch` base image, runs optional Stage 0 source prep and dependency
    extraction inside an offline sandbox container (`--network=none`), builds
    or reuses cached buildroot images in the OCI Registry, executes Stage 2
    builds offline (`--network=none`), collects artifacts matching
    `profile.build.artifact_globs`, and uploads them with SHA-256 verification.
  - **Never holds release signing private keys.**
- **`buildit-signer` (Isolated Signing and Indexing)**:
  - Executes inside an offline (`--network=none`) container with release keys
    mounted read-only. Dynamically discovers public keys without hardcoding key
    filenames.
  - For APK repositories: strips ephemeral build-time `.SIGN.*` gzip members
    via pure-Rust `split_apk_for_resign`, signs only `control.tar.gz` with
    `abuild-sign -t RSA256`, reassembles `.apk`, populates `<arch>/` and
    `noarch/`, runs strict `apk index` (no `--allow-untrusted`), and signs
    `APKINDEX.tar.gz`.
  - For RPM repositories: signs packages with `rpmsign` using the GPG
    fingerprint from isolated `GNUPGHOME` and executes `profile.repo.index_cmd`.
  - For custom repositories: executes `profile.repo.index_cmd` inside the
    configured image and digests the generated index.
- **`buildit-web` (Console)**:
  - Clean, pure-white React + TypeScript management console.
- **`buildit-cli`**:
  - Command-line client for operators, developers, and CI pipelines.

## 2. Security Isolation Rules

1. **Sandboxed Stage 0 prep and parsing**: RPM `.spec` `%()` macros, Alpine
   `APKBUILD` files, and repository prep commands can execute arbitrary shell
   code. Stage 0 runs in an unprivileged `--network=none` container, never on
   the hub or worker host.
2. **Offline Stage 2 builds**: package builds enforce `--network=none` so they
   cannot fetch unlocked dependencies from the internet.
3. **Isolated signing keys**: `signing_keys` stores only public keys,
   fingerprints, and opaque `key_ref` identifiers. Private keys never appear in
   workers, databases, APIs, logs, or UI.
4. **No static dev credential fallbacks**: `auth_required: true` refuses to
   start without an explicit token or OIDC/SSO provider; enabling S3 refuses to
   start without `BUILDIT_S3_ACCESS_KEY` and `BUILDIT_S3_SECRET_KEY`.
5. **Immutable formal NVRs**: once a formal build (`is_scratch = false`)
   succeeds, `(distro_profile_id, nvr)` cannot be overwritten. PR/test builds
   use `is_scratch = true`.
6. **Webhook verification**: verifies GitHub (`X-Hub-Signature-256`), Gitea
   (`X-Gitea-Signature`), and GitLab (`X-Gitlab-Token`) using constant-time
   comparisons, with configurable self-hosted VCS API endpoints.

## 3. Pluggable Auth (`AuthProvider`)

```rust
#[async_trait]
pub trait AuthProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn authenticate(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<Principal>, AuthError>;
}
```

`buildit-hub` executes an ordered `AuthChain` of `Vec<Arc<dyn AuthProvider>>`:
- `ApiTokenAuthProvider` (`Authorization: Bearer bi_...`, SHA-256 hashed)
- `OidcAuthProvider` (JWT/JWKS verification with configurable role claims)
- `ProxySsoAuthProvider` (configurable user and groups headers)

## 4. Package / Tag / Target / Promote Model

Following Koji conventions:
- `packages` tracks name, upstream Git URL, default ref, description, owner,
  and optional per-distro/family `source_prep` overrides. `tag_packages`
  (like `koji add-pkg`) controls per-tag allowlisting and `blocked` state.
- `tags` and `tag_inheritances` encode directed inheritance (for example,
  `upstream-snapshot` -> `stable` -> `build`, `override` -> `build`).
- `targets` bind `(build_tag_id, dest_tag_id, enabled_arches)`.
- Formal builds enter `dest_tag` (e.g., `<distro>-candidate`). Promoting to
  `<distro>-stable` copies signed artifacts and regenerates the repository
  index.
- Upstream recipes are never silently rewritten (for example, a missing `url`
  in `APKBUILD` fails loudly in `abuild validate`).

## 5. Unified Container Runtime and Configuration

All containerized execution across `buildit-worker` (Stage 0 prep/dep
extraction, Stage 1 image builds, Stage 2 offline package builds) and
`buildit-hub` (`buildit-signer`) runs through the `ContainerRuntime` trait,
configured via YAML (`--config` / `BUILDIT_CONFIG`) while sensitive credentials
remain strictly in environment variables:

- **Bare-metal (`runtime.kind: docker`, `mount_mode: auto -> bind`)**: invokes
  the local Docker daemon with zero-copy `-v` bind mounts.
- **Docker deployment (`runtime.kind: docker`, `mount_mode: auto -> copy`)**:
  detects `/.dockerenv` and uses `docker create` + `docker cp` + `docker start`
  so DooD containers sharing `/var/run/docker.sock` need no host path mapping.
- **Kubernetes (`runtime.kind: kubernetes`)**: zero DinD and zero privileged
  containers. Uses `kube-rs` to spawn isolated offline Pods (deny-all
  `NetworkPolicy`, non-root `securityContext`, optional `runtimeClassName`)
  with PVC `subPath` mounts (StatefulSet RWO with node affinity or RWX) and a
  rootless `moby/buildkit:rootless` service for Stage 1 OCI builds. Signing
  private key Secrets mount exclusively into ephemeral offline Signer Pods.

## 6. Stateless `data_dir` in S3 Mode

When `s3` object storage is configured on `buildit-hub`, PostgreSQL and the
S3 bucket are the authoritative sources of state:

- Internal repository snapshot discovery (`discover_internal_repos`) reads
  repository index metadata through `ArtifactStore` rather than scanning local
  `data_dir`.
- Publish, promote, and side-tag merge operations acquire a per-`(distro, tag)`
  in-process lock, pull existing `repo/<distro>/<tag>/` objects from S3 into a
  temporary directory under `data_dir/tmp/`, run signing and indexing there,
  sync updated files back to S3 (skipping `.buildit-*` scratch dirs and
  symlinks, uploading index manifests last), and remove the temporary directory
  on exit. The Hub currently assumes a single replica because the per-tag lock
  is in-process.
- Build artifacts fetched from S3 for signing are staged under
  `data_dir/tmp/` and cleaned up automatically when the operation finishes or
  fails; Hub startup also sweeps stale `repo-*` and `stage-*` directories under
  `data_dir/tmp/` left by an unclean shutdown.
- In Docker mode, `data_dir` is disposable across Hub restarts. In Kubernetes
  mode, `work_pvc` (defaulting `work_dir` to `data_dir`) remains purely as
  per-task ephemeral staging shared between the Hub and signer Pods.
