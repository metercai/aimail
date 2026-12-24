#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! M3.4.0 sealed-v1 fixed vectors.

use aimail_protocol::sealed::{
    build_envelope_with_entropy, seal_message_with_entropy, SealAttachmentInput, SealEntropy,
    SealRecipient, SealRequest,
};
use aimail_types::SecurityLevel;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect()
}

fn address_x25519(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let secret =
        *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(seed).unwrap();
    let public = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
    (secret, public)
}

fn recipient(seed: &str, address: &str, kid: &str) -> SealRecipient {
    let seed: [u8; 32] = decode(seed).try_into().unwrap();
    let (_secret, public) = address_x25519(&seed);
    SealRecipient {
        address: address.to_string(),
        public_key: public,
        kid: kid.to_string(),
    }
}

#[test]
fn fixed_vectors_match_the_sealed_implementation() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/sealed_vectors.json")).unwrap();

    let seed: [u8; 32] = decode(fixture["x25519"]["seed_hex"].as_str().unwrap())
        .try_into()
        .unwrap();
    let (secret, public) = address_x25519(&seed);
    assert_eq!(
        hex(&secret),
        fixture["x25519"]["secret_hex"].as_str().unwrap()
    );
    assert_eq!(
        hex(&public),
        fixture["x25519"]["public_hex"].as_str().unwrap()
    );

    let recipients: Vec<SealRecipient> = fixture["envelope_restricted"]["recipients"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            recipient(
                row["seed_hex"].as_str().unwrap(),
                row["address"].as_str().unwrap(),
                row["kid"].as_str().unwrap(),
            )
        })
        .collect();
    let restricted = build_envelope_with_entropy(
        SecurityLevel::Restricted,
        &recipients,
        fixture["envelope_restricted"]["inner_wrapper"]
            .as_str()
            .unwrap()
            .as_bytes(),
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
    assert_eq!(
        restricted.envelope.canonical_json().unwrap(),
        fixture["envelope_restricted"]["envelope_json"]
            .as_str()
            .unwrap()
    );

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
    assert_eq!(
        secret.envelope.canonical_json().unwrap(),
        fixture["envelope_secret_attachment"]["envelope_json"]
            .as_str()
            .unwrap()
    );

    let signed = &fixture["signed_message"];
    let sender = recipient(
        signed["sender_seed_hex"].as_str().unwrap(),
        "alice@example.com",
        "anchor-17",
    );
    let bob = recipient(
        signed["recipient_seed_hex"].as_str().unwrap(),
        "bob@example.com",
        "anchor-34",
    );
    let sign_seed: [u8; 32] = decode(signed["sign_seed_hex"].as_str().unwrap())
        .try_into()
        .unwrap();
    let public = did_sdk::crypto::ed25519::public_key_from_seed(&sign_seed);
    let did = did_sdk::crypto::encode_did_key(&public);
    let sign = |preimage: &[u8]| {
        Ok(did_sdk::crypto::ed25519::sign_with_seed(
            &sign_seed, preimage,
        ))
    };
    let message = seal_message_with_entropy(
        &SealRequest {
            level: SecurityLevel::Restricted,
            from: "alice@example.com",
            did: &did,
            vc: "chain:anchor:test",
            t: 1_700_000_000,
            to: std::slice::from_ref(&bob),
            cc: &[],
            sender: &sender,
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
    assert_eq!(
        message.envelope.canonical_json().unwrap(),
        signed["envelope_json"].as_str().unwrap()
    );
    assert_eq!(
        message.outer_signature_header,
        signed["outer_signature_header"].as_str().unwrap()
    );
    assert_eq!(message.inner_sig, signed["inner_sig"].as_str().unwrap());
    assert_eq!(message.outer_bh, signed["outer_bh"].as_str().unwrap());
    assert_eq!(message.inner_bh, signed["inner_bh"].as_str().unwrap());
    assert_eq!(message.rh, signed["rh"].as_str().unwrap());
    assert_eq!(
        aimail_protocol::mail::base64url_encode(&message.bundles[0]),
        signed["bundle_b64"].as_str().unwrap()
    );
}
