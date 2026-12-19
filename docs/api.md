# buildit API Reference

All management routes are prefixed with `/api/v1`. Protected routes authenticate
through `AuthProvider` (`Authorization: Bearer <token>`) when
`BUILDIT_AUTH_REQUIRED=1`.

## Health and Auth
- `GET /healthz` - Service, PostgreSQL, and worker-mode status
- `GET /api/v1/auth/me` - Current authenticated `Principal`
- `GET / POST /api/v1/auth/tokens` - List or create API tokens (admin)
- `DELETE /api/v1/auth/tokens/{id}` - Revoke an API token (admin)

## Distributions, Tags, Targets, and Packages
- `GET / POST /api/v1/distros/profiles` - List or import YAML distro profiles
- `GET / POST /api/v1/tags` - List or create tags with inheritance metadata
- `GET / POST /api/v1/tags/{tag}/packages` - Koji-style tag allowlist
  (`add-pkg`, including `blocked` flag)
- `POST /api/v1/tags/{tag}/promote` - Copy signed artifacts to `{tag}` and
  re-run the isolated repository indexer
- `GET / POST /api/v1/targets` - List or create build targets
- `GET / POST /api/v1/packages` - List or register first-class packages
- `GET /api/v1/packages/{name}` - Package detail, tag bindings, and history

## Builds, Artifacts, and Logs
- `GET /api/v1/builds` - Filter builds (`distro`, `target`, `arch`, `state`,
  `scratch`)
- `POST /api/v1/builds` - Queue a Git-backed build
- `POST /api/v1/builds/upload` - Upload `.src.rpm` or `APKBUILD` tarball
- `GET /api/v1/builds/{id}` - Build details, manifest, artifacts, Dockerfiles
- `POST /api/v1/builds/{id}/cancel` - Cancel a queued/active build
- `POST /api/v1/builds/{id}/rebuild` - Trigger a scratch rebuild
- `GET /api/v1/builds/{id}/logs` - Fetch stored build log lines
- `GET /api/v1/builds/{id}/logs/stream` - Stream logs via SSE
- `GET /artifacts/{build_id}/{filename}` - Download a built package artifact

## Env Image Cache
- `GET /api/v1/env-images` - List cached L1 and L2 buildroot images
- `POST /api/v1/env-images/{env_key}/pin` - Pin or unpin an image
- `POST /api/v1/env-images/gc` - Preview (`dry_run`) or run LRU GC

## Workers and Task Lease Protocol
- `GET /api/v1/workers` - List registered worker nodes
- `POST /api/v1/workers/register` - Register worker arch and concurrency
- `POST /api/v1/workers/{id}/heartbeat` - Update worker heartbeat
- `POST /api/v1/workers/{id}/lease` - Lease a queued task matching `arch`
  (returns `204` if none available; reclaims expired leases)
- `POST /api/v1/tasks/{id}/logs` - Append live log lines for SSE streaming
- `POST /api/v1/tasks/{id}/artifacts` - Upload artifact with SHA-256 check
- `POST /api/v1/tasks/{id}/complete` - Save manifest and run isolated signer
- `POST /api/v1/tasks/{id}/fail` - Mark task and build as failed

## Keys, Audit, Webhooks, and Repositories
- `GET /api/v1/keys` - List public key metadata only (never private keys)
- `GET /keys/{key_file}` - Export public key (`.pub` suffix accepted)
- `GET /api/v1/audit` - List audit log entries
- `GET / POST /api/v1/webhooks` - List or create webhook rules
- `POST /api/v1/webhooks/{provider}/{id}` - GitHub/GitLab/Gitea webhook
- `GET /repo/{distro}/{tag}/{*path}` - Serve signed packages and repo indexes
