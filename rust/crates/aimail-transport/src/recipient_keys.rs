//! Recipient `keyAgreementPublicKey` resolution from an EmailBinding anchor v2.
//!
//! The sender reads the address's active EmailBinding anchor v2 through the gateway's attested
//! by-email route and verifies the AnchorProof with the Host trust-roots document through
//! did-sdk's default `AnchorVerifier`. There is no separate KeyEncryption anchor or key list: one
//! EmailBinding record yields the DID, the normalized email and the X25519 child public key.

use aimail_host::{HostError, RecipientKeyResolver};
use aimail_protocol::httpsig::fresh_nonce;
use aimail_protocol::recipient_keys::{
    email_binding_lookup_path, verify_email_binding_anchor, RecipientBinding,
};
use aimail_types::{AttestedAnchor, PublicKey};
use did_sdk::{AnchorProofRoots, AnchorRecord};
use serde_json::Value;

use crate::blocking;
use crate::http::HttpConfig;

/// Recipient-key resolver backed by `GET /api/v1/did/anchor/email/:address?nonce=...`.
#[derive(Debug, Clone)]
pub struct GatewayRecipientKeyResolver {
    base_url: String,
    timeout_ms: u64,
    roots: AnchorProofRoots,
}

impl GatewayRecipientKeyResolver {
    /// Build a resolver for one gateway with the Host's verified AnchorProof roots.
    #[must_use]
    pub fn new(base_url: impl Into<String>, timeout_ms: u64, roots: AnchorProofRoots) -> Self {
        Self {
            base_url: base_url.into(),
            timeout_ms,
            roots,
        }
    }

    fn binding(&self, address: &str) -> Result<RecipientBinding, HostError> {
        let address = address.trim().to_ascii_lowercase();
        let nonce = fresh_nonce()
            .ok_or_else(|| HostError::unsupported("kem_no_key: fresh nonce generation failed"))?;
        let path = email_binding_lookup_path(&address, &nonce);
        let reply = blocking::request(
            HttpConfig::new(self.base_url.clone()).with_timeout_ms(self.timeout_ms),
            "GET",
            &path,
            None,
            &[],
        );
        if reply.status != 200 {
            return Err(HostError::unsupported(format!(
                "kem_no_key: EmailBinding lookup failed for {address} (status {})",
                reply.status
            )));
        }
        let attested: AttestedAnchor = serde_json::from_value(Value::Object(reply.fields.clone()))
            .map_err(|_| {
                HostError::unsupported(format!(
                    "kem_no_key: malformed EmailBinding attestation for {address}"
                ))
            })?;
        let record: AnchorRecord =
            aimail_protocol::anchor::anchor_record(&attested).ok_or_else(|| {
                HostError::unsupported(format!(
                    "kem_no_key: malformed EmailBinding anchor for {address}"
                ))
            })?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(u64::MAX);
        verify_email_binding_anchor(
            &address,
            &attested,
            &record.anchor_id,
            &nonce,
            &self.roots,
            now,
        )
        .ok_or_else(|| {
            HostError::unsupported(format!(
                "kem_no_key: no active, verified EmailBinding anchor v2 for {address}"
            ))
        })
    }
}

impl RecipientKeyResolver for GatewayRecipientKeyResolver {
    fn encryption_key(&self, address: &str) -> Result<PublicKey, HostError> {
        let binding = self.binding(address)?;
        Ok(PublicKey {
            algorithm: "x25519".to_string(),
            bytes: binding.key_agreement_public_key_bytes.to_vec(),
        })
    }
}
