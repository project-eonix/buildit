use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

/// Verify GitHub (`X-Hub-Signature-256: sha256=...`) or Gitea HMAC-SHA256 webhook signature.
pub fn verify_hmac_sha256(secret: &str, payload: &[u8], signature_header: &str) -> bool {
    let sig_hex = signature_header
        .strip_prefix("sha256=")
        .unwrap_or(signature_header)
        .trim();
    let Ok(provided) = hex::decode(sig_hex) else {
        return false;
    };
    let Ok(mut mac) = HmacSha256::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(payload);
    let expected = mac.finalize().into_bytes();
    expected.as_slice().ct_eq(provided.as_slice()).into()
}

/// Verify GitLab (`X-Gitlab-Token`) shared secret with constant-time comparison.
pub fn verify_shared_token(expected: &str, provided: &str) -> bool {
    expected.as_bytes().ct_eq(provided.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_sha256_verification_accepts_valid_and_rejects_tampered() {
        let secret = "buildit-secret";
        let body = br#"{"ref":"refs/heads/main"}"#;
        let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let sig = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));

        assert!(verify_hmac_sha256(secret, body, &sig));
        assert!(!verify_hmac_sha256(secret, br#"{"ref":"refs/heads/evil"}"#, &sig));
        assert!(!verify_hmac_sha256("wrong", body, &sig));
    }
}
