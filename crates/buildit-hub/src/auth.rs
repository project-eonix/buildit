use std::sync::Arc;

use async_trait::async_trait;
use buildit_core::{AuthError, AuthProvider, Principal, Role};
use http::HeaderMap;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::state::ApiTokenRecord;

/// Hash raw API tokens with SHA-256 before storing or comparing.
pub fn hash_token(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

pub struct AuthChain {
    providers: Vec<Arc<dyn AuthProvider>>,
}

impl AuthChain {
    pub fn new(providers: Vec<Arc<dyn AuthProvider>>) -> Self {
        Self { providers }
    }

    pub async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>, AuthError> {
        for provider in &self.providers {
            if let Some(principal) = provider.authenticate(headers).await? {
                return Ok(Some(principal));
            }
        }
        Ok(None)
    }
}

/// Phase 1 API token authentication provider (`Authorization: Bearer bi_...`).
pub struct ApiTokenAuthProvider {
    tokens: Arc<tokio::sync::RwLock<Vec<ApiTokenRecord>>>,
}

impl ApiTokenAuthProvider {
    pub fn new(tokens: Arc<tokio::sync::RwLock<Vec<ApiTokenRecord>>>) -> Self {
        Self { tokens }
    }
}

#[async_trait]
impl AuthProvider for ApiTokenAuthProvider {
    fn name(&self) -> &'static str {
        "api-token"
    }

    async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>, AuthError> {
        let Some(auth) = headers.get(http::header::AUTHORIZATION) else {
            return Ok(None);
        };
        let auth_str = auth
            .to_str()
            .map_err(|_| AuthError::InvalidCredentials("non-ascii authorization header".into()))?;
        let Some(raw_token) = auth_str.strip_prefix("Bearer ") else {
            return Ok(None);
        };
        let candidate_hash = hash_token(raw_token.trim());
        let guard = self.tokens.read().await;
        for rec in guard.iter() {
            if candidate_hash.as_bytes().ct_eq(rec.token_hash.as_bytes()).into() {
                return Ok(Some(Principal {
                    subject: rec.owner.clone(),
                    display_name: format!("{} ({})", rec.owner, rec.name),
                    roles: rec.roles.clone(),
                    provider: "api-token".into(),
                }));
            }
        }
        Err(AuthError::InvalidCredentials("unknown API token".into()))
    }
}

/// Placeholder OIDC auth provider demonstrating zero-refactor extension of `AuthChain`.
#[allow(dead_code)]
pub struct OidcAuthProvider {
    pub issuer: String,
    pub client_id: String,
}

#[async_trait]
impl AuthProvider for OidcAuthProvider {
    fn name(&self) -> &'static str {
        "oidc"
    }

    async fn authenticate(&self, _headers: &HeaderMap) -> Result<Option<Principal>, AuthError> {
        // Phase 3: verify JWT signature via JWKS and map claims -> Principal { roles, ... }
        Ok(None)
    }
}

/// Convenience helper for local admin bootstrap token.
pub fn bootstrap_admin_token(raw_token: &str) -> ApiTokenRecord {
    let prefix = if raw_token.len() > 10 {
        raw_token[..10].to_string()
    } else {
        raw_token.to_string()
    };
    ApiTokenRecord {
        id: uuid::Uuid::new_v4(),
        name: "bootstrap-admin".into(),
        owner: "admin".into(),
        token_prefix: prefix,
        token_hash: hash_token(raw_token),
        roles: vec![Role::Admin],
        created_at: chrono::Utc::now(),
    }
}
