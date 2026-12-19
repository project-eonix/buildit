# AGENTS.md - buildit Conventions and Workflow

All agents and contributors working on `buildit` must follow these rules.

## 1. Naming and Baseline Defaults
- **Project name**: always lowercase **`buildit`** (crate prefix `buildit-*`,
  CLI binary `buildit`, environment variable prefix `BUILDIT_`).
- **Initial target distributions**: **Fedora 44** and **Alpine 3.24**, plus
  declarative custom YAML profiles.
- **Default buildroot mode**: `repo-scratch` (bootstrap from pinned repos into
  a `FROM scratch` image via a bootstrap tool container). Optional `base-image`
  mode requires an `@sha256:` pinned digest.
- **Test mirrors**: default to Tsinghua University **TUNA mirrors**
  (`mirrors.tuna.tsinghua.edu.cn`) for dev and E2E testing.
- **E2E test package**: `https://git.example.com/org/samplepkg`.
- **Local toolchain**: Rust is installed under `$HOME/.cargo/bin` (export
  `PATH="$HOME/.cargo/bin:$PATH"` when running cargo commands).

## 2. Security Red Lines
1. **Sandboxed dependency parsing**: RPM `.spec` `%()` macros and Alpine
   `APKBUILD` files can run arbitrary shell code. Stage 0 parsing must never
   run on the `buildit-hub` host.
2. **Offline package builds**: Stage 2 build containers must enforce
   `--network=none`, a non-privileged user, and resource/timeout limits.
3. **Isolated signing keys**: private keys live exclusively in the
   `buildit-signer` runtime (`.dev-secrets/` in dev, gitignored) and must never
   enter `buildit-worker` containers, databases, APIs, logs, or frontend UI.
4. **Extensible authentication**: all protected HTTP routes must authenticate
   through the `AuthProvider` trait so OIDC/SSO can be plugged in later.
5. **Immutable NVRs**: formal builds (`is_scratch = false`) must never
   overwrite an already succeeded `(distro, name, version, release)`.
6. **Recipe fidelity**: never silently rewrite upstream packaging recipes (for
   example, missing `url` in `APKBUILD` must fail loudly in `abuild validate`).

## 3. Documentation Rules
- **Language and wrapping**: write all documentation and commit messages in
  **English**, hard-wrapped at **80 characters** per line (tables, code blocks,
  and long URLs excepted where breaking hurts clarity).
- `README.md`: project overview, quick start, and doc navigation.
- `ROADMAP.md`: phase-level roadmap and P0/P1/P2 capabilities; check off `[x]`
  as items complete.
- `TODO.md`: concise checklist for the current/next stage.
- `docs/`: keep detailed design docs in sync with behavior changes.

## 4. Git Commit Rules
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

## 5. Web UI Style
- Minimal, modern, **pure white background (`#FFFFFF`)**, cool gray borders
  (`#E5E7EB`), muted headers/code blocks (`#F9FAFB`), single accent (`#2563EB`).
- Use monospace (`JetBrains Mono` / monospace) for NVRs, commit SHAs, OCI
  digests, and build logs.
