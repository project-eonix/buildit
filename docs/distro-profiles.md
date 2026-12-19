# Distribution Profiles

`buildit` supports **Fedora 44**, **Alpine 3.24**, and **custom
distributions** without recompiling Rust by pairing built-in family drivers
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
  base_image_digests: {}      # Required @sha256: map when mode is base-image
  base_packages: [alpine-base, abuild, build-base, apk-tools, openssl, sudo]
repositories:
  - name: main
    url_template: "https://mirrors.tuna.tsinghua.edu.cn/alpine/v{version}/main"
    enabled: true
source:
  recipe_file: "APKBUILD"
  dep_extract_cmd: "sh -c '. ./APKBUILD && printf \"%s\\n\" $makedepends'"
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

## 2. Bundled Profiles

- [`profiles/fedora-44.yaml`](../profiles/fedora-44.yaml) - Fedora 44 (RPM,
  `dnf5 --installroot`, Tsinghua TUNA mirrors)
- [`profiles/alpine-3.24.yaml`](../profiles/alpine-3.24.yaml) - Alpine 3.24
  (APK, `apk --root --initdb`, Tsinghua TUNA mirrors)
- [`profiles/example-custom.yaml`](../profiles/example-custom.yaml) - Example
  custom distribution template

## 3. Adding a Custom Distribution

1. Copy `profiles/example-custom.yaml` and edit `id`, `version`, `family`,
   `repositories`, `base_packages`, `build.cmd`, and `artifact_globs`.
2. Ensure the configured repositories are reachable from your workers (or
   point to an internal snapshot mirror).
3. Import via the Web UI (`Distros & Targets -> Import`) or
   `POST /api/v1/distros/profiles`. Validation runs automatically before saving.
