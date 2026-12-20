# AGENTS.md - buildit Conventions and Workflow

All agents and contributors working on `buildit` must follow these rules.

## 1. Naming and Baseline Defaults
- **Project name**: always lowercase **`buildit`** (crate prefix `buildit-*`,
  CLI binary `buildit`, environment variable prefix `BUILDIT_`).
- **Example profiles**: **Fedora 44** and **Alpine 3.24** (shipped as YAML
  examples under `profiles/` using official upstream repositories), plus
  declarative custom YAML profiles.
- **Default buildroot mode**: `repo-scratch` (bootstrap from pinned repos into
  a `FROM scratch` image via a bootstrap tool container). Optional `base-image`
  mode requires an `@sha256:` pinned digest.
- **Local toolchain**: Rust is installed under `$HOME/.cargo/bin` (export
  `PATH="$HOME/.cargo/bin:$PATH"` when running cargo commands).
- **Downstream testing**: environment-specific test configurations, mirror
  overrides, cluster Helm values, and E2E fixtures belong in a separate
  downstream repository (for example, the gitignored `.local/testing/`
  workspace), never in this upstream repository.

## 2. Generic Architecture (No Hardwiring)
`buildit` is a **generic** build system. Never hardwire environment-specific,
distro-specific, package-specific, or deployment-specific assumptions into
production code:
1. **No hardwired seed data**: never embed specific distributions, tags,
   targets, or sample packages in application startup or fallback paths. Load
   them from profiles, config files, database state, or user API/CLI calls.
2. **Profile-driven behavior**: recipe layouts, prep/dependency extraction
   commands, build commands, artifact globs, repo indexing, and signing must
   be driven by the declarative `DistroProfile` (or generic family traits),
   never by special-casing a single repository layout or matching profile ID
   prefixes.
3. **Configurable infrastructure**: public/internal base URLs, registries,
   mirrors, signing key names/paths, architectures, container resource/timeout
   limits, VCS API endpoints, and static asset paths must come from config or
   runtime metadata rather than hardcoded literals.
4. **Keep dev/test fixtures out of runtime code**: mirror overrides, private
   domains, and E2E test packages belong strictly in downstream overlays or
   isolated unit tests, never in production binaries, bundled profiles, or
   Dockerfiles without build-arg/config overrides.

## 3. Security Red Lines
1. **Sandboxed Stage 0 prep and parsing**: RPM `.spec` `%()` macros, Alpine
   `APKBUILD` files, and repository prep commands can execute arbitrary shell
   code. Stage 0 prep and dependency parsing must always run inside an offline
   sandbox container, never on the `buildit-hub` or `buildit-worker` host.
2. **Offline package builds**: Stage 2 build containers must enforce
   `--network=none`, a non-privileged user, and resource/timeout limits.
3. **Isolated signing keys**: private keys live exclusively in the
   `buildit-signer` runtime (`.dev-secrets/` in dev, gitignored) and must never
   enter `buildit-worker` containers, databases, APIs, logs, or frontend UI.
4. **Extensible authentication**: all protected HTTP routes must authenticate
   through the `AuthProvider` trait so OIDC/SSO can be plugged in later. Never
   fall back to static hardcoded credentials in production code.
5. **Immutable NVRs**: formal builds (`is_scratch = false`) must never
   overwrite an already succeeded `(distro, name, version, release)`.
6. **Recipe fidelity**: never silently rewrite upstream packaging recipes (for
   example, missing `url` in `APKBUILD` must fail loudly in `abuild validate`).

## 4. Documentation Rules
- **Language and wrapping**: write all documentation and commit messages in
  **English**, hard-wrapped at **80 characters** per line (tables, code blocks,
  and long URLs excepted where breaking hurts clarity).
- `README.md`: project overview, quick start, and doc navigation.
- `ROADMAP.md`: phase-level roadmap and P0/P1/P2 capabilities; check off `[x]`
  as items complete.
- `TODO.md`: concise checklist for the current/next stage.
- `docs/`: keep detailed design docs in sync with behavior changes.

## 5. Git Commit Rules
- **Atomic commits**: never bundle two independent tasks into one commit. Split
  unrelated changes (for example, bug fixes vs. features, docs vs. code) into
  separate commits.
- **Language and wrapping**: write commit subjects and bodies in **English**,
  wrapped at **80 characters** per line.
- Commit after each independently verifiable unit using this structure:

```text
<type>(<scope>): <concise lowercase summary>

Background: why this change is needed.
Changes: key modules and files modified.
Approach: brief summary of the design choice.
Tests: commands run and results (or explicitly note why not run).
```

Allowed `<type>` values: `feat`, `fix`, `docs`, `chore`, `refactor`, `test`.

## 6. Web UI Style
- Minimal, modern, **pure white background (`#FFFFFF`)**, cool gray borders
  (`#E5E7EB`), muted headers/code blocks (`#F9FAFB`), single accent (`#2563EB`).
- Use monospace (`JetBrains Mono` / monospace) for NVRs, commit SHAs, OCI
  digests, and build logs.
