#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
use aimail_protocol::sealed::{
    build_envelope_with_entropy, seal_message_with_entropy, SealAttachmentInput, SealEntropy,
    SealRecipient, SealRequest,
};
use aimail_types::SecurityLevel;
use serde_json::json;

fn address_x25519(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let secret =
        *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(seed).unwrap();
    let public = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
    (secret, public)
}

fn recipient(seed: [u8; 32], address: &str) -> SealRecipient {
    let (_secret, public) = address_x25519(&seed);
    SealRecipient {
        address: address.to_string(),
        public_key: public,
        kid: format!("anchor-{}", seed[0]),
    }
}

fn main() {
    let alice = recipient([0x11; 32], "alice@example.com");
    let bob = recipient([0x22; 32], "bob@example.com");
    let recipients = [alice, bob];

    let restricted = build_envelope_with_entropy(
        SecurityLevel::Restricted,
        &recipients,
        b"vector-inner",
        &[],
        Some(&SealEntropy {
            body_keys: vec![[1u8; 32]],
            att_seeds: vec![[2u8; 32]],
            body_nonces: vec![[3u8; 24]],
            slot_secrets: vec![[4u8; 32], [5u8; 32]],
            slot_nonces: vec![[6u8; 24], [7u8; 24]],
            attachment_nonces: Vec::new(),
        }),
    )
    .unwrap();
    let secret = build_envelope_with_entropy(
        SecurityLevel::Secret,
        &recipients,
        b"vector-inner",
        &[SealAttachmentInput {
            name: "q3.pdf".to_string(),
            plaintext: b"payload".to_vec(),
        }],
        Some(&SealEntropy {
            body_keys: vec![[8u8; 32], [9u8; 32]],
            att_seeds: vec![[10u8; 32], [11u8; 32]],
            body_nonces: vec![[12u8; 24], [13u8; 24]],
            slot_secrets: vec![[14u8; 32], [15u8; 32]],
            slot_nonces: vec![[16u8; 24], [17u8; 24]],
            attachment_nonces: vec![vec![[18u8; 24], [19u8; 24]]],
        }),
    )
    .unwrap();

    let alice = recipient([0x11; 32], "alice@example.com");
    let bob = recipient([0x22; 32], "bob@example.com");
    let sign_seed = [9u8; 32];
    let sign_public = did_sdk::crypto::ed25519::public_key_from_seed(&sign_seed);
    let sign_did = did_sdk::crypto::encode_did_key(&sign_public);
    let sign = |preimage: &[u8]| {
        Ok(did_sdk::crypto::ed25519::sign_with_seed(
            &sign_seed, preimage,
        ))
    };
    let signed = seal_message_with_entropy(
        &SealRequest {
            level: SecurityLevel::Restricted,
            from: "alice@example.com",
            did: &sign_did,
            vc: "chain:anchor:test",
            t: 1_700_000_000,
            to: std::slice::from_ref(&bob),
            cc: &[],
            sender: &alice,
            subject: "hi",
            body: "body",
            attachments: &[SealAttachmentInput {
                name: "q3.pdf".to_string(),
                plaintext: b"secret".to_vec(),
            }],
            sign: &sign,
        },
        Some(&SealEntropy {
            body_keys: vec![[1u8; 32]],
            att_seeds: vec![[2u8; 32]],
            body_nonces: vec![[3u8; 24]],
            slot_secrets: vec![[4u8; 32], [5u8; 32]],
            slot_nonces: vec![[6u8; 24], [7u8; 24]],
            attachment_nonces: vec![vec![[8u8; 24]]],
        }),
    )
    .unwrap();

    let (x_secret, x_public) = address_x25519(&[0u8; 32]);
    println!("{}", serde_json::to_string_pretty(&json!({
        "x25519": {
            "seed_hex": "00".repeat(32),
            "secret_hex": hex(&x_secret),
            "public_hex": hex(&x_public)
        },
        "envelope_restricted": {
            "inner_wrapper": "vector-inner",
            "recipients": [
                {"seed_hex": "11".repeat(32), "address": "alice@example.com", "kid": "anchor-17"},
                {"seed_hex": "22".repeat(32), "address": "bob@example.com", "kid": "anchor-34"}
            ],
            "envelope_json": restricted.envelope.canonical_json().unwrap()
        },
        "envelope_secret_attachment": {
            "envelope_json": secret.envelope.canonical_json().unwrap()
        },
        "signed_message": {
            "sign_seed_hex": "09".repeat(32),
            "sender_seed_hex": "11".repeat(32),
            "recipient_seed_hex": "22".repeat(32),
            "envelope_json": signed.envelope.canonical_json().unwrap(),
            "outer_signature_header": signed.outer_signature_header,
            "inner_sig": signed.inner_sig,
            "outer_bh": signed.outer_bh,
            "inner_bh": signed.inner_bh,
            "rh": signed.rh,
            "bundle_b64": aimail_protocol::mail::base64url_encode(&signed.bundles[0])
        }
    })).unwrap());
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
