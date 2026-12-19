use std::path::Path;

use buildit_core::{BuildrootMode, DistroProfile, DriverError};

pub fn parse_and_validate_profile(yaml: &str) -> Result<DistroProfile, DriverError> {
    let profile: DistroProfile =
        serde_yaml::from_str(yaml).map_err(|e| DriverError::InvalidProfile(e.to_string()))?;
    validate_profile(&profile)?;
    Ok(profile)
}

pub fn load_profile_file(path: impl AsRef<Path>) -> Result<DistroProfile, DriverError> {
    let raw = std::fs::read_to_string(path.as_ref())
        .map_err(|e| DriverError::InvalidProfile(format!("failed to read profile: {e}")))?;
    parse_and_validate_profile(&raw)
}

pub fn validate_profile(profile: &DistroProfile) -> Result<(), DriverError> {
    if profile.id.is_empty()
        || !profile
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Err(DriverError::InvalidProfile(
            "id must contain only lowercase ASCII letters, digits, or hyphens".into(),
        ));
    }
    if profile.version.trim().is_empty() {
        return Err(DriverError::MissingField("version".into()));
    }
    if profile.arches.is_empty() {
        return Err(DriverError::MissingField("arches".into()));
    }
    if profile.repositories.iter().all(|r| !r.enabled) {
        return Err(DriverError::InvalidProfile(
            "at least one enabled repository is required".into(),
        ));
    }

    match profile.buildroot.mode {
        BuildrootMode::RepoScratch => {
            if profile
                .buildroot
                .bootstrap_image
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            {
                return Err(DriverError::InvalidProfile(
                    "repo-scratch mode requires buildroot.bootstrap_image".into(),
                ));
            }
            if profile.buildroot.base_packages.is_empty() {
                return Err(DriverError::InvalidProfile(
                    "repo-scratch mode requires non-empty buildroot.base_packages".into(),
                ));
            }
        }
        BuildrootMode::BaseImage => {
            for arch in &profile.arches {
                let digest = profile.base_image_digest_for(arch).ok_or_else(|| {
                    DriverError::InvalidProfile(format!(
                        "base-image mode requires pinned digest for arch '{arch}'"
                    ))
                })?;
                if !digest.contains("@sha256:") {
                    return Err(DriverError::InvalidProfile(format!(
                        "base image for arch '{arch}' must be pinned with @sha256: digest"
                    )));
                }
            }
        }
    }

    if profile.build.cmd.trim().is_empty() {
        return Err(DriverError::MissingField("build.cmd".into()));
    }
    if profile.build.user.trim().is_empty() {
        return Err(DriverError::MissingField("build.user".into()));
    }
    Ok(())
}

/// Load all `.yaml` / `.yml` profiles from a directory.
pub fn load_profiles_dir(dir: impl AsRef<Path>) -> Result<Vec<DistroProfile>, DriverError> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(dir.as_ref())
        .map_err(|e| DriverError::InvalidProfile(format!("failed to read profiles dir: {e}")))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| DriverError::InvalidProfile(format!("dir entry error: {e}")))?;
        let path = entry.path();
        if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("yaml") | Some("yml")
        ) {
            out.push(load_profile_file(&path)?);
        }
    }
    out.sort_by_key(|p| p.profile_key());
    Ok(out)
}
