# buildit TODO

Phase 1 (P0 core loop) is complete and verified end-to-end. This file tracks
completed baseline stages and upcoming Phase 2 work.

## Completed (Phase 1)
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

## Next Stage (Phase 2)
- [ ] Move all `buildit-hub` entities (`builds`, `tasks`, `env_images`, `tags`,
  `targets`, `webhooks`) to PostgreSQL (currently `workers`, `audit_logs`,
  `distro_profiles`, and `packages` persist to Postgres)
- [ ] Report real OCI image sizes from `buildit-worker`
  (`docker image inspect --format '{{.Size}}'`) instead of `0 B` in Env Cache
- [ ] Implement Chain Build / DAG orchestration and Side-Tag workflows
- [ ] Implement `OidcAuthProvider` on top of the existing `AuthProvider` trait
- [ ] Add real MinIO/S3 `ArtifactStore` backend (currently `LocalArtifactStore`)
- [ ] Add production Dockerfiles for `buildit-hub` and `buildit-worker`,
  production Docker Compose stack, systemd service units, and Kubernetes
  deployment manifests / Helm chart
