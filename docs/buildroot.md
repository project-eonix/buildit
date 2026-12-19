# Buildroot Dual-Stage Design and Image Caching

`buildit` adapts Mock's clean-room buildroot concept to containers, adding
content-addressed caching and cross-node reuse via an OCI Registry.

## 1. Buildroot Modes

### `repo-scratch` (Default - True Mock Mode)

Bootstraps a clean `FROM scratch` rootfs purely from pinned package
repositories, without relying on an upstream distro Docker image as the build
rootfs:

1. **L2 Base Image**:
   - Uses a lightweight `bootstrap_image` strictly to provide host-side package
     manager binaries (Fedora: `dnf5 --installroot=/rootfs`; Alpine:
     `apk --root /rootfs --initdb`).
   - Installs `base_packages` into `/rootfs` from the configured repositories.
   - Copies `/rootfs` into `FROM scratch` and pushes to the OCI Registry under
     tag `base-<base_env_key>`.
2. **Stage 0 Dependency Extraction**:
   - Runs inside the L2 base image with `--network=none` and unprivileged user
     `65534:65534` so distro tools like `rpmspec` are always available and
     malicious recipe macros cannot touch the host.
3. **L1 Exact Environment Image**:
   - Layers extracted `BuildRequires` / `makedepends` on top of the cached L2
     base image and pushes to the OCI Registry under tag `<env_key>`.
4. **Stage 2 Offline Build**:
   - Runs the build inside the L1 image with `--network=none`, a non-privileged
     user (`mockbuild` or `builder`), read-only `/workspace/src`, and resource
     plus timeout limits.

### `base-image` (Optional Compatibility Mode)

Uses an existing base image pinned with an explicit `@sha256:` digest as L2,
then layers `BuildDeps` into L1. Mutable tags like `:latest` are rejected by
profile validation.

## 2. Deterministic Cache Keys

All environment-affecting inputs are normalized, sorted, serialized to canonical
JSON, and hashed with SHA-256:

- `schema_version`
- `distro_id`, `distro_version`, and `arch`
- `driver_version`
- `buildroot_mode` (`repo-scratch` or `base-image`)
- `bootstrap_image` or pinned `base_image_digest`
- `repo_snapshot_id` (locks repository metadata digest)
- `sorted_base_packages` (for L2 `base_env_key`)
- `sorted_build_deps` (deduplicated and sorted, for L1 `env_key`)
- `env_flags` (`BTreeMap` of build macros/flags)

## 3. Cache Lookup and GC

- **L1 Hit**: skip both L2 and L1 builds; pull if needed and start Stage 2.
- **L1 Miss, L2 Hit**: skip `repo-scratch` bootstrap; layer only delta deps.
- **GC**: `env_images` tracks `hit_count`, `last_used_at`, `size_bytes`, and
  `pinned` so unpinned stale L1 images can be pruned by LRU.
