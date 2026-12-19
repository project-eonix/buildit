# buildit Architecture

## 1. Component Boundaries

`buildit` separates the control plane from the execution plane:

- **`buildit-hub` (Control Plane)**:
  - Serves the REST API, SSE live log streams, Git webhook receivers, artifact
    downloads, and repository HTTP endpoints (`/repo/{distro}/{tag}/...`).
  - Uses PostgreSQL as the canonical metadata schema (with
    `FOR UPDATE SKIP LOCKED` lease semantics planned for full DB cutover).
  - Authenticates protected routes through the `AuthProvider` trait (API token
    provider now; OIDC/SSO pluggable later).
- **`buildit-worker` (Execution Plane)**:
  - Runs on native architecture nodes (`x86_64`, `aarch64`), registers its arch
    and concurrency, and sends periodic heartbeats.
  - Leases tasks matching its `arch`, clones pinned Git refs, ensures the
    `FROM scratch` base image, extracts build dependencies inside a sandboxed
    base container (`--network=none`), caches/builds buildroot images in the OCI
    Registry, runs Stage 2 builds offline (`--network=none`), and uploads
    artifacts with SHA-256 verification.
  - **Never holds release signing private keys.**
- **`buildit-signer` (Isolated Signing and Indexing)**:
  - Executes inside an offline (`--network=none`) container with release keys
    mounted read-only.
  - For Alpine APKs: strips ephemeral build-time `.SIGN.*` gzip members via
    pure-Rust `split_apk_for_resign`, signs only `control.tar.gz` with
    `abuild-sign -t RSA256`, reassembles `.apk`, populates `<arch>/` and
    `noarch/`, runs strict `apk index` (no `--allow-untrusted`), and signs
    `APKINDEX.tar.gz`.
  - For Fedora RPMs: signs packages with `rpmsign` using the GPG fingerprint
    from isolated `GNUPGHOME` and runs `createrepo_c`.
- **`buildit-web` (Console)**:
  - Clean, pure-white React + TypeScript management console.
- **`buildit-cli`**:
  - Command-line client for developers and CI pipelines.

## 2. Security Isolation Rules

1. **Sandboxed dependency parsing**: RPM `.spec` `%()` macros and Alpine
   `APKBUILD` files can execute arbitrary shell code. Stage 0 parsing runs in
   an unprivileged `--network=none` container, never on the hub host.
2. **Offline Stage 2 builds**: package builds enforce `--network=none` so they
   cannot fetch unlocked dependencies from the internet.
3. **Isolated signing keys**: `signing_keys` stores only public keys,
   fingerprints, and opaque `key_ref` identifiers. Private keys never appear in
   workers, databases, APIs, logs, or UI.
4. **Immutable formal NVRs**: once a formal build (`is_scratch = false`)
   succeeds, `(distro_profile_id, nvr)` cannot be overwritten. PR/test builds
   use `is_scratch = true`.
5. **Webhook verification**: verifies GitHub (`X-Hub-Signature-256`), Gitea
   (`X-Gitea-Signature`), and GitLab (`X-Gitlab-Token`) using constant-time
   comparisons.

## 3. Pluggable Auth (`AuthProvider`)

```rust
#[async_trait]
pub trait AuthProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn authenticate(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<Principal>, AuthError>;
}
```

`buildit-hub` executes an ordered `AuthChain` of `Vec<Arc<dyn AuthProvider>>`:
- `ApiTokenAuthProvider` (`Authorization: Bearer bi_...`, SHA-256 hashed)
- `OidcAuthProvider` extension point for future JWT / JWKS verification

## 4. Package / Tag / Target / Promote Model

Following Koji conventions:
- `packages` is a first-class entity tracking name, upstream Git URL, default
  ref, description, and owner. `tag_packages` (like `koji add-pkg`) controls
  per-tag allowlisting and `blocked` state.
- `tags` and `tag_inheritances` encode directed inheritance (for example,
  `upstream-snapshot` -> `stable` -> `build`, `override` -> `build`).
- `targets` bind `(build_tag_id, dest_tag_id, enabled_arches)`.
- Formal builds enter `dest_tag` (e.g., `f44-candidate`). Promoting to
  `f44-stable` copies signed artifacts and regenerates the repository index.
- Upstream recipes are never silently rewritten (for example, a missing `url`
  in `APKBUILD` fails loudly in `abuild validate`).
