//! Supply-chain metadata generation: SPDX 2.3 SBOM, CycloneDX 1.5 SBOM,
//! and SLSA v1.0 Provenance attestations.

use serde_json::{Value, json};

use crate::state::BuildRecord;

/// Generate an SPDX 2.3 JSON SBOM for a completed build.
pub fn generate_spdx_sbom(build: &BuildRecord) -> Value {
    let created = build
        .finished_at
        .unwrap_or(build.created_at)
        .to_rfc3339();
    let doc_ns = format!(
        "https://buildit.local/spdx/{}/{}",
        build.distro_profile_id, build.id
    );

    let mut packages = Vec::new();
    let mut relationships = Vec::new();

    // Primary package entry
    let root_spdx_id = format!("SPDXRef-Package-{}", sanitize_spdx_id(&build.package_name));
    packages.push(json!({
        "SPDXID": root_spdx_id,
        "name": build.package_name,
        "versionInfo": build.nvr,
        "downloadLocation": build.source_uri,
        "filesAnalyzed": false,
        "externalRefs": [
            {
                "referenceCategory": "PACKAGE-MANAGER",
                "referenceType": "purl",
                "referenceLocator": format!(
                    "pkg:{}/{}?distro={}",
                    purl_type(&build.distro_profile_id),
                    build.package_name,
                    build.distro_profile_id
                )
            }
        ]
    }));
    relationships.push(json!({
        "spdxElementId": "SPDXRef-DOCUMENT",
        "relationshipType": "DESCRIBES",
        "relatedSpdxElement": root_spdx_id
    }));

    // Built artifacts
    for (idx, art) in build.artifacts.iter().enumerate() {
        let art_id = format!("SPDXRef-Artifact-{idx}");
        packages.push(json!({
            "SPDXID": art_id,
            "name": art.filename,
            "versionInfo": build.nvr,
            "downloadLocation": art.download_url,
            "filesAnalyzed": false,
            "checksums": [
                {
                    "algorithm": "SHA256",
                    "checksumValue": art.sha256
                }
            ],
            "comment": format!("kind={} arch={} signed={}", art.kind, art.arch, art.signed)
        }));
        relationships.push(json!({
            "spdxElementId": art_id,
            "relationshipType": "GENERATED_FROM",
            "relatedSpdxElement": root_spdx_id
        }));
    }

    // Exact installed buildroot packages (preferred) or fallback to declared build deps
    if let Some(m) = &build.manifest {
        if !m.installed_packages.is_empty() {
            let ptype = purl_type(&build.distro_profile_id);
            for (idx, pkg) in m.installed_packages.iter().enumerate() {
                let dep_id = format!("SPDXRef-InstalledPkg-{idx}");
                let ver = match pkg.release.as_deref() {
                    Some(r) if !r.is_empty() => format!("{}-{r}", pkg.version),
                    _ => pkg.version.clone(),
                };
                let arch_q = pkg
                    .arch
                    .as_deref()
                    .map(|a| format!("&arch={a}"))
                    .unwrap_or_default();
                let purl = format!(
                    "pkg:{ptype}/{}@{ver}?distro={}{arch_q}",
                    pkg.name, build.distro_profile_id
                );
                let mut entry = json!({
                    "SPDXID": dep_id,
                    "name": pkg.name,
                    "versionInfo": ver,
                    "downloadLocation": "NOASSERTION",
                    "filesAnalyzed": false,
                    "comment": format!("source={}", pkg.source.as_str()),
                    "externalRefs": [
                        {
                            "referenceCategory": "PACKAGE-MANAGER",
                            "referenceType": "purl",
                            "referenceLocator": purl
                        }
                    ]
                });
                if let Some(cs) = &pkg.checksum {
                    entry["checksums"] = json!([{
                        "algorithm": "SHA256",
                        "checksumValue": cs.trim_start_matches("sha256:")
                    }]);
                }
                packages.push(entry);
                relationships.push(json!({
                    "spdxElementId": dep_id,
                    "relationshipType": "BUILD_DEPENDENCY_OF",
                    "relatedSpdxElement": root_spdx_id
                }));
            }
        } else {
            for (idx, dep) in m.resolved_build_deps.iter().enumerate() {
                let dep_id = format!("SPDXRef-BuildDep-{idx}");
                packages.push(json!({
                    "SPDXID": dep_id,
                    "name": dep,
                    "downloadLocation": "NOASSERTION",
                    "filesAnalyzed": false
                }));
                relationships.push(json!({
                    "spdxElementId": root_spdx_id,
                    "relationshipType": "BUILD_DEPENDENCY_OF",
                    "relatedSpdxElement": dep_id
                }));
            }
        }
    }

    json!({
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": format!("buildit-{}-{}", build.distro_profile_id, build.nvr),
        "documentNamespace": doc_ns,
        "creationInfo": {
            "created": created,
            "creators": ["Tool: buildit-hub-0.1.0"],
        },
        "packages": packages,
        "relationships": relationships
    })
}

/// Generate a CycloneDX 1.5 JSON SBOM for a completed build.
pub fn generate_cyclonedx_sbom(build: &BuildRecord) -> Value {
    let timestamp = build
        .finished_at
        .unwrap_or(build.created_at)
        .to_rfc3339();
    let mut components = Vec::new();

    for art in &build.artifacts {
        components.push(json!({
            "type": "application",
            "name": art.filename,
            "version": build.nvr,
            "hashes": [
                { "alg": "SHA-256", "content": art.sha256 }
            ],
            "properties": [
                { "name": "buildit:kind", "value": art.kind },
                { "name": "buildit:arch", "value": art.arch },
                { "name": "buildit:signed", "value": art.signed.to_string() }
            ]
        }));
    }

    if let Some(m) = &build.manifest {
        if !m.installed_packages.is_empty() {
            let ptype = purl_type(&build.distro_profile_id);
            for pkg in &m.installed_packages {
                let ver = match pkg.release.as_deref() {
                    Some(r) if !r.is_empty() => format!("{}-{r}", pkg.version),
                    _ => pkg.version.clone(),
                };
                let arch_q = pkg
                    .arch
                    .as_deref()
                    .map(|a| format!("&arch={a}"))
                    .unwrap_or_default();
                let purl = format!(
                    "pkg:{ptype}/{}@{ver}?distro={}{arch_q}",
                    pkg.name, build.distro_profile_id
                );
                let mut comp = json!({
                    "type": "library",
                    "name": pkg.name,
                    "version": ver,
                    "purl": purl,
                    "scope": "required",
                    "properties": [
                        { "name": "buildit:dependency_role", "value": "buildroot-installed" },
                        { "name": "buildit:package_source", "value": pkg.source.as_str() }
                    ]
                });
                if let Some(cs) = &pkg.checksum {
                    comp["hashes"] = json!([{
                        "alg": "SHA-256",
                        "content": cs.trim_start_matches("sha256:")
                    }]);
                }
                components.push(comp);
            }
        } else {
            for dep in &m.resolved_build_deps {
                components.push(json!({
                    "type": "library",
                    "name": dep,
                    "scope": "required",
                    "properties": [
                        { "name": "buildit:dependency_role", "value": "build" }
                    ]
                }));
            }
        }
    }

    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "serialNumber": format!("urn:uuid:{}", build.id),
        "version": 1,
        "metadata": {
            "timestamp": timestamp,
            "tools": [
                {
                    "vendor": "buildit",
                    "name": "buildit-hub",
                    "version": "0.1.0"
                }
            ],
            "component": {
                "type": "application",
                "name": build.package_name,
                "version": build.nvr,
                "purl": format!(
                    "pkg:{}/{}?distro={}",
                    purl_type(&build.distro_profile_id),
                    build.package_name,
                    build.distro_profile_id
                )
            }
        },
        "components": components
    })
}

/// Generate an in-toto v1 / SLSA v1.0 Provenance attestation for a build.
pub fn generate_slsa_provenance(build: &BuildRecord) -> Value {
    let subjects: Vec<Value> = build
        .artifacts
        .iter()
        .map(|a| {
            json!({
                "name": a.filename,
                "digest": { "sha256": a.sha256 }
            })
        })
        .collect();

    let mut resolved_deps = vec![json!({
        "uri": build.source_uri,
        "digest": {
            "gitCommit": build.source_commit.clone().unwrap_or_default()
        },
        "name": "source-repository"
    })];

    if let Some(m) = &build.manifest {
        resolved_deps.push(json!({
            "uri": format!("oci://{}", m.env_image_ref),
            "digest": {
                "sha256": m.env_image_digest.clone().unwrap_or_default().trim_start_matches("sha256:")
            },
            "name": "buildroot-image"
        }));
    }

    json!({
        "_type": "https://in-toto.io/Statement/v1",
        "subject": subjects,
        "predicateType": "https://slsa.dev/provenance/v1",
        "predicate": {
            "buildDefinition": {
                "buildType": "https://buildit.local/BuildrootPipeline/v1",
                "externalParameters": {
                    "target": build.target_name,
                    "distroProfile": build.distro_profile_id,
                    "packageName": build.package_name,
                    "nvr": build.nvr,
                    "sourceUri": build.source_uri,
                    "sourceRef": build.source_ref,
                    "isScratch": build.is_scratch,
                    "arches": build.arches
                },
                "internalParameters": {
                    "networkIsolated": build.manifest.as_ref().map(|m| m.network_isolated).unwrap_or(true),
                    "envKey": build.env_key,
                    "envCacheHit": build.env_cache_hit,
                    "baseCacheHit": build.base_cache_hit,
                    "repoIndexSha256": build.repo_index_sha256
                },
                "resolvedDependencies": resolved_deps
            },
            "runDetails": {
                "builder": {
                    "id": "https://buildit.local/worker/v1"
                },
                "metadata": {
                    "invocationId": build.id.to_string(),
                    "startedOn": build.created_at.to_rfc3339(),
                    "finishedOn": build.finished_at.unwrap_or(build.created_at).to_rfc3339()
                }
            }
        }
    })
}

fn sanitize_spdx_id(input: &str) -> String {
    input
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '-' })
        .collect()
}

fn purl_type(distro_profile_id: &str) -> &'static str {
    if distro_profile_id.starts_with("alpine") {
        "apk"
    } else if distro_profile_id.starts_with("fedora") {
        "rpm"
    } else {
        "generic"
    }
}

#[cfg(test)]
mod tests {
    use buildit_core::{BuildManifest, BuildState, BuildrootMode, SourceType};
    use chrono::Utc;
    use uuid::Uuid;

    use super::*;
    use crate::state::BuildArtifactDto;

    fn sample_build() -> BuildRecord {
        let now = Utc::now();
        BuildRecord {
            id: Uuid::new_v4(),
            package_id: None,
            target_name: "alpine-3.24-release".into(),
            distro_profile_id: "alpine-3.24".into(),
            package_name: "samplepkg".into(),
            nvr: "samplepkg-0.1.0-r0".into(),
            is_scratch: false,
            source_type: SourceType::Git,
            source_uri: "https://git.example.com/org/samplepkg".into(),
            source_ref: "v0.1.0".into(),
            source_commit: Some("6c312cf".into()),
            arches: vec!["aarch64".into()],
            tags: vec!["alpine-3.24-candidate".into()],
            state: BuildState::Succeeded,
            env_key: Some("abc123".into()),
            env_cache_hit: Some(true),
            base_cache_hit: Some(true),
            error_summary: None,
            manifest: Some(BuildManifest {
                schema_version: 1,
                distro_profile_id: "alpine-3.24".into(),
                arch: "aarch64".into(),
                buildroot_mode: BuildrootMode::RepoScratch,
                base_env_key: "base123".into(),
                env_key: "abc123".into(),
                env_image_ref: "127.0.0.1:5000/buildit-env/alpine-3.24/aarch64:abc123".into(),
                env_image_digest: Some("sha256:deadbeef".into()),
                base_image_size_bytes: Some(100),
                env_image_size_bytes: Some(200),
                env_cache_hit: true,
                base_cache_hit: true,
                base_repo_snapshot_id: "snap-base-1".into(),
                repo_snapshot_id: "snap-1".into(),
                internal_repos: vec![],
                source_uri: "https://git.example.com/org/samplepkg".into(),
                source_ref: "v0.1.0".into(),
                source_commit: Some("6c312cf".into()),
                source_sha256: Some("cafebabe".into()),
                resolved_build_deps: vec!["go".into(), "make".into()],
                base_installed_packages: vec![],
                installed_packages: vec![
                    buildit_core::InstalledPackage {
                        name: "musl".into(),
                        epoch: None,
                        version: "1.2.5".into(),
                        release: Some("r9".into()),
                        arch: Some("aarch64".into()),
                        checksum: Some("sha256:112233".into()),
                        source: buildit_core::InstalledPackageSource::External,
                    },
                    buildit_core::InstalledPackage {
                        name: "go".into(),
                        epoch: None,
                        version: "1.24.0".into(),
                        release: Some("r0".into()),
                        arch: Some("aarch64".into()),
                        checksum: Some("sha256:445566".into()),
                        source: buildit_core::InstalledPackageSource::External,
                    },
                ],
                network_isolated: true,
                compile_cache_mode: buildit_core::CompileCacheMode::Strict,
                built_at: now,
            }),
            artifacts: vec![BuildArtifactDto {
                filename: "samplepkg-0.1.0-r0.apk".into(),
                arch: "aarch64".into(),
                kind: "pkg".into(),
                size_bytes: 12345,
                sha256: "0123456789abcdef".into(),
                signed: true,
                download_url: "/artifacts/1/samplepkg-0.1.0-r0.apk".into(),
            }],
            repo_index_sha256: Some("feedface".into()),
            base_dockerfile: None,
            buildroot_dockerfile: None,
            compile_cache_mode: buildit_core::CompileCacheMode::Strict,
            created_by: "admin".into(),
            created_at: now,
            finished_at: Some(now),
        }
    }

    #[test]
    fn generates_valid_spdx_cyclonedx_and_slsa() {
        let b = sample_build();
        let spdx = generate_spdx_sbom(&b);
        assert_eq!(spdx["spdxVersion"], "SPDX-2.3");
        assert!(spdx["packages"].as_array().unwrap().len() >= 4);

        let cdx = generate_cyclonedx_sbom(&b);
        assert_eq!(cdx["bomFormat"], "CycloneDX");
        assert_eq!(cdx["specVersion"], "1.5");
        assert!(cdx["components"].as_array().unwrap().iter().any(|c| {
            c["name"] == "musl"
                && c["version"] == "1.2.5-r9"
                && c["purl"].as_str().unwrap().contains("pkg:apk/musl@1.2.5-r9")
        }));
        assert!(spdx["packages"].as_array().unwrap().iter().any(|p| {
            p["name"] == "musl" && p["versionInfo"] == "1.2.5-r9"
        }));
        assert_eq!(cdx["components"].as_array().unwrap().len(), 3);

        let slsa = generate_slsa_provenance(&b);
        assert_eq!(slsa["predicateType"], "https://slsa.dev/provenance/v1");
        assert_eq!(slsa["subject"][0]["name"], "samplepkg-0.1.0-r0.apk");
        assert_eq!(slsa["predicate"]["buildDefinition"]["internalParameters"]["networkIsolated"], true);
    }
}
