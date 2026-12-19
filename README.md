# buildit

`buildit` is a multi-distribution containerized package build system inspired
by **Koji** and **Mock**. It aims to manage package builds and repositories
across multiple Linux distributions in a clean, modern, and reproducible way.

- Initial target distributions: **Fedora 44** and **Alpine 3.24**, with
  declarative YAML profiles for adding more or custom distributions.
- Default buildroot mode (`repo-scratch`): bootstraps a clean `FROM scratch`
  base image from pinned repositories (defaulting to Tsinghua TUNA mirrors in
  dev/test) via a bootstrap tool container, layers package-specific build
  dependencies into a cached buildroot image, and executes the package build
  offline with `--network=none`.
- Optional compatibility mode (`base-image`): layers build dependencies on top
  of a base container image pinned with an `@sha256:` digest.

## Core Components

| Crate / Path | Description |
| --- | --- |
| `crates/buildit-core` | Domain models, `env_key` hashing, core traits |
| `crates/buildit-distro` | Fedora 44, Alpine 3.24, and custom YAML drivers |
| `crates/buildit-runtime` | Container runtime (Docker/BuildKit; K8s planned) |
| `crates/buildit-storage` | Artifact store and OCI Registry v2 cache client |
| `crates/buildit-signer` | Isolated GPG/RSA signing and repository indexing |
| `crates/buildit-hub` | Axum REST/SSE API, leases, auth, webhooks, repo HTTP |
| `crates/buildit-worker` | Multi-arch build agent (`x86_64` / `aarch64`) |
| `crates/buildit-cli` | Command-line client `buildit` |
| `web/` | React + TypeScript + Tailwind white-theme console |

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

# 4. Run tests
cargo test --workspace

# 5. Build and run the control plane / frontend
cargo build --workspace
cd web && npm install && npm run dev
```

End-to-end test package: `https://git.example.com/org/samplepkg` (accelerated
with Tsinghua TUNA mirrors by default).
