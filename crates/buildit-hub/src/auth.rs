use std::sync::Arc;

use async_trait::async_trait;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use buildit_core::{AuthError, AuthProvider, Principal, Role};
use chrono::Utc;
use hmac::{Hmac, Mac};
use http::HeaderMap;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::state::{ApiTokenRecord, WebSessionRecord};

pub const SESSION_COOKIE_NAME: &str = "buildit_session";
pub const SESSION_TTL_SECS: i64 = 7 * 24 * 60 * 60;

type HmacSha256 = Hmac<Sha256>;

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

/// API token authentication provider (`Authorization: Bearer bi_...`).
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
        let trimmed = raw_token.trim();
        // Delegate 3-segment JWTs to OidcAuthProvider if present in the chain.
        if trimmed.split('.').count() == 3 {
            return Ok(None);
        }
        let candidate_hash = hash_token(trimmed);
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

/// OIDC / OAuth2 JWT authentication provider with RBAC claim mapping.
#[derive(Debug, Clone)]
pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    /// Shared secret for HS256 verification (or local/test IdP).
    pub hs256_secret: Option<String>,
    /// Optional PEM public key path for RS256 verification via openssl.
    pub rs256_pubkey_pem: Option<String>,
    /// Claim containing role/group names (default: "roles", falls back to "groups").
    pub roles_claim: String,
}

pub struct OidcAuthProvider {
    cfg: OidcConfig,
}

impl OidcAuthProvider {
    pub fn new(cfg: OidcConfig) -> Self {
        Self { cfg }
    }
}

#[derive(Deserialize)]
struct JwtHeader {
    alg: String,
}

#[derive(Deserialize)]
struct JwtClaims {
    sub: String,
    iss: Option<String>,
    aud: Option<serde_json::Value>,
    exp: Option<i64>,
    name: Option<String>,
    preferred_username: Option<String>,
    #[serde(default)]
    roles: Vec<String>,
    #[serde(default)]
    groups: Vec<String>,
}

#[async_trait]
impl AuthProvider for OidcAuthProvider {
    fn name(&self) -> &'static str {
        "oidc"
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
        let parts: Vec<&str> = raw_token.trim().split('.').collect();
        if parts.len() != 3 {
            return Ok(None);
        }

        let header_bytes = URL_SAFE_NO_PAD
            .decode(parts[0])
            .map_err(|_| AuthError::InvalidCredentials("invalid jwt header encoding".into()))?;
        let header: JwtHeader = serde_json::from_slice(&header_bytes)
            .map_err(|_| AuthError::InvalidCredentials("invalid jwt header json".into()))?;

        let signing_input = format!("{}.{}", parts[0], parts[1]);
        let sig_bytes = URL_SAFE_NO_PAD
            .decode(parts[2])
            .map_err(|_| AuthError::InvalidCredentials("invalid jwt signature encoding".into()))?;

        match header.alg.as_str() {
            "HS256" => {
                let secret = self.cfg.hs256_secret.as_deref().ok_or_else(|| {
                    AuthError::Backend("OIDC HS256 secret not configured".into())
                })?;
                let mut mac = HmacSha256::new_from_slice(secret.as_bytes())
                    .map_err(|e| AuthError::Backend(e.to_string()))?;
                mac.update(signing_input.as_bytes());
                let expected = mac.finalize().into_bytes();
                let valid: bool = expected.as_slice().ct_eq(sig_bytes.as_slice()).into();
                if !valid {
                    return Err(AuthError::InvalidCredentials("jwt signature mismatch".into()));
                }
            }
            "RS256" => {
                let pem = self.cfg.rs256_pubkey_pem.as_deref().ok_or_else(|| {
                    AuthError::Backend("OIDC RS256 public key not configured".into())
                })?;
                verify_rs256_openssl(pem, signing_input.as_bytes(), &sig_bytes).await?;
            }
            other => {
                return Err(AuthError::InvalidCredentials(format!(
                    "unsupported jwt alg '{other}'"
                )));
            }
        }

        let payload_bytes = URL_SAFE_NO_PAD
            .decode(parts[1])
            .map_err(|_| AuthError::InvalidCredentials("invalid jwt payload encoding".into()))?;
        let claims: JwtClaims = serde_json::from_slice(&payload_bytes)
            .map_err(|_| AuthError::InvalidCredentials("invalid jwt payload json".into()))?;

        if let Some(iss) = &claims.iss {
            if iss.trim_end_matches('/') != self.cfg.issuer.trim_end_matches('/') {
                return Err(AuthError::InvalidCredentials("jwt issuer mismatch".into()));
            }
        } else {
            return Err(AuthError::InvalidCredentials("jwt missing iss claim".into()));
        }

        let aud_ok = match &claims.aud {
            Some(serde_json::Value::String(s)) => s == &self.cfg.client_id,
            Some(serde_json::Value::Array(arr)) => arr
                .iter()
                .any(|v| v.as_str() == Some(self.cfg.client_id.as_str())),
            _ => false,
        };
        if !aud_ok {
            return Err(AuthError::InvalidCredentials("jwt audience mismatch".into()));
        }

        let now_ts = Utc::now().timestamp();
        if claims.exp.is_none_or(|exp| exp + 30 < now_ts) {
            return Err(AuthError::InvalidCredentials("jwt token expired".into()));
        }

        let raw_roles: Vec<String> = if self.cfg.roles_claim == "groups" && !claims.groups.is_empty()
        {
            claims.groups
        } else if !claims.roles.is_empty() {
            claims.roles
        } else {
            claims.groups
        };
        let mut roles: Vec<Role> = raw_roles.iter().map(|r| Role::parse_lossy(r)).collect();
        if roles.is_empty() {
            roles.push(Role::Viewer);
        }

        let display_name = claims
            .name
            .or(claims.preferred_username)
            .unwrap_or_else(|| claims.sub.clone());

        Ok(Some(Principal {
            subject: claims.sub,
            display_name,
            roles,
            provider: "oidc".into(),
        }))
    }
}

async fn verify_rs256_openssl(
    pubkey_pem: &str,
    signing_input: &[u8],
    signature: &[u8],
) -> Result<(), AuthError> {
    let tmp = std::env::temp_dir().join(format!("buildit-jwt-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&tmp)
        .await
        .map_err(|e| AuthError::Backend(e.to_string()))?;
    let key_path = tmp.join("pub.pem");
    let data_path = tmp.join("data.bin");
    let sig_path = tmp.join("sig.bin");
    tokio::fs::write(&key_path, pubkey_pem)
        .await
        .map_err(|e| AuthError::Backend(e.to_string()))?;
    tokio::fs::write(&data_path, signing_input)
        .await
        .map_err(|e| AuthError::Backend(e.to_string()))?;
    tokio::fs::write(&sig_path, signature)
        .await
        .map_err(|e| AuthError::Backend(e.to_string()))?;

    let status = tokio::process::Command::new("openssl")
        .args(["dgst", "-sha256", "-verify"])
        .arg(&key_path)
        .arg("-signature")
        .arg(&sig_path)
        .arg(&data_path)
        .status()
        .await
        .map_err(|e| AuthError::Backend(format!("openssl verify failed: {e}")))?;
    let _ = tokio::fs::remove_dir_all(&tmp).await;
    if !status.success() {
        return Err(AuthError::InvalidCredentials(
            "RS256 jwt signature verification failed".into(),
        ));
    }
    Ok(())
}

/// Trusted reverse-proxy SSO / LDAP header authentication provider.
pub struct TrustedHeaderAuthProvider {
    pub user_header: String,
    pub groups_header: String,
}

#[async_trait]
impl AuthProvider for TrustedHeaderAuthProvider {
    fn name(&self) -> &'static str {
        "sso-header"
    }

    async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>, AuthError> {
        let Some(user_val) = headers.get(&self.user_header) else {
            return Ok(None);
        };
        let user = user_val
            .to_str()
            .map_err(|_| AuthError::InvalidCredentials("invalid SSO user header".into()))?
            .trim()
            .to_string();
        if user.is_empty() {
            return Ok(None);
        }
        let mut roles: Vec<Role> = headers
            .get(&self.groups_header)
            .and_then(|v| v.to_str().ok())
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(Role::parse_lossy)
                    .collect()
            })
            .unwrap_or_default();
        if roles.is_empty() {
            roles.push(Role::Viewer);
        }
        Ok(Some(Principal {
            subject: user.clone(),
            display_name: user,
            roles,
            provider: "sso-header".into(),
        }))
    }
}

/// Extract the `buildit_session` cookie value from HTTP `Cookie` header(s).
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for hdr in headers.get_all(http::header::COOKIE) {
        let Ok(raw) = hdr.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some(val) = trimmed.strip_prefix(&format!("{SESSION_COOKIE_NAME}=")) {
                let v = val.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// HttpOnly session cookie authentication provider (`Cookie: buildit_session=bs_...`).
pub struct SessionCookieAuthProvider {
    sessions: Arc<tokio::sync::RwLock<Vec<WebSessionRecord>>>,
}

impl SessionCookieAuthProvider {
    pub fn new(sessions: Arc<tokio::sync::RwLock<Vec<WebSessionRecord>>>) -> Self {
        Self { sessions }
    }
}

#[async_trait]
impl AuthProvider for SessionCookieAuthProvider {
    fn name(&self) -> &'static str {
        "session"
    }

    async fn authenticate(&self, headers: &HeaderMap) -> Result<Option<Principal>, AuthError> {
        let Some(raw) = extract_session_cookie(headers) else {
            return Ok(None);
        };
        let candidate_hash = hash_token(&raw);
        let now = Utc::now();
        let guard = self.sessions.read().await;
        for rec in guard.iter() {
            if rec.expires_at > now
                && candidate_hash.as_bytes().ct_eq(rec.token_hash.as_bytes()).into()
            {
                return Ok(Some(Principal {
                    subject: rec.subject.clone(),
                    display_name: rec.display_name.clone(),
                    roles: rec.roles.clone(),
                    provider: "session".into(),
                }));
            }
        }
        // Return None (not Err) for unknown/expired cookies so explicit Bearer/SSO headers
        // or auth_required=false deployments are never disrupted by stale browser cookies.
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
        is_bootstrap: true,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sign_hs256_jwt(payload: &serde_json::Value, secret: &str) -> String {
        let h = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
        let p = URL_SAFE_NO_PAD.encode(serde_json::to_vec(payload).unwrap());
        let input = format!("{h}.{p}");
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(input.as_bytes());
        let s = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{input}.{s}")
    }

    #[tokio::test]
    async fn oidc_provider_verifies_jwt_and_maps_rbac_roles() {
        let provider = OidcAuthProvider::new(OidcConfig {
            issuer: "https://idp.example.com".into(),
            client_id: "buildit-hub".into(),
            hs256_secret: Some("super-secret-oidc-key".into()),
            rs256_pubkey_pem: None,
            roles_claim: "roles".into(),
        });

        let good_jwt = sign_hs256_jwt(
            &json!({
                "sub": "alice",
                "name": "Alice Dev",
                "iss": "https://idp.example.com",
                "aud": "buildit-hub",
                "exp": Utc::now().timestamp() + 3600,
                "roles": ["maintainer", "builder"]
            }),
            "super-secret-oidc-key",
        );

        let mut headers = HeaderMap::new();
        headers.insert(
            http::header::AUTHORIZATION,
            format!("Bearer {good_jwt}").parse().unwrap(),
        );
        let principal = provider.authenticate(&headers).await.unwrap().unwrap();
        assert_eq!(principal.subject, "alice");
        assert_eq!(principal.provider, "oidc");
        assert!(principal.has_role(Role::Maintainer));
        assert!(principal.has_role(Role::Builder));
        assert!(!principal.has_role(Role::Admin));

        // Expired token must be rejected
        let expired_jwt = sign_hs256_jwt(
            &json!({
                "sub": "alice",
                "iss": "https://idp.example.com",
                "aud": "buildit-hub",
                "exp": Utc::now().timestamp() - 3600,
            }),
            "super-secret-oidc-key",
        );
        headers.insert(
            http::header::AUTHORIZATION,
            format!("Bearer {expired_jwt}").parse().unwrap(),
        );
        assert!(provider.authenticate(&headers).await.is_err());
    }

    #[tokio::test]
    async fn session_cookie_provider_authenticates_active_and_ignores_expired() {
        let now = Utc::now();
        let active_raw = "bs_active_session_token_value";
        let expired_raw = "bs_expired_session_token_value";
        let sessions = Arc::new(tokio::sync::RwLock::new(vec![
            WebSessionRecord {
                id: uuid::Uuid::new_v4(),
                token_hash: hash_token(active_raw),
                subject: "alice".into(),
                display_name: "Alice".into(),
                roles: vec![Role::Maintainer],
                auth_provider: "api-token".into(),
                source_token_id: None,
                created_at: now,
                expires_at: now + chrono::Duration::hours(1),
            },
            WebSessionRecord {
                id: uuid::Uuid::new_v4(),
                token_hash: hash_token(expired_raw),
                subject: "bob".into(),
                display_name: "Bob".into(),
                roles: vec![Role::Admin],
                auth_provider: "api-token".into(),
                source_token_id: None,
                created_at: now - chrono::Duration::hours(2),
                expires_at: now - chrono::Duration::hours(1),
            },
        ]));
        let provider = SessionCookieAuthProvider::new(sessions);

        let mut headers = HeaderMap::new();
        headers.insert(
            http::header::COOKIE,
            format!("other=1; {SESSION_COOKIE_NAME}={active_raw}; theme=light")
                .parse()
                .unwrap(),
        );
        let p = provider.authenticate(&headers).await.unwrap().unwrap();
        assert_eq!(p.subject, "alice");
        assert_eq!(p.provider, "session");
        assert!(p.has_role(Role::Maintainer));

        headers.insert(
            http::header::COOKIE,
            format!("{SESSION_COOKIE_NAME}={expired_raw}")
                .parse()
                .unwrap(),
        );
        assert!(provider.authenticate(&headers).await.unwrap().is_none());
    }
}
