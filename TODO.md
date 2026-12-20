# buildit TODO

Phases 1 (P0), 2 (P1), and 3 (P2) are complete and verified end-to-end.

## Completed (Phase 1 - P0)
- [x] Stage 1: docs, Cargo workspace, schema, dev compose stack, profiles
- [x] Stage 2: `buildit-core` and `buildit-distro`
- [x] Stage 3: `buildit-runtime`, `buildit-storage`, and `buildit-worker`
- [x] Stage 4: `buildit-hub` and `buildit-signer`
- [x] Stage 5: `buildit-web` (white-theme UI) and `buildit-cli`
- [x] Stage 6: real E2E verification for Alpine 3.24 and Fedora 44 with
  a sample package and TUNA mirrors
- [x] Remove silent `url=""` rewrite and restore `abuild validate`
- [x] Add first-class `packages` and `tag_packages` allowlist/ownership model
- [x] Validate upstream `APKBUILD` metadata strictly without silent rewrites

## Completed (Phase 2 - P1 & Phase 3 - P2)
- [x] Move all `buildit-hub` entities (`builds`, `tasks`, `env_images`, `tags`,
  `targets`, `webhooks`, `chains`, `mass_rebuilds`, `repro_reports`, `mirrors`)
  to PostgreSQL with automatic migrations and startup hydration
- [x] Report real OCI image sizes from `buildit-worker`
  (`docker image inspect --format '{{.Size}}'`) instead of `0 B` in Env Cache
- [x] Implement Chain Build / DAG orchestration, Side-Tag atomic merge, and
  Mass Rebuild wave orchestration
- [x] Implement `OidcAuthProvider` and `TrustedHeaderAuthProvider` on top of
  the existing `AuthProvider` trait
- [x] Add real MinIO/S3 `S3ArtifactStore` backend with AWS SigV4
- [x] Add SPDX 2.3 / CycloneDX 1.5 SBOMs, SLSA v1.0 provenance, debuginfo and
  source archival, and double-build reproducibility verification (`diffoscope`)
- [x] Add GitHub/GitLab/Gitea commit status write-back, build diagnostics
  (failure log tail + dep diff), base image pre-warming, and reference-counted
  LRU cache GC
- [x] Add distributed compile cache (`sccache` / `ccache`) with strict-vs-fast
  toggle, Prometheus `/metrics`, OpenTelemetry correlation, and multi-region
  mirrors / CDN headers
- [x] Add production Dockerfiles (`hub-Dockerfile`, `worker-Dockerfile`),
  `compose.prod.yaml`, systemd service units, Kubernetes manifests, Helm chart,
  and `KubernetesPodRuntime` (rootless BuildKit / Kata / gVisor)

## Completed (Phase 4 - Repo Snapshots & Installed Package Inventory)
- [x] Phase 4.1 (`buildit-core`, `profiles/`): add `RepoMutability`
  (`immutable`/`mutable`), `RepoSyncPolicy` (`pinned`/`tracking`),
  `InstalledPackage`, `RepoSnapshot`, and dual-layer snapshot cache keys
- [x] Phase 4.2 (`buildit-hub`): implement `env_repo_snapshots` and
  `env_image_packages` tables, lazy external repo metadata prober
  (`repomd.xml` / `APKINDEX.tar.gz`), manual refresh API, and reverse
  impacted-builds lookup API
- [x] Phase 4.3 (`buildit-distro`, `buildit-worker`): inject non-empty internal
  tag inheritance chain repos in Stage 1 (higher priority than external repos,
  public keys only) and extract full `installed_packages` inventory for base
  and buildroot images
- [x] Phase 4.4 (`buildit-hub`, tests): wire Chain Build / tag publish
  snapshots, upgrade SPDX/CycloneDX SBOMs to emit exact `installed_packages`,
  and verify end-to-end against PostgreSQL, TUNA mirrors, and OCI registry
