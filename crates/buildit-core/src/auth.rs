use async_trait::async_trait;
use http::HeaderMap;
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Maintainer,
    Builder,
    Viewer,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Maintainer => "maintainer",
            Self::Builder => "builder",
            Self::Viewer => "viewer",
        }
    }

    pub fn parse_lossy(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "admin" => Self::Admin,
            "maintainer" => Self::Maintainer,
            "builder" => Self::Builder,
            _ => Self::Viewer,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Principal {
    pub subject: String,
    pub display_name: String,
    pub roles: Vec<Role>,
    pub provider: String,
}

impl Principal {
    pub fn has_role(&self, role: Role) -> bool {
        self.roles.contains(&Role::Admin) || self.roles.contains(&role)
    }

    pub fn anonymous() -> Self {
        Self {
            subject: "anonymous".into(),
            display_name: "Anonymous".into(),
            roles: vec![Role::Viewer],
            provider: "anonymous".into(),
        }
    }
}

#[derive(Debug, Error)]
pub enum AuthError {
    #[error("invalid credentials: {0}")]
    InvalidCredentials(String),
    #[error("auth backend error: {0}")]
    Backend(String),
}

/// Pluggable authentication provider trait.
/// Phase 1 ships API token + local admin providers; Phase 2+ can add OIDC/SSO
/// without changing HTTP handlers.
#[async_trait]
pub trait AuthProvider: Send + Sync {
    fn name(&self) -> &'static str;

    /// Return `Ok(Some(principal))` if credentials matched and are valid,
    /// `Ok(None)` if this provider does not apply to the request, or `Err` on failure.
    async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>, AuthError>;
}
