# Buildroot Dual-Stage Design and Image Caching

`buildit` adapts Mock's clean-room buildroot concept to containers, adding
content-addressed caching and cross-node reuse via an OCI Registry.

## 1. Buildroot Modes

### `repo-scratch` (Default - True Mock Mode)

Bootstraps a clean `FROM scratch` rootfs purely from pinned package
repositories, without relying on an upstream distro Docker image as the build
rootfs:

1. **Base Image**:
   - Uses a lightweight `bootstrap_image` strictly to provide host-side package
     manager binaries (Fedora: `dnf5 --installroot=/rootfs`; Alpine:
     `apk --root /rootfs --initdb`).
   - Installs `base_packages` into `/rootfs` from the configured repositories.
   - Copies `/rootfs` into `FROM scratch` and pushes to the OCI Registry under
     tag `base-<base_env_key>`.
2. **Stage 0 Dependency Extraction**:
   - Runs inside the base image with `--network=none` and unprivileged user
     `65534:65534` so distro tools like `rpmspec` are always available and
     malicious recipe macros cannot touch the host.
3. **Buildroot Image**:
   - Layers extracted `BuildRequires` / `makedepends` on top of the cached base
     image and pushes to the OCI Registry under tag `<env_key>`.
4. **Stage 2 Offline Build**:
   - Runs the build inside the buildroot image with `--network=none`, a
     non-privileged user (`mockbuild` or `builder`), read-only `/workspace/src`,
     and resource plus timeout limits.

### `base-image` (Optional Compatibility Mode)

Uses an existing base image pinned with an explicit `@sha256:` digest as the
base layer, then layers `BuildDeps` into the buildroot image. Mutable tags like
`:latest` are rejected by profile validation.

## 2. Repository Classification and Snapshots

`buildit` models three repository classes so buildroot caches stay both
deterministic and aware of upstream or internal updates:

1. **Immutable External Repositories** (`mutability: immutable`, e.g., Fedora
   `releases/{version}/Everything/{arch}/os/`):
   - Upstream does not delete packages after release.
   - Default `sync_policy: pinned`: metadata digest (`repomd.xml` or
     `APKINDEX.tar.gz` SHA-256) is captured once during bootstrap and stays
     fixed unless explicitly refreshed.
   - Packages absent from the base image can be layered into a buildroot at any
     time without rebuilding the base image or risking 404s.
2. **Mutable External Repositories** (`mutability: mutable`, e.g., Fedora
   `updates`, Alpine `main`/`community`):
   - Upstream continuously publishes updates and may prune older versions.
   - Supports two `sync_policy` modes:
     - `tracking` (default for mutable repos): `buildit-hub` periodically probes
       upstream `repomd.xml` / `APKINDEX.tar.gz` metadata digests and records a
       new `repo_snapshot_id` when metadata changes. **Probing is strictly
       lazy**: it records metadata snapshots only and never triggers automatic
       base image builds until a real build leases a task (or an operator calls
       `POST /api/v1/env-images/warm`).
     - `pinned`: only advances on explicit manual refresh via
       `POST /api/v1/repo-snapshots/refresh`.
3. **Internal Tag Repositories** (`internal`):
   - Packages built and signed by `buildit` and published under a target's
     `build_tag` and its `parent_tags` inheritance chain.
   - Every publish or tag promotion updates the tag's repo index digest and
     advances the full `repo_snapshot_id`.
   - During Stage 1 (`docker build` of the buildroot image), non-empty internal
     tag repos in the inheritance chain are injected with higher priority than
     external repos (using only the hub's **public** signing key, never private
     keys) so self-built packages can satisfy `BuildRequires` / `makedepends`
     and close the Chain Build loop. Stage 2 remains strictly offline
     (`--network=none`).

### Dual-Layer Snapshot Decoupling

- **`base_repo_snapshot_id`**: SHA-256 over enabled external repositories'
  `(name, url, mutability, metadata_sha256)`. Feeds `BaseEnvCacheSpec`
  (`base_env_key`). Mutable external updates invalidate the base image;
  internal tag publishes do **not** invalidate the base image.
- **`repo_snapshot_id`**: SHA-256 over `base_repo_snapshot_id` plus the
  ordered non-empty internal tag repository index digests in the target's
  `build_tag` inheritance chain. Feeds `EnvCacheSpec` (`env_key`) so internal
  tag updates rebuild only the lightweight buildroot layer.

## 3. Deterministic Cache Keys

All environment-affecting inputs are normalized, sorted, serialized to canonical
JSON, and hashed with SHA-256:

- `schema_version`
- `distro_id`, `distro_version`, and `arch`
- `driver_version`
- `buildroot_mode` (`repo-scratch` or `base-image`)
- `bootstrap_image` or pinned `base_image_digest`
- `base_repo_snapshot_id` (external repo metadata digest, for `base_env_key`)
- `repo_snapshot_id` (external + internal tag snapshot digest, for `env_key`)
- `sorted_base_packages` (for base `base_env_key`)
- `sorted_build_deps` (deduplicated and sorted, for buildroot `env_key`)
- `internal_repos` (ordered non-empty internal tag repos injected in Stage 1)
- `env_flags` (`BTreeMap` of build macros/flags)

## 4. Installed Package Inventory and Reproducibility

To guarantee full auditability and reverse impact lookup (analogous to Koji's
`buildroot_listing`), `buildit` distinguishes **declared** build dependencies
(`declared_build_deps` / `resolved_build_deps`) from **installed** packages
(`installed_packages`):

- After building a base or buildroot image, `buildit-worker` extracts every
  installed package inside the image (base packages, direct build deps, and all
  transitive dependencies):
  - **Fedora / RPM**: `rpm -qa --qf '%{NAME}\t%{EPOCHNUM}\t%{VERSION}\t%{RELEASE}\t%{ARCH}\t%{SHA256HEADER}\n' | sort`
  - **Alpine / APK**: parses `/lib/apk/db/installed` for `P` (name), `V`
    (version), `A` (arch), and `C` (checksum).
- Each entry is tagged with `source` (`internal` or `external`) and persisted
  to:
  - `env_images` (`installed_packages`) and `env_image_packages` (indexed
    relational table supporting reverse lookup by package name/version).
  - `BuildManifest` (`installed_packages`) and `buildit-manifest.json`.
  - SPDX 2.3 and CycloneDX 1.5 SBOMs (with exact versions and `purl`).
- **Cache hit optimization**: when an env image hits cache, the worker reuses
  the stored inventory for that `env_key` instead of re-scanning the container.
- **Reproducibility & mutable upstream 404 policy**:
  - Primary exact reproduction pulls the immutable OCI image
    `env_image_ref@oci_digest` (important formal builds can pin images against
    GC).
  - If an evicted image must be rebuilt against a mutable upstream repo that
    pruned an older package (HTTP 404), the build fails loudly with a prompt to
    refresh the snapshot rather than silently drifting.

## 5. Cache Lookup and GC

- **Buildroot Hit**: skip both base and buildroot builds; pull if needed and
  start Stage 2.
- **Buildroot Miss, Base Hit**: skip `repo-scratch` bootstrap; layer only delta
  deps (plus internal tag repos in Stage 1).
- **GC**: `env_images` tracks `hit_count`, `last_used_at`, `size_bytes`, and
  `pinned` so unpinned stale buildroot images can be pruned by LRU.
