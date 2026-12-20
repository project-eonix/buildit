# Distribution Profiles

`buildit` supports RPM-based distributions, APK-based distributions, and custom
distributions without recompiling Rust by pairing generic family drivers
(`rpm`, `apk`, `custom`) with declarative YAML profiles.

## 1. Profile Schema

```yaml
id: alpine                    # Unique distro id (lowercase, digits, hyphens)
version: "3.24"               # Distribution version
family: apk                   # rpm | apk | custom
display_name: "Alpine 3.24"
arches: [x86_64, aarch64]
buildroot:
  mode: repo-scratch          # repo-scratch (default) | base-image
  bootstrap_image: "docker.io/library/alpine:3.24"
  package_manager: "dnf5"     # Optional for rpm family (default: dnf)
  build_uid: 1000             # Optional non-root build UID (default: 1000)
  base_image_digests: {}      # Required @sha256: map when mode is base-image
  base_packages: [alpine-base, abuild, build-base, apk-tools, openssl, sudo]
  # Optional commands for custom family:
  # bootstrap_cmd: "..."
  # install_deps_cmd: "... {deps}"
  # inventory_cmd: "..."
repositories:
  - name: main
    url_template: "https://dl-cdn.alpinelinux.org/alpine/v{version}/main"
    enabled: true
    mutability: mutable       # immutable | mutable
    sync_policy: tracking     # pinned | tracking
source:
  recipe_file: "APKBUILD"
  dep_extract_cmd: 'sh -c ''set -eu; . ./APKBUILD; printf "%s\n" ${makedepends:-}'''
  # Optional Stage 0 sandboxed prep command and recipe subdirectory:
  # prep_cmd: ""
  # recipe_subdir: ""
build:
  user: "builder"
  cmd: "abuild checksum && abuild -K -d validate unpack prepare build rootpkg"
  artifact_globs: ["**/*.apk"]
  env: {}
repo:
  index_cmd: "apk index -o APKINDEX.tar.gz *.apk"
  sign_algo: "abuild-rsa"     # gpg-rpm | abuild-rsa | none
```

Supported `url_template` placeholders:
- `{arch}`: target architecture (e.g., `x86_64`, `aarch64`)
- `{version}`: distribution version (e.g., `44`, `3.24`)

## 2. Declarative Source Preparation (`.buildit.yaml`)

Repositories whose packaging files require a preparation step (such as
generating tarballs or `.spec` / `APKBUILD` files) can declare Stage 0 prep
without host execution. `buildit-worker` resolves prep settings in order:

1. Per-build `source_prep` override (`buildit submit --prep-cmd ...`)
2. Registered package `source_prep` map (`buildit create-pkg --source-prep-json`)
3. Optional `.buildit.yaml` in the source repository root (`default`, family,
   or `distro_profile_id` keys)
4. Profile `source.prep_cmd` / `source.recipe_subdir`

All `prep_cmd` and `dep_extract_cmd` invocations run inside an offline
(`--network=none`) Stage 0 sandbox container.

## 3. Bundled Example Profiles

- [`profiles/fedora-44.yaml`](../profiles/fedora-44.yaml) - Fedora 44 (RPM,
  `dnf5 --installroot`, official upstream repositories)
- [`profiles/alpine-3.24.yaml`](../profiles/alpine-3.24.yaml) - Alpine 3.24
  (APK, `apk --root --initdb`, official upstream repositories)
- [`profiles/example-custom.yaml`](../profiles/example-custom.yaml) - Example
  custom distribution template

## 4. Adding a Custom Distribution

1. Copy `profiles/example-custom.yaml` and edit `id`, `version`, `family`,
   `repositories`, `base_packages`, `build.cmd`, and `artifact_globs`.
2. Ensure the configured repositories are reachable from your workers (or
   point to an internal snapshot mirror via Helm `hub.profiles` overrides).
3. Import via the Web UI (`Distros & Targets -> Import`) or
   `POST /api/v1/distros/profiles`. Validation runs automatically before
   saving.
