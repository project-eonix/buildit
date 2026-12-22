# buildit API Reference

All management routes are prefixed with `/api/v1`. Protected routes authenticate
through `AuthProvider` (`Authorization: Bearer <token>` for API tokens or OIDC
JWTs, configured SSO proxy headers, or `HttpOnly` `buildit_session` browser
cookies) when `auth_required` is enabled.

## Health, Metrics, and Auth
- `GET /healthz` - Service, PostgreSQL, and worker-mode status
- `GET /metrics` - Prometheus text exposition metrics
- `GET /api/v1/auth/status` - Public auth status (`auth_required`, enabled
  `methods`, current `principal` or `null`, and `session_ttl_secs`)
- `POST /api/v1/auth/login` - Exchange an API token or OIDC JWT for an
  `HttpOnly; SameSite=Lax` (`Secure` on HTTPS) `buildit_session` cookie
- `POST /api/v1/auth/logout` - Revoke and clear the active `buildit_session`
  cookie
- `GET /api/v1/auth/me` - Current authenticated `Principal`
- `GET / POST /api/v1/auth/tokens` - List or create persisted API tokens (admin;
  raw token returned once on creation)
- `DELETE /api/v1/auth/tokens/{id}` - Revoke a non-bootstrap API token and
  cascade-revoke web sessions minted from it (admin)

## Distributions, Tags, Side-Tags, Targets, and Packages
- `GET / POST /api/v1/distros/profiles` - List or import YAML distro profiles
- `GET / POST /api/v1/tags` - List or create tags with inheritance metadata
- `GET / POST /api/v1/tags/{tag}/packages` - Koji-style tag allowlist
  (`add-pkg`, including `blocked` flag)
- `GET /api/v1/tags/{tag}/repo` - Structured listing of published packages and
  metadata files in `{tag}`'s repository with direct download URLs (optional
  `arch`, `kind`, `package`, `search` filters)
- `GET /api/v1/repos` - List published package repositories across active tags
  (optional `distro`, `tag`, `arch`, `kind`, `package`, `search`,
  `include_archived` filters)
- `POST /api/v1/tags/{tag}/promote` - Copy signed artifacts to `{tag}` and
  re-run the isolated repository indexer
- `GET / POST /api/v1/side-tags` - List or create isolated side-tags
- `POST /api/v1/side-tags/{name}/merge` - Atomically merge side-tag builds into
  their base tag and re-index once
- `DELETE /api/v1/side-tags/{name}` - Archive an unmerged side-tag
- `GET / POST /api/v1/targets` - List or create build targets
- `GET / POST /api/v1/packages` - List or register first-class packages
- `GET /api/v1/packages/{name}` - Package detail, tag bindings, and history
- `GET /api/v1/packages/{name}/impacted-builds` - Reverse lookup of historical
  builds whose base or buildroot installed `{name}` (optional `version`,
  `release`, `arch`, `distro` filters)

## Builds, Supply Chain, Reproducibility, and Diagnostics
- `GET /api/v1/builds` - Filter builds (`distro`, `target`, `tag`, `package`,
  `arch`, `state`, `scratch`)
- `POST /api/v1/builds` - Queue a Git-backed build (supports
  `compile_cache_mode: "strict" | "fast"`)
- `POST /api/v1/builds/upload` - Upload `.src.rpm` or `APKBUILD` tarball
- `GET /api/v1/builds/{id}` - Build details, manifest, artifacts, Dockerfiles
- `POST /api/v1/builds/{id}/cancel` - Cancel a queued/active build
- `POST /api/v1/builds/{id}/rebuild` - Trigger a scratch rebuild
- `GET /api/v1/builds/{id}/logs` - Fetch stored build log lines
- `GET /api/v1/builds/{id}/logs/stream` - Stream logs via SSE
- `GET /api/v1/builds/{id}/sbom?format=spdx|cyclonedx` - Generate SPDX 2.3 or
  CycloneDX 1.5 SBOM JSON
- `GET /api/v1/builds/{id}/provenance` - Generate SLSA v1.0 provenance JSON
- `POST /api/v1/builds/{id}/verify-repro` - Compare with another build or
  schedule a double-build reproducibility check (`diffoscope` if installed)
- `GET /api/v1/builds/{id}/reproducibility` - List reproducibility reports
- `GET /api/v1/builds/{id}/diagnostics` - Failure log tail, heuristics, and
  dependency diff vs last succeeded build
- `GET /artifacts/{build_id}/{filename}` - Download artifact (immutable CDN
  `Cache-Control` and `ETag`)

## Chain Builds (DAG) and Mass Rebuilds
- `GET / POST /api/v1/chains` - List or submit multi-package DAG chain builds
- `GET /api/v1/chains/{id}` - Inspect DAG node states
- `POST /api/v1/chains/{id}/cancel` - Cancel a running chain build
- `GET / POST /api/v1/mass-rebuilds` - List or launch wave-based mass rebuilds
- `GET /api/v1/mass-rebuilds/{id}` - Inspect mass rebuild wave progress
- `POST /api/v1/mass-rebuilds/{id}/cancel` - Cancel a running mass rebuild

## Env Image Cache and Repository Snapshots
- `GET /api/v1/repo-snapshots` - List recorded external/internal repo snapshots
  (`distro`, `arch`, `tag` filters)
- `POST /api/v1/repo-snapshots/refresh` - Probe external repo metadata
  (`repomd.xml` / `APKINDEX.tar.gz`) and record a new snapshot without
  triggering eager base image builds
- `GET /api/v1/env-images` - List cached base and buildroot images with sizes
  and installed package counts
- `GET /api/v1/env-images/{env_key}/packages` - List exact installed packages
  (NEVRA / APK version, checksum, source) recorded for an env image
- `POST /api/v1/env-images/{env_key}/pin` - Pin or unpin an image
- `POST /api/v1/env-images/warm` - Pre-warm base images for active profiles
- `POST /api/v1/env-images/gc` - Preview (`dry_run`) or run reference-counted
  LRU GC (`max_age_hours`, `max_total_bytes`)

## Workers and Task Lease Protocol
- `GET /api/v1/workers` - List registered worker nodes
- `POST /api/v1/workers/register` - Register worker arch, runtime, concurrency
- `POST /api/v1/workers/{id}/heartbeat` - Update worker heartbeat
- `POST /api/v1/workers/{id}/lease` - Lease a queued task matching `arch`
  (returns `204` if none available; reclaims expired leases)
- `POST /api/v1/tasks/{id}/logs` - Append live log lines for SSE streaming
- `POST /api/v1/tasks/{id}/artifacts` - Upload artifact (`pkg`/`debug`/`src`)
  with SHA-256 check
- `POST /api/v1/tasks/{id}/complete` - Save manifest, SBOM/SLSA, and run signer
- `POST /api/v1/tasks/{id}/fail` - Mark task failed and trigger status write-back

## Keys, Audit, Webhooks, Mirrors, and Repositories
- `GET /api/v1/keys` - List public key metadata only (never private keys)
- `GET /keys/{key_file}` - Export public key (`.pub` suffix accepted)
- `GET /api/v1/audit` - List audit log entries
- `GET / POST /api/v1/webhooks` - List or create webhook rules (protected by
  `AuthProvider`; secrets redacted, returns `has_status_token` and
  `callback_path`; supports optional `package_name`, `api_base_url`,
  `status_token`, `scratch_on_pr`, and `scratch_on_push`)
- `PATCH / DELETE /api/v1/webhooks/{id}` - Update, enable/disable, rotate
  secrets, clear `status_token`, or delete a webhook rule (protected)
- `POST /api/v1/webhooks/{provider}/{id}` - GitHub/GitLab/Gitea webhook
  receiver (signature/token verified; filters `ping`, deleted refs, PR/MR
  actions, and comma-separated `branch_pattern` globs; records `source_commit`
  at enqueue time, emits `pending`/terminal/canceled commit status write-backs
  linking to `/#/builds/{id}`, and resolves exact NVR from built artifacts)
- `GET / POST /api/v1/mirrors` - List or register multi-region mirrors / CDN
- `DELETE /api/v1/mirrors/{id}` - Remove a mirror
- `POST /api/v1/mirrors/{id}/sync` - Trigger mirror sync
- `GET /repo/`, `GET /repo/{distro}/`, `GET /repo/{distro}/{tag}/` - Directory
  listing for published repositories (HTML for browsers, plain text otherwise;
  returns `404` for unknown paths)
- `GET /repo/{distro}/{tag}/mirrorlist` - Plain-text mirrorlist for dnf/apk
- `GET /repo/{distro}/{tag}/{*path}` - Serve signed packages, repo indexes
  (with CDN `Cache-Control` and `ETag`), and subdirectory listings; returns
  `404` when missing
