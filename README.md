# buildit

`buildit` is a generic, multi-distribution containerized package build system
inspired by **Koji** and **Mock**. It manages package builds, buildroot caches,
isolated signing, and signed package repositories across Linux distributions.

- Bundled example profiles: **Fedora 44** and **Alpine 3.24** (configured
  against official upstream repositories), plus declarative YAML profiles for
  additional or custom distributions.
- Default buildroot mode (`repo-scratch`): bootstraps a clean `FROM scratch`
  base image from pinned repositories via a bootstrap tool container, layers
  package-specific build dependencies into a cached buildroot image, and
  executes Stage 2 package builds offline with `--network=none`.
- Optional compatibility mode (`base-image`): layers build dependencies on top
  of a base container image pinned with an `@sha256:` digest.
- Zero hardcoded seed state: `buildit-hub` starts clean from its configured
  profiles and database, and operators create tags, targets, and packages via
  the `buildit` CLI, REST API, or Web UI.

## Core Components

| Crate / Path | Description |
| --- | --- |
| `crates/buildit-core` | Domain models, `env_key` hashing, config, traits |
| `crates/buildit-distro` | Generic RPM, APK, and custom YAML drivers |
| `crates/buildit-runtime` | Container runtime (Docker/BuildKit and Kubernetes) |
| `crates/buildit-storage` | Local/S3 artifact store and OCI Registry v2 client |
| `crates/buildit-signer` | Isolated GPG/RSA signing and repository indexing |
| `crates/buildit-hub` | Axum REST/SSE API, leases, auth, webhooks, repo HTTP |
| `crates/buildit-worker` | Multi-arch build agent (`x86_64` / `aarch64`) |
| `crates/buildit-cli` | Command-line client `buildit` |
| `web/` | React + TypeScript + Tailwind white-theme console |
| `deploy/helm/buildit` | Full-stack Kubernetes Helm chart |

## Documentation

- [ROADMAP.md](./ROADMAP.md) - Phased roadmap and P0/P1/P2 capability plan
- [TODO.md](./TODO.md) - Next-stage checklist for review
- [AGENTS.md](./AGENTS.md) - Naming, security, doc, and git conventions
- [docs/architecture.md](./docs/architecture.md) - System design and security
- [docs/buildroot.md](./docs/buildroot.md) - Dual-stage buildroot and caching
- [docs/distro-profiles.md](./docs/distro-profiles.md) - Distro profile format
- [docs/api.md](./docs/api.md) - REST, SSE, webhook, and repo endpoints

## Quick Start (Development)

```bash
# 1. Ensure the Rust toolchain is on PATH
export PATH="$HOME/.cargo/bin:$PATH"

# 2. Generate dev-only signing keys (written to gitignored .dev-secrets/)
./scripts/gen-dev-keys.sh

# 3. Start local infrastructure (PostgreSQL + MinIO + OCI Registry)
docker compose -f docker/compose.dev.yaml up -d

# 4. Run workspace tests
cargo test --workspace

# 5. Build and run the control plane / frontend
cargo build --workspace
cd web && npm install && npm run dev
```

## Full-Stack Kubernetes Deployment (Helm)

Deploy `buildit` (Hub, Worker, Rootless BuildKit, and optional PostgreSQL,
in-cluster OCI Registry, and Ingress) using the generic chart under
`deploy/helm/buildit/`:

```bash
helm upgrade --install buildit deploy/helm/buildit \
  -n buildit --create-namespace \
  -f your-values.yaml
```
