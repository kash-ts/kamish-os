use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Official Kamish plugin signing public keys (hex-encoded Ed25519 32-byte keys).
/// Derived from OpenPGP Ed25519 signing subkey 243947227751F745 (fpr: 70791B31194BA995F4FEBB25243947227751F745).
pub const OFFICIAL_PUBLIC_KEYS_HEX: &[&str] =
    &["b12538acfb6b5843e12a7a782ff1ed25d6f7c97d8dd15d80ef7665fac45244b8"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrustStatus {
    /// Verified Ed25519 signature from an official key in the embedded keyring.
    Trusted,
    /// Unsigned or signed with a key not present in the official keyring.
    Untrusted,
    /// Signature or SHA-256 checksum verification failed (installation blocked).
    Invalid,
}

impl TrustStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Trusted => "trusted",
            Self::Untrusted => "untrusted",
            Self::Invalid => "invalid",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "trusted" => Self::Trusted,
            "invalid" => Self::Invalid,
            _ => Self::Untrusted,
        }
    }

    pub fn label_ru(self) -> &'static str {
        match self {
            Self::Trusted => "Надёжный",
            Self::Untrusted => "Ненадёжный",
            Self::Invalid => "Подпись нарушена",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerificationReport {
    pub status: TrustStatus,
    pub signer_fingerprint: Option<String>,
    pub sha256_actual: String,
    pub reason: String,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn key_fingerprint(public_key_bytes: &[u8]) -> String {
    let digest = sha256_hex(public_key_bytes);
    digest[..16].to_string()
}

/// Verify a plugin payload against optional expected SHA-256, Ed25519 signature (hex),
/// and signer public key (hex). Uses `OFFICIAL_PUBLIC_KEYS_HEX` unless overridden (e.g. in tests).
pub fn verify_plugin_payload(
    payload: &[u8],
    expected_sha256: Option<&str>,
    signature_hex: Option<&str>,
    public_key_hex: Option<&str>,
    official_keys_hex: &[&str],
) -> VerificationReport {
    let actual_sha = sha256_hex(payload);

    if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
        if !actual_sha.eq_ignore_ascii_case(expected) {
            return VerificationReport {
                status: TrustStatus::Invalid,
                signer_fingerprint: None,
                sha256_actual: actual_sha,
                reason: "Контрольная сумма SHA-256 не совпадает".to_string(),
            };
        }
    }

    let sig_hex = match signature_hex.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s,
        None => {
            return VerificationReport {
                status: TrustStatus::Untrusted,
                signer_fingerprint: None,
                sha256_actual: actual_sha,
                reason: "Плагин не подписан".to_string(),
            };
        }
    };

    let sig_bytes = match hex::decode(sig_hex) {
        Ok(b) if b.len() == 64 => b,
        _ => {
            return VerificationReport {
                status: TrustStatus::Invalid,
                signer_fingerprint: None,
                sha256_actual: actual_sha,
                reason: "Некорректный формат Ed25519-подписи".to_string(),
            };
        }
    };
    let sig_arr: [u8; 64] = match sig_bytes.try_into() {
        Ok(a) => a,
        Err(_) => {
            return VerificationReport {
                status: TrustStatus::Invalid,
                signer_fingerprint: None,
                sha256_actual: actual_sha,
                reason: "Некорректная длина подписи".to_string(),
            };
        }
    };
    let signature = Signature::from_bytes(&sig_arr);

    // If an explicit public key is provided, verify against it and check whether it is official.
    if let Some(pk_hex) = public_key_hex.map(str::trim).filter(|s| !s.is_empty()) {
        let pk_bytes = match hex::decode(pk_hex) {
            Ok(b) if b.len() == 32 => b,
            _ => {
                return VerificationReport {
                    status: TrustStatus::Invalid,
                    signer_fingerprint: None,
                    sha256_actual: actual_sha,
                    reason: "Некорректный публичный ключ плагина".to_string(),
                };
            }
        };
        let pk_arr: [u8; 32] = pk_bytes.clone().try_into().unwrap_or([0u8; 32]);
        let Ok(verifying_key) = VerifyingKey::from_bytes(&pk_arr) else {
            return VerificationReport {
                status: TrustStatus::Invalid,
                signer_fingerprint: None,
                sha256_actual: actual_sha,
                reason: "Публичный ключ не является валидным ключом Ed25519".to_string(),
            };
        };

        if verifying_key.verify(payload, &signature).is_err() {
            return VerificationReport {
                status: TrustStatus::Invalid,
                signer_fingerprint: Some(key_fingerprint(&pk_bytes)),
                sha256_actual: actual_sha,
                reason: "Подпись Ed25519 не прошла проверку".to_string(),
            };
        }

        let is_official = official_keys_hex
            .iter()
            .any(|official| official.trim().eq_ignore_ascii_case(pk_hex));
        let fp = key_fingerprint(&pk_bytes);
        if is_official {
            return VerificationReport {
                status: TrustStatus::Trusted,
                signer_fingerprint: Some(fp),
                sha256_actual: actual_sha,
                reason: "Подписано официальным ключом Kamish".to_string(),
            };
        }
        return VerificationReport {
            status: TrustStatus::Untrusted,
            signer_fingerprint: Some(fp),
            sha256_actual: actual_sha,
            reason: "Подпись валидна, но ключ не входит в список доверенных".to_string(),
        };
    }

    // No explicit public key: try every official key in the embedded keyring.
    for official_hex in official_keys_hex {
        let Ok(pk_bytes) = hex::decode(official_hex.trim()) else {
            continue;
        };
        if pk_bytes.len() != 32 {
            continue;
        }
        let Ok(pk_arr) = <[u8; 32]>::try_from(pk_bytes.as_slice()) else {
            continue;
        };
        let Ok(verifying_key) = VerifyingKey::from_bytes(&pk_arr) else {
            continue;
        };
        if verifying_key.verify(payload, &signature).is_ok() {
            return VerificationReport {
                status: TrustStatus::Trusted,
                signer_fingerprint: Some(key_fingerprint(&pk_bytes)),
                sha256_actual: actual_sha,
                reason: "Подписано официальным ключом Kamish".to_string(),
            };
        }
    }

    VerificationReport {
        status: TrustStatus::Invalid,
        signer_fingerprint: None,
        sha256_actual: actual_sha,
        reason: "Подпись не соответствует ни одному официальному ключу".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn unsigned_plugin_is_untrusted() {
        let report = verify_plugin_payload(b"hello", None, None, None, &[]);
        assert_eq!(report.status, TrustStatus::Untrusted);
    }

    #[test]
    fn bad_sha256_is_invalid() {
        let report = verify_plugin_payload(b"hello", Some("0000"), None, None, &[]);
        assert_eq!(report.status, TrustStatus::Invalid);
    }

    #[test]
    fn official_ed25519_signature_is_trusted() {
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let verifying_hex = hex::encode(signing.verifying_key().to_bytes());
        let payload = b"plugin-binary-bytes";
        let sig_hex = hex::encode(signing.sign(payload).to_bytes());

        let report = verify_plugin_payload(
            payload,
            Some(&sha256_hex(payload)),
            Some(&sig_hex),
            Some(&verifying_hex),
            &[verifying_hex.as_str()],
        );
        assert_eq!(report.status, TrustStatus::Trusted);
        assert!(report.signer_fingerprint.is_some());
    }

    #[test]
    fn unknown_valid_signer_is_untrusted() {
        let signing = SigningKey::from_bytes(&[9u8; 32]);
        let verifying_hex = hex::encode(signing.verifying_key().to_bytes());
        let payload = b"community-plugin";
        let sig_hex = hex::encode(signing.sign(payload).to_bytes());

        let report =
            verify_plugin_payload(payload, None, Some(&sig_hex), Some(&verifying_hex), &[]);
        assert_eq!(report.status, TrustStatus::Untrusted);
    }

    #[test]
    fn tampered_payload_fails_signature_check() {
        let signing = SigningKey::from_bytes(&[5u8; 32]);
        let verifying_hex = hex::encode(signing.verifying_key().to_bytes());
        let sig_hex = hex::encode(signing.sign(b"original").to_bytes());

        let report = verify_plugin_payload(
            b"tampered",
            None,
            Some(&sig_hex),
            Some(&verifying_hex),
            &[verifying_hex.as_str()],
        );
        assert_eq!(report.status, TrustStatus::Invalid);
    }
}
