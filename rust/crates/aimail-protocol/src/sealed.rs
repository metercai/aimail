//! `sealed-v1` byte contract (Q2/Q3/Q12): X25519/HKDF-SHA256/XChaCha20-Poly1305, the canonical
//! envelope JSON, and the four-level encryption rules. No filesystem, network or anchor source.

#![forbid(unsafe_code)]

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    XChaCha20Poly1305, XNonce,
};
use sha2::{Digest, Sha256};

use aimail_types::SecurityLevel;

use crate::mail::{
    base64url_decode, base64url_encode, canonical_from, content_v1_hash, render_header,
    signing_preimage, AttachmentDigest, ContentProjection, DidSignature, SigningObject,
};

const ALG: &str = "x25519-xchacha20poly1305";
const BUNDLE_LEN: usize = 64;

/// Magic prefix of a cross-gateway sealed attachment bundle.
pub const SEALED_ATTACHMENT_MAGIC: &[u8] = b"AIMAIL-SEALED-ATT-v1\n";

/// Header of a sealed attachment bundle (canonical JSON inside the binary frame).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedAttachmentBundleHeader {
    /// Version, 1.
    pub v: u8,
    /// Logical 1-based attachment index.
    pub i: u32,
    /// File name.
    pub name: String,
    /// Ciphertext variants in envelope order.
    pub variants: Vec<SealedAttachmentBundleVariant>,
}

/// One variant length row in a sealed attachment bundle header.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedAttachmentBundleVariant {
    /// Recipient address or `*`.
    pub to: String,
    /// Ciphertext byte length of this variant.
    pub len: u32,
}

/// Parsed sealed attachment bundle (header + raw ciphertext variants).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedAttachmentBundle {
    /// Parsed header.
    pub header: SealedAttachmentBundleHeader,
    /// Ciphertext variants in header order.
    pub variants: Vec<Vec<u8>>,
}

impl SealedAttachmentBundle {
    /// Return the ciphertext for one recipient (`*` is the shared variant).
    #[must_use]
    pub fn variant(&self, to: &str) -> Option<&[u8]> {
        let to = lower(to);
        self.header
            .variants
            .iter()
            .position(|variant| variant.to == to)
            .and_then(|index| self.variants.get(index).map(Vec::as_slice))
    }
}

/// Frame one sealed attachment bundle. The returned bytes are the MIME attachment payload.
pub fn pack_attachment_bundle(
    i: u32,
    name: &str,
    variants: &[(String, Vec<u8>)],
) -> Result<Vec<u8>, SealedError> {
    if i == 0 || name.is_empty() || variants.is_empty() {
        return Err(SealedError::InvalidEnvelope(
            "attachment bundle input".into(),
        ));
    }
    let mut rows = Vec::with_capacity(variants.len());
    for (to, ciphertext) in variants {
        let to = lower(to);
        if to != "*" && to.is_empty() {
            return Err(SealedError::InvalidEnvelope("attachment recipient".into()));
        }
        let len = u32::try_from(ciphertext.len())
            .map_err(|_| SealedError::InvalidEnvelope("attachment variant too large".into()))?;
        rows.push(SealedAttachmentBundleVariant { to, len });
    }
    let header = SealedAttachmentBundleHeader {
        v: 1,
        i,
        name: name.to_string(),
        variants: rows,
    };
    let value = serde_json::to_value(&header)
        .map_err(|_| SealedError::InvalidEnvelope("attachment header json".into()))?;
    let header_json = serde_json::to_string(&canonical_value(value))
        .map_err(|_| SealedError::InvalidEnvelope("attachment header json".into()))?;
    let header_len = u32::try_from(header_json.len())
        .map_err(|_| SealedError::InvalidEnvelope("attachment header too large".into()))?;
    let mut out = Vec::new();
    out.extend_from_slice(SEALED_ATTACHMENT_MAGIC);
    out.extend_from_slice(&header_len.to_be_bytes());
    out.extend_from_slice(header_json.as_bytes());
    for (_, ciphertext) in variants {
        out.extend_from_slice(ciphertext);
    }
    Ok(out)
}

/// Strictly parse a sealed attachment bundle and validate the declared lengths.
pub fn parse_attachment_bundle(bytes: &[u8]) -> Result<SealedAttachmentBundle, SealedError> {
    let magic_len = SEALED_ATTACHMENT_MAGIC.len();
    if bytes.len() < magic_len + 4 || &bytes[..magic_len] != SEALED_ATTACHMENT_MAGIC {
        return Err(SealedError::InvalidEnvelope(
            "attachment bundle magic".into(),
        ));
    }
    let header_len = u32::from_be_bytes(
        bytes[magic_len..magic_len + 4]
            .try_into()
            .map_err(|_| SealedError::InvalidEnvelope("attachment header length".into()))?,
    ) as usize;
    let header_start = magic_len + 4;
    let header_end = header_start
        .checked_add(header_len)
        .ok_or_else(|| SealedError::InvalidEnvelope("attachment header length".into()))?;
    if header_end > bytes.len() {
        return Err(SealedError::InvalidEnvelope(
            "attachment header truncated".into(),
        ));
    }
    let header: SealedAttachmentBundleHeader =
        serde_json::from_slice(&bytes[header_start..header_end])
            .map_err(|error| SealedError::InvalidEnvelope(error.to_string()))?;
    if header.v != 1 || header.i == 0 || header.name.is_empty() || header.variants.is_empty() {
        return Err(SealedError::InvalidEnvelope(
            "attachment bundle header".into(),
        ));
    }
    let mut variants = Vec::with_capacity(header.variants.len());
    let mut cursor = header_end;
    for row in &header.variants {
        if row.to != "*" && row.to != lower(&row.to) {
            return Err(SealedError::InvalidEnvelope(
                "attachment variant recipient".into(),
            ));
        }
        let end = cursor
            .checked_add(row.len as usize)
            .ok_or_else(|| SealedError::InvalidEnvelope("attachment variant length".into()))?;
        if end > bytes.len() {
            return Err(SealedError::InvalidEnvelope(
                "attachment payload truncated".into(),
            ));
        }
        variants.push(bytes[cursor..end].to_vec());
        cursor = end;
    }
    if cursor != bytes.len() {
        return Err(SealedError::InvalidEnvelope(
            "attachment payload trailing bytes".into(),
        ));
    }
    Ok(SealedAttachmentBundle { header, variants })
}

/// Outer `Content-v1` projection for a sealed envelope: `enc=sealed-v1`, raw envelope SHA-256,
/// zero attachment rows. No body normalization is applied to the envelope bytes.
pub fn sealed_outer_content_v1(
    subject: &str,
    envelope_bytes: &[u8],
) -> Result<Vec<u8>, SealedError> {
    if subject.contains(['\n', '\r']) {
        return Err(SealedError::InvalidEnvelope(
            "subject contains CR/LF".into(),
        ));
    }
    let first = crate::render_content_v1_first_line(crate::ContentEncoding::SealedV1);
    Ok(format!(
        "{first}\n{subject}\nsha256:{}\n0\n",
        sha256_hex(envelope_bytes)
    )
    .into_bytes())
}

/// `sealed-v1` byte/crypto failure. The caller maps these to the protocol's `Reason` words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealedError {
    /// Envelope shape/version/field validation failed.
    InvalidEnvelope(String),
    /// A public or symmetric key has the wrong length or is unusable.
    InvalidKey,
    /// X25519 produced the all-zero low-order shared secret.
    LowOrder,
    /// AEAD encryption or decryption failed.
    Crypto,
    /// A base64url field was malformed.
    BadEncoding,
}

impl std::fmt::Display for SealedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidEnvelope(detail) => write!(f, "invalid sealed envelope: {detail}"),
            Self::InvalidKey => write!(f, "invalid sealed key"),
            Self::LowOrder => write!(f, "low-order X25519 shared secret"),
            Self::Crypto => write!(f, "sealed AEAD failure"),
            Self::BadEncoding => write!(f, "invalid sealed base64url"),
        }
    }
}

impl std::error::Error for SealedError {}

/// X25519 public key for a raw 32-byte secret scalar.
#[must_use]
pub fn x25519_public_from_secret(secret: &[u8; 32]) -> [u8; 32] {
    x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*secret)).to_bytes()
}

fn x25519_shared(secret: &[u8; 32], public: &[u8; 32]) -> Result<[u8; 32], SealedError> {
    let shared = x25519_dalek::StaticSecret::from(*secret)
        .diffie_hellman(&x25519_dalek::PublicKey::from(*public));
    let bytes = shared.to_bytes();
    if bytes.iter().all(|byte| *byte == 0) {
        return Err(SealedError::LowOrder);
    }
    Ok(bytes)
}

#[allow(clippy::expect_used)] // HKDF output length is a compile-time constant.
fn hkdf32(ikm: &[u8], salt: &[u8], info: &[u8]) -> [u8; 32] {
    let hkdf = hkdf::Hkdf::<Sha256>::new(Some(salt), ikm);
    let mut out = [0u8; 32];
    hkdf.expand(info, &mut out)
        .expect("32-byte HKDF output is valid");
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn random_bytes<const N: usize>() -> Result<[u8; N], SealedError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| SealedError::Crypto)?;
    Ok(bytes)
}

fn lower(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// One KEM slot in the canonical envelope JSON (`to/kid/epk/n/wk`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedSlot {
    /// Recipient address.
    pub to: String,
    /// EmailBinding anchor v2 id (the claimed keyAgreement holder).
    pub kid: String,
    /// Base64url(no padding) ephemeral X25519 public key.
    pub epk: String,
    /// Base64url(no padding) 24-byte nonce.
    pub n: String,
    /// Base64url(no padding) wrapped 64-byte bundle.
    pub wk: String,
}

/// One body ciphertext in the canonical envelope JSON.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedBody {
    /// Recipient address or `*` for a shared level.
    pub to: String,
    /// Base64url(no padding) 24-byte nonce.
    pub n: String,
    /// Base64url(no padding) ciphertext.
    pub ct: String,
}

/// One attachment bundle variant row.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedVariant {
    /// Recipient address or `*`.
    pub to: String,
    /// Base64url(no padding) 24-byte nonce.
    pub n: String,
    /// `sha256:<64hex>` of this variant's ciphertext bytes.
    pub ct_hash: String,
}

/// One logical attachment bundle in the canonical envelope JSON.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedAttachment {
    /// 1-based attachment index.
    pub i: u32,
    /// File name (metadata is visible by design).
    pub name: String,
    /// `sha256:<64hex>` of the whole sealed bundle bytes.
    pub bundle_hash: String,
    /// Ciphertext variants in header order.
    pub variants: Vec<SealedVariant>,
}

/// The canonical `sealed-v1` envelope (outer body bytes).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SealedEnvelope {
    /// Envelope version, currently 1.
    pub v: u8,
    /// Algorithm identifier.
    pub alg: String,
    /// Sealed level (`restricted`/`confidential`/`secret`).
    pub level: SecurityLevel,
    /// One slot per recipient (including the sender's own address).
    pub slots: Vec<SealedSlot>,
    /// One or more body ciphertexts.
    pub bodies: Vec<SealedBody>,
    /// Logical attachment bundles.
    pub attachments: Vec<SealedAttachment>,
}

impl SealedEnvelope {
    /// Validate the structural invariants of the v1 envelope.
    pub fn validate(&self) -> Result<(), SealedError> {
        if self.v != 1 || self.alg != ALG {
            return Err(SealedError::InvalidEnvelope("version or algorithm".into()));
        }
        if self.level == SecurityLevel::Plain {
            return Err(SealedError::InvalidEnvelope(
                "sealed envelope cannot be plain".into(),
            ));
        }
        if self.slots.is_empty() || self.bodies.is_empty() {
            return Err(SealedError::InvalidEnvelope(
                "slots/bodies are empty".into(),
            ));
        }
        for slot in &self.slots {
            if slot.to != lower(&slot.to) || slot.kid.trim().is_empty() {
                return Err(SealedError::InvalidEnvelope("slot recipient/kid".into()));
            }
            decode_exact(&slot.epk, 32)?;
            decode_exact(&slot.n, 24)?;
            decode_exact(&slot.wk, 80)?;
        }
        for body in &self.bodies {
            decode_exact(&body.n, 24)?;
            if body.ct.is_empty() || base64url_decode(&body.ct).is_none() {
                return Err(SealedError::InvalidEnvelope("body ciphertext".into()));
            }
        }
        for attachment in &self.attachments {
            if attachment.i == 0 || attachment.name.is_empty() || attachment.variants.is_empty() {
                return Err(SealedError::InvalidEnvelope("attachment".into()));
            }
            if !attachment.bundle_hash.starts_with("sha256:") {
                return Err(SealedError::InvalidEnvelope(
                    "attachment bundle hash".into(),
                ));
            }
            for variant in &attachment.variants {
                if variant.to != "*" && variant.to != lower(&variant.to) {
                    return Err(SealedError::InvalidEnvelope("attachment recipient".into()));
                }
                decode_exact(&variant.n, 24)?;
                if !variant.ct_hash.starts_with("sha256:") {
                    return Err(SealedError::InvalidEnvelope("attachment ct hash".into()));
                }
            }
        }
        Ok(())
    }

    /// Canonical UTF-8 JSON: object keys sorted bytewise, compact separators, no floats.
    pub fn canonical_json(&self) -> Result<String, SealedError> {
        self.validate()?;
        let value =
            serde_json::to_value(self).map_err(|_| SealedError::InvalidEnvelope("json".into()))?;
        serde_json::to_string(&canonical_value(value))
            .map_err(|_| SealedError::InvalidEnvelope("json".into()))
    }

    /// Parse raw envelope bytes strictly (unknown fields are denied by serde).
    pub fn parse(bytes: &[u8]) -> Result<Self, SealedError> {
        let envelope: Self = serde_json::from_slice(bytes)
            .map_err(|error| SealedError::InvalidEnvelope(error.to_string()))?;
        envelope.validate()?;
        Ok(envelope)
    }
}

fn canonical_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sorted: Vec<(String, serde_json::Value)> = map
                .into_iter()
                .map(|(key, value)| (key, canonical_value(value)))
                .collect();
            sorted.sort_by(|left, right| left.0.as_bytes().cmp(right.0.as_bytes()));
            let mut out = serde_json::Map::new();
            for (key, value) in sorted {
                out.insert(key, value);
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(canonical_value).collect())
        }
        other => other,
    }
}

fn decode_exact(value: &str, len: usize) -> Result<Vec<u8>, SealedError> {
    let bytes = base64url_decode(value).ok_or(SealedError::BadEncoding)?;
    if bytes.len() != len {
        return Err(SealedError::InvalidEnvelope(format!(
            "expected {len} bytes, got {}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Derive an attachment's key from the 32-byte attachment seed.
#[must_use]
pub fn attachment_key(att_seed: &[u8; 32], i: u32) -> [u8; 32] {
    hkdf32(att_seed, &[], format!("aimail-att-v1\n{i}").as_bytes())
}

/// Wrap a 64-byte body/attachment key bundle into one recipient slot.
pub fn wrap_slot_with(
    recipient_public: &[u8; 32],
    to: &str,
    kid: &str,
    bundle: &[u8; BUNDLE_LEN],
    ephemeral_secret: &[u8; 32],
    nonce: &[u8; 24],
) -> Result<SealedSlot, SealedError> {
    let to = lower(to);
    if to.is_empty() || kid.is_empty() {
        return Err(SealedError::InvalidEnvelope("slot to/kid".into()));
    }
    let epk = x25519_public_from_secret(ephemeral_secret);
    let shared = x25519_shared(ephemeral_secret, recipient_public)?;
    let mut salt = Vec::with_capacity(64);
    salt.extend_from_slice(&epk);
    salt.extend_from_slice(recipient_public);
    let wrap_key = hkdf32(&shared, &salt, b"aimail-slot-v1");
    let epk_b64 = base64url_encode(&epk);
    let nonce_b64 = base64url_encode(nonce);
    let aad = format!("aimail-slot-v1\n{to}\n{kid}\n{epk_b64}\n{nonce_b64}");
    let cipher =
        XChaCha20Poly1305::new_from_slice(&wrap_key).map_err(|_| SealedError::InvalidKey)?;
    let wk = cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: bundle,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)?;
    Ok(SealedSlot {
        to,
        kid: kid.to_string(),
        epk: epk_b64,
        n: nonce_b64,
        wk: base64url_encode(&wk),
    })
}

/// Wrap with fresh CSPRNG ephemeral secret and nonce.
pub fn wrap_slot(
    recipient_public: &[u8; 32],
    to: &str,
    kid: &str,
    bundle: &[u8; BUNDLE_LEN],
) -> Result<SealedSlot, SealedError> {
    wrap_slot_with(
        recipient_public,
        to,
        kid,
        bundle,
        &random_bytes::<32>()?,
        &random_bytes::<24>()?,
    )
}

/// Unwrap one slot after checking it is addressed to `expected_to` and `expected_kid`.
///
/// The caller supplies the X25519 shared secret and recipient public key obtained through the
/// KeyVault's `x25519_agree`/`public_key` operations. This function never sees a private key.
pub fn unwrap_slot(
    slot: &SealedSlot,
    shared_secret: &[u8; 32],
    recipient_public: &[u8; 32],
    expected_to: &str,
    expected_kid: &str,
) -> Result<[u8; BUNDLE_LEN], SealedError> {
    let expected_to = lower(expected_to);
    if slot.to != expected_to || slot.kid != expected_kid {
        return Err(SealedError::InvalidEnvelope(
            "slot recipient/kid mismatch".into(),
        ));
    }
    let epk: [u8; 32] = decode_exact(&slot.epk, 32)?
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let nonce: [u8; 24] = decode_exact(&slot.n, 24)?
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let wk = decode_exact(&slot.wk, 80)?;
    let mut salt = Vec::with_capacity(64);
    salt.extend_from_slice(&epk);
    salt.extend_from_slice(recipient_public);
    let wrap_key = hkdf32(shared_secret, &salt, b"aimail-slot-v1");
    let aad = format!(
        "aimail-slot-v1\n{}\n{}\n{}\n{}",
        slot.to, slot.kid, slot.epk, slot.n
    );
    let cipher =
        XChaCha20Poly1305::new_from_slice(&wrap_key).map_err(|_| SealedError::InvalidKey)?;
    let plain = cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &wk,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)?;
    plain
        .try_into()
        .map_err(|_| SealedError::InvalidEnvelope("bundle length".into()))
}

/// Encrypt one body inner wrapper.
pub fn encrypt_body_with(
    body_key: &[u8; 32],
    to: &str,
    level: SecurityLevel,
    nonce: &[u8; 24],
    inner_wrapper: &[u8],
) -> Result<SealedBody, SealedError> {
    let to = lower(to);
    let aad = format!("aimail-body-v1\n{}\n{to}", level.as_str());
    let cipher =
        XChaCha20Poly1305::new_from_slice(body_key).map_err(|_| SealedError::InvalidKey)?;
    let ct = cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: inner_wrapper,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)?;
    Ok(SealedBody {
        to,
        n: base64url_encode(nonce),
        ct: base64url_encode(&ct),
    })
}

/// Decrypt one body inner wrapper.
pub fn decrypt_body(
    body_key: &[u8; 32],
    level: SecurityLevel,
    body: &SealedBody,
) -> Result<Vec<u8>, SealedError> {
    let nonce: [u8; 24] = decode_exact(&body.n, 24)?
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let ct = base64url_decode(&body.ct).ok_or(SealedError::BadEncoding)?;
    let aad = format!("aimail-body-v1\n{}\n{}", level.as_str(), body.to);
    let cipher =
        XChaCha20Poly1305::new_from_slice(body_key).map_err(|_| SealedError::InvalidKey)?;
    cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)
}

/// Encrypt one attachment plaintext; returns `(base64url ciphertext, sha256 hash)`.
pub fn encrypt_attachment_with(
    att_seed: &[u8; 32],
    i: u32,
    name: &str,
    to: &str,
    nonce: &[u8; 24],
    plaintext: &[u8],
) -> Result<(String, String), SealedError> {
    let to = lower(to);
    let key = attachment_key(att_seed, i);
    let aad = format!("aimail-att-v1\n{i}\n{name}\n{to}");
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| SealedError::InvalidKey)?;
    let ct = cipher
        .encrypt(
            XNonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)?;
    Ok((base64url_encode(&ct), format!("sha256:{}", sha256_hex(&ct))))
}

/// Decrypt one attachment variant.
pub fn decrypt_attachment(
    att_seed: &[u8; 32],
    i: u32,
    name: &str,
    to: &str,
    nonce_b64: &str,
    ciphertext_b64: &str,
) -> Result<Vec<u8>, SealedError> {
    let to = lower(to);
    let nonce: [u8; 24] = decode_exact(nonce_b64, 24)?
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let ct = base64url_decode(ciphertext_b64).ok_or(SealedError::BadEncoding)?;
    let key = attachment_key(att_seed, i);
    let aad = format!("aimail-att-v1\n{i}\n{name}\n{to}");
    let cipher = XChaCha20Poly1305::new_from_slice(&key).map_err(|_| SealedError::InvalidKey)?;
    cipher
        .decrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| SealedError::Crypto)
}

/// One recipient's published EmailBinding anchor v2 keyAgreementPublicKey.
#[derive(Debug, Clone)]
pub struct SealRecipient {
    /// Lower-case address.
    pub address: String,
    /// 32-byte X25519 public key.
    pub public_key: [u8; 32],
    /// EmailBinding anchor v2 id (the claimed keyAgreement holder).
    pub kid: String,
}

/// One plaintext attachment to seal.
#[derive(Debug, Clone)]
pub struct SealAttachmentInput {
    /// File name.
    pub name: String,
    /// Plaintext bytes.
    pub plaintext: Vec<u8>,
}

/// Result of building a sealed envelope before its outer DID signature.
#[derive(Debug, Clone)]
pub struct BuiltSealedEnvelope {
    /// Canonical envelope (its outer signature is still the caller's job).
    pub envelope: SealedEnvelope,
    /// Attachment bundles in envelope order (each is one MIME attachment payload).
    pub bundles: Vec<Vec<u8>>,
}

/// Optional deterministic entropy for M3.4 vectors. Every list length is validated against the
/// level's shared/per-recipient shape.
#[derive(Debug, Clone, Default)]
pub struct SealEntropy {
    /// Body keys (one for restricted, one per recipient otherwise).
    pub body_keys: Vec<[u8; 32]>,
    /// Attachment seeds (one shared, or one per recipient for secret).
    pub att_seeds: Vec<[u8; 32]>,
    /// Body nonces (one for restricted, one per recipient otherwise).
    pub body_nonces: Vec<[u8; 24]>,
    /// Ephemeral X25519 secrets (one per recipient slot).
    pub slot_secrets: Vec<[u8; 32]>,
    /// Slot nonces (one per recipient slot).
    pub slot_nonces: Vec<[u8; 24]>,
    /// Attachment nonces: `[attachment][variant]`.
    pub attachment_nonces: Vec<Vec<[u8; 24]>>,
}

fn pick32(
    entropy: Option<&SealEntropy>,
    field: fn(&SealEntropy) -> &Vec<[u8; 32]>,
    index: usize,
) -> Result<[u8; 32], SealedError> {
    if let Some(entropy) = entropy {
        field(entropy)
            .get(index)
            .copied()
            .ok_or_else(|| SealedError::InvalidEnvelope("entropy length".into()))
    } else {
        random_bytes::<32>()
    }
}

fn pick24(
    entropy: Option<&SealEntropy>,
    field: fn(&SealEntropy) -> &Vec<[u8; 24]>,
    index: usize,
) -> Result<[u8; 24], SealedError> {
    if let Some(entropy) = entropy {
        field(entropy)
            .get(index)
            .copied()
            .ok_or_else(|| SealedError::InvalidEnvelope("entropy length".into()))
    } else {
        random_bytes::<24>()
    }
}

/// Build one `restricted`/`confidential`/`secret` envelope and its attachment bundles.
///
/// `recipients` must include the sender's own address. `inner_wrapper` is the same plaintext
/// inner wrapper for every body ciphertext; the caller signs it once and supplies the bytes.
pub fn build_envelope(
    level: SecurityLevel,
    recipients: &[SealRecipient],
    inner_wrapper: &[u8],
    attachments: &[SealAttachmentInput],
) -> Result<BuiltSealedEnvelope, SealedError> {
    build_envelope_with_entropy(level, recipients, inner_wrapper, attachments, None)
}

/// Same as [`build_envelope`], with fixed entropy for reproducible vectors.
pub fn build_envelope_with_entropy(
    level: SecurityLevel,
    recipients: &[SealRecipient],
    inner_wrapper: &[u8],
    attachments: &[SealAttachmentInput],
    entropy: Option<&SealEntropy>,
) -> Result<BuiltSealedEnvelope, SealedError> {
    if !level.is_sealed() {
        return Err(SealedError::InvalidEnvelope(
            "plain is not a sealed envelope".into(),
        ));
    }
    if recipients.is_empty() || recipients.len() > 1024 {
        return Err(SealedError::InvalidEnvelope("recipient count".into()));
    }
    let mut normalized: Vec<SealRecipient> = Vec::with_capacity(recipients.len());
    for recipient in recipients {
        let address = lower(&recipient.address);
        if address.is_empty() || recipient.kid.is_empty() {
            return Err(SealedError::InvalidEnvelope("recipient address/kid".into()));
        }
        if normalized
            .iter()
            .any(|existing| existing.address == address)
        {
            return Err(SealedError::InvalidEnvelope("duplicate recipient".into()));
        }
        normalized.push(SealRecipient {
            address,
            public_key: recipient.public_key,
            kid: recipient.kid.clone(),
        });
    }

    if let Some(entropy) = entropy {
        let n = normalized.len();
        let bodies_expected = if level == SecurityLevel::Restricted {
            1
        } else {
            n
        };
        let seeds_expected = if level == SecurityLevel::Secret { n } else { 1 };
        if entropy.body_keys.len() != bodies_expected
            || entropy.att_seeds.len() != seeds_expected
            || entropy.body_nonces.len() != bodies_expected
            || entropy.slot_secrets.len() != n
            || entropy.slot_nonces.len() != n
            || entropy.attachment_nonces.len() != attachments.len()
        {
            return Err(SealedError::InvalidEnvelope("entropy length".into()));
        }
        let variants = if level == SecurityLevel::Secret { n } else { 1 };
        if entropy
            .attachment_nonces
            .iter()
            .any(|nonces| nonces.len() != variants)
        {
            return Err(SealedError::InvalidEnvelope(
                "entropy attachment nonces".into(),
            ));
        }
    }

    let mut shared_att_seed: Option<[u8; 32]> = None;
    let mut body_keys: Vec<Result<[u8; 32], SealedError>> = Vec::new();
    let mut att_seeds: Vec<Result<[u8; 32], SealedError>> = Vec::new();
    let mut bodies = Vec::new();
    for (index, recipient) in normalized.iter().enumerate() {
        let body_key = if level == SecurityLevel::Restricted {
            if body_keys.is_empty() {
                let key = pick32(entropy, |entropy| &entropy.body_keys, 0)?;
                body_keys.push(Ok(key));
                key
            } else {
                body_keys[0].clone()?
            }
        } else {
            let key = pick32(entropy, |entropy| &entropy.body_keys, index)?;
            body_keys.push(Ok(key));
            key
        };
        if level == SecurityLevel::Secret {
            att_seeds.push(Ok(pick32(entropy, |entropy| &entropy.att_seeds, index)?));
        } else if shared_att_seed.is_none() {
            shared_att_seed = Some(pick32(entropy, |entropy| &entropy.att_seeds, 0)?);
        }
        if level != SecurityLevel::Restricted || index == 0 {
            let body = encrypt_body_with(
                &body_key,
                if level == SecurityLevel::Restricted {
                    "*"
                } else {
                    &recipient.address
                },
                level,
                &pick24(
                    entropy,
                    |entropy| &entropy.body_nonces,
                    if level == SecurityLevel::Restricted {
                        0
                    } else {
                        index
                    },
                )?,
                inner_wrapper,
            )?;
            bodies.push(body);
        }
    }

    let mut slots = Vec::with_capacity(normalized.len());
    for (index, recipient) in normalized.iter().enumerate() {
        let body_key = if level == SecurityLevel::Restricted {
            body_keys[0].clone()?
        } else {
            body_keys[index].clone()?
        };
        let att_seed = if level == SecurityLevel::Secret {
            att_seeds[index].clone()?
        } else {
            shared_att_seed.ok_or_else(|| {
                SealedError::InvalidEnvelope("shared attachment seed missing".into())
            })?
        };
        let bundle: [u8; BUNDLE_LEN] = [body_key.as_slice(), att_seed.as_slice()]
            .concat()
            .try_into()
            .map_err(|_| SealedError::InvalidEnvelope("bundle length".into()))?;
        slots.push(wrap_slot_with(
            &recipient.public_key,
            &recipient.address,
            &recipient.kid,
            &bundle,
            &pick32(entropy, |entropy| &entropy.slot_secrets, index)?,
            &pick24(entropy, |entropy| &entropy.slot_nonces, index)?,
        )?);
    }

    let mut sealed_attachments = Vec::with_capacity(attachments.len());
    let mut bundles_out = Vec::with_capacity(attachments.len());
    for (index, attachment) in attachments.iter().enumerate() {
        let i = u32::try_from(index + 1)
            .map_err(|_| SealedError::InvalidEnvelope("too many attachments".into()))?;
        let mut ciphertexts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut rows = Vec::new();
        if level == SecurityLevel::Secret {
            for (recipient_index, recipient) in normalized.iter().enumerate() {
                let att_seed = att_seeds[recipient_index].clone()?;
                let nonce = match entropy {
                    Some(entropy) => entropy
                        .attachment_nonces
                        .get(index)
                        .and_then(|nonces| nonces.get(recipient_index))
                        .copied()
                        .ok_or_else(|| {
                            SealedError::InvalidEnvelope("entropy attachment nonces".into())
                        })?,
                    None => random_bytes::<24>()?,
                };
                let (ct_b64, ct_hash) = encrypt_attachment_with(
                    &att_seed,
                    i,
                    &attachment.name,
                    &recipient.address,
                    &nonce,
                    &attachment.plaintext,
                )?;
                let ciphertext = base64url_decode(&ct_b64).ok_or(SealedError::BadEncoding)?;
                ciphertexts.push((recipient.address.clone(), ciphertext));
                rows.push(SealedVariant {
                    to: recipient.address.clone(),
                    n: base64url_encode(&nonce),
                    ct_hash,
                });
            }
        } else {
            let att_seed = shared_att_seed.ok_or_else(|| {
                SealedError::InvalidEnvelope("shared attachment seed missing".into())
            })?;
            let nonce = match entropy {
                Some(entropy) => entropy
                    .attachment_nonces
                    .get(index)
                    .and_then(|nonces| nonces.first())
                    .copied()
                    .ok_or_else(|| {
                        SealedError::InvalidEnvelope("entropy attachment nonces".into())
                    })?,
                None => random_bytes::<24>()?,
            };
            let (ct_b64, ct_hash) = encrypt_attachment_with(
                &att_seed,
                i,
                &attachment.name,
                "*",
                &nonce,
                &attachment.plaintext,
            )?;
            let ciphertext = base64url_decode(&ct_b64).ok_or(SealedError::BadEncoding)?;
            ciphertexts.push(("*".to_string(), ciphertext));
            rows.push(SealedVariant {
                to: "*".to_string(),
                n: base64url_encode(&nonce),
                ct_hash,
            });
        }
        let bundle = pack_attachment_bundle(i, &attachment.name, &ciphertexts)?;
        let bundle_hash = format!("sha256:{}", sha256_hex(&bundle));
        bundles_out.push(bundle);
        sealed_attachments.push(SealedAttachment {
            i,
            name: attachment.name.clone(),
            bundle_hash,
            variants: rows,
        });
    }

    let envelope = SealedEnvelope {
        v: 1,
        alg: ALG.to_string(),
        level,
        slots,
        bodies,
        attachments: sealed_attachments,
    };
    envelope.validate()?;
    Ok(BuiltSealedEnvelope {
        envelope,
        bundles: bundles_out,
    })
}

/// Inputs for one signed sealed message.
pub struct SealRequest<'a> {
    /// Explicit security level (restricted/confidential/secret).
    pub level: SecurityLevel,
    /// Sender (From) addr-spec.
    pub from: &'a str,
    /// Sender's mail-signing DID.
    pub did: &'a str,
    /// `chain:<anchor_id>` for the sender's current EmailBinding.
    pub vc: &'a str,
    /// Signing timestamp (Unix seconds).
    pub t: i64,
    /// To recipients.
    pub to: &'a [SealRecipient],
    /// Cc recipients.
    pub cc: &'a [SealRecipient],
    /// Sender's own recipient entry (always gets a slot).
    pub sender: &'a SealRecipient,
    /// Subject.
    pub subject: &'a str,
    /// Signed body (with the agent tail).
    pub body: &'a str,
    /// Attachments.
    pub attachments: &'a [SealAttachmentInput],
    /// Ed25519 signer for the seven-line object (inner and outer); errors abort the seal.
    pub sign: SealSigner<'a>,
}

/// A fully signed sealed message (outer signature header + envelope bytes).
#[derive(Debug, Clone)]
pub struct SealedMessage {
    /// The envelope object.
    pub envelope: SealedEnvelope,
    /// Canonical envelope bytes (message body).
    pub envelope_bytes: Vec<u8>,
    /// One MIME payload per logical attachment.
    pub bundles: Vec<Vec<u8>>,
    /// Full `DID-Signature: ...` header for the outer signed object.
    pub outer_signature_header: String,
    /// Inner DID-Signature header value (without the header name).
    pub inner_sig: String,
    /// Outer `bh` value.
    pub outer_bh: String,
    /// Inner `bh` value.
    pub inner_bh: String,
    /// Recipient-set hash used by both signatures.
    pub rh: String,
}

#[derive(serde::Serialize)]
struct InnerWrapper<'a> {
    v: u8,
    body: &'a str,
    inner_sig: &'a str,
}

#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecodedInnerWrapper {
    v: u8,
    body: String,
    inner_sig: String,
}

type SealSigner<'a> = &'a dyn Fn(&[u8]) -> Result<Vec<u8>, String>;

#[allow(clippy::too_many_arguments)] // The signature fields are the seven-line object's fields.
fn sign_header(
    did: &str,
    from: &str,
    t: i64,
    vc: &str,
    bh: &str,
    rh: &str,
    sign: SealSigner<'_>,
    extra: std::collections::BTreeMap<String, String>,
) -> Result<String, SealedError> {
    let object = SigningObject {
        did,
        from,
        t,
        vc,
        bh,
        rh,
    };
    let preimage = signing_preimage(&object)
        .map_err(|_| SealedError::InvalidEnvelope("signing preimage".into()))?;
    let signature = sign(&preimage).map_err(|_| SealedError::Crypto)?;
    let s = base64url_encode(&signature);
    let header = DidSignature {
        v: 1,
        did: did.to_string(),
        t,
        s,
        vc: vc.to_string(),
        bh: bh.to_string(),
        rh: rh.to_string(),
        extra,
    };
    render_header(&header).map_err(|_| SealedError::InvalidEnvelope("signature header".into()))
}

/// Build a full sealed message: inner signatures, envelope, outer signature.
pub fn seal_message(request: &SealRequest<'_>) -> Result<SealedMessage, SealedError> {
    seal_message_with_entropy(request, None)
}

/// Same as [`seal_message`], with fixed envelope entropy for signed vectors.
pub fn seal_message_with_entropy(
    request: &SealRequest<'_>,
    entropy: Option<&SealEntropy>,
) -> Result<SealedMessage, SealedError> {
    if !request.level.is_sealed() {
        return Err(SealedError::InvalidEnvelope("plain is not sealed".into()));
    }
    let from = canonical_from(request.from)
        .map_err(|_| SealedError::InvalidEnvelope("bad From".into()))?;
    let mut recipients: Vec<SealRecipient> = Vec::new();
    for recipient in request
        .to
        .iter()
        .chain(request.cc.iter())
        .chain(std::iter::once(request.sender))
    {
        let address = lower(&recipient.address);
        if address.is_empty() || recipient.kid.is_empty() {
            return Err(SealedError::InvalidEnvelope("recipient address/kid".into()));
        }
        if let Some(existing) = recipients
            .iter()
            .find(|existing| existing.address == address)
        {
            if existing.kid != recipient.kid || existing.public_key != recipient.public_key {
                return Err(SealedError::InvalidEnvelope(
                    "conflicting recipient key".into(),
                ));
            }
        } else {
            recipients.push(SealRecipient {
                address,
                public_key: recipient.public_key,
                kid: recipient.kid.clone(),
            });
        }
    }
    let rh = crate::recipient_hash(
        request
            .to
            .iter()
            .map(|recipient| recipient.address.as_str()),
        request
            .cc
            .iter()
            .map(|recipient| recipient.address.as_str()),
    );
    let digests: Vec<AttachmentDigest> = request
        .attachments
        .iter()
        .map(|attachment| AttachmentDigest::from_bytes(&attachment.name, &attachment.plaintext))
        .collect();
    let inner_projection = ContentProjection {
        subject: request.subject,
        body: request.body,
        attachments: &digests,
    };
    let inner_bh = content_v1_hash(&inner_projection)
        .map_err(|_| SealedError::InvalidEnvelope("inner Content-v1".into()))?;
    let inner_header = sign_header(
        request.did,
        &from,
        request.t,
        request.vc,
        &inner_bh,
        &rh,
        request.sign,
        std::collections::BTreeMap::new(),
    )?;
    let inner_sig = inner_header
        .strip_prefix("DID-Signature: ")
        .unwrap_or(&inner_header)
        .to_string();
    let inner_wrapper = serde_json::to_vec(&InnerWrapper {
        v: 1,
        body: request.body,
        inner_sig: &inner_sig,
    })
    .map_err(|_| SealedError::InvalidEnvelope("inner wrapper json".into()))?;
    let built = build_envelope_with_entropy(
        request.level,
        &recipients,
        &inner_wrapper,
        request.attachments,
        entropy,
    )?;
    let envelope_bytes = built.envelope.canonical_json()?.into_bytes();
    let outer_content = sealed_outer_content_v1(request.subject, &envelope_bytes)?;
    let outer_bh = format!("sha256:{}", sha256_hex(&outer_content));
    let outer_signature_header = sign_header(
        request.did,
        &from,
        request.t,
        request.vc,
        &outer_bh,
        &rh,
        request.sign,
        std::collections::BTreeMap::from([("enc".to_string(), "sealed-v1".to_string())]),
    )?;
    Ok(SealedMessage {
        envelope: built.envelope,
        envelope_bytes,
        bundles: built.bundles,
        outer_signature_header,
        inner_sig,
        outer_bh,
        inner_bh,
        rh,
    })
}

/// Inputs needed to open one sealed message for a recipient.
pub struct OpenSealedRequest<'a> {
    /// Subject from the message header.
    pub subject: &'a str,
    /// Raw envelope bytes.
    pub envelope_bytes: &'a [u8],
    /// MIME attachment bundles (one per envelope attachment, in envelope order).
    pub bundles: &'a [Vec<u8>],
    /// Recipient address.
    pub recipient: &'a str,
    /// Recipient X25519 shared secret from KeyVault `x25519_agree` for the slot ephemeral key.
    pub recipient_shared_secret: &'a [u8; 32],
    /// Recipient X25519 public key from KeyVault `public_key` (salt input for the slot KDF).
    pub recipient_public_key: &'a [u8; 32],
    /// Recipient's EmailBinding anchor v2 id.
    pub recipient_kid: &'a str,
    /// Outer DID-Signature header (with or without the `DID-Signature:` prefix).
    pub outer_signature: &'a str,
    /// Sender addr-spec (From).
    pub from: &'a str,
    /// Recipient-set hash the caller computed from To ∪ Cc.
    pub rh: &'a str,
}

/// Plaintext result of opening a sealed message.
#[derive(Debug, Clone)]
pub struct OpenedSealedMessage {
    /// Envelope level.
    pub level: SecurityLevel,
    /// Subject.
    pub subject: String,
    /// Plaintext signed body.
    pub body: String,
    /// Plaintext attachments in envelope order.
    pub attachments: Vec<(String, Vec<u8>)>,
    /// Sender DID.
    pub did: String,
    /// Sender VC.
    pub vc: String,
    /// Signing timestamp.
    pub t: i64,
    /// Recipient-set hash.
    pub rh: String,
    /// Inner DID-Signature header value (without the header name).
    pub inner_sig: String,
}

fn verify_sealed_signature(
    header: &DidSignature,
    from: &str,
    bh: &str,
    rh: &str,
) -> Result<bool, SealedError> {
    let object = SigningObject {
        did: &header.did,
        from,
        t: header.t,
        vc: &header.vc,
        bh,
        rh,
    };
    let preimage = signing_preimage(&object)
        .map_err(|_| SealedError::InvalidEnvelope("signing preimage".into()))?;
    let public =
        did_sdk::crypto::decode_did_key_pubkey(&header.did).map_err(|_| SealedError::InvalidKey)?;
    let signature = header
        .signature_bytes()
        .map_err(|_| SealedError::BadEncoding)?;
    Ok(did_sdk::crypto::ed25519::verify(
        &public, &preimage, &signature,
    ))
}

/// Verify the outer signature and decrypt/open the recipient's body and attachments.
pub fn open_sealed_message(
    request: &OpenSealedRequest<'_>,
) -> Result<OpenedSealedMessage, SealedError> {
    let envelope = SealedEnvelope::parse(request.envelope_bytes)?;
    if !envelope.level.is_sealed() {
        return Err(SealedError::InvalidEnvelope("not a sealed level".into()));
    }
    if request.bundles.len() != envelope.attachments.len() {
        return Err(SealedError::InvalidEnvelope(
            "attachment bundle count".into(),
        ));
    }
    let recipient = lower(request.recipient);
    let from = canonical_from(request.from)
        .map_err(|_| SealedError::InvalidEnvelope("bad From".into()))?;
    let outer = crate::mail::parse_header(request.outer_signature)
        .map_err(|_| SealedError::InvalidEnvelope("outer signature header".into()))?;
    if outer.extra.get("enc").map(String::as_str) != Some("sealed-v1") {
        return Err(SealedError::InvalidEnvelope("outer enc marker".into()));
    }
    if outer.rh != request.rh {
        return Err(SealedError::InvalidEnvelope("outer rh mismatch".into()));
    }
    let outer_content = sealed_outer_content_v1(request.subject, request.envelope_bytes)?;
    let expected_outer_bh = format!("sha256:{}", sha256_hex(&outer_content));
    if outer.bh != expected_outer_bh {
        return Err(SealedError::InvalidEnvelope("outer bh mismatch".into()));
    }
    if !verify_sealed_signature(&outer, &from, &outer.bh, &outer.rh)? {
        return Err(SealedError::Crypto);
    }
    let slot = envelope
        .slots
        .iter()
        .find(|slot| slot.to == recipient && slot.kid == request.recipient_kid)
        .ok_or_else(|| SealedError::InvalidEnvelope("no matching slot".into()))?;
    let bundle = unwrap_slot(
        slot,
        request.recipient_shared_secret,
        request.recipient_public_key,
        &recipient,
        request.recipient_kid,
    )?;
    let body_key: [u8; 32] = bundle[..32]
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let att_seed: [u8; 32] = bundle[32..]
        .try_into()
        .map_err(|_| SealedError::InvalidKey)?;
    let body_target = if envelope.level == SecurityLevel::Restricted {
        "*"
    } else {
        recipient.as_str()
    };
    let body = envelope
        .bodies
        .iter()
        .find(|body| body.to == body_target)
        .ok_or_else(|| SealedError::InvalidEnvelope("no matching body".into()))?;
    let inner_wrapper = decrypt_body(&body_key, envelope.level, body)?;
    let inner: DecodedInnerWrapper = serde_json::from_slice(&inner_wrapper)
        .map_err(|_| SealedError::InvalidEnvelope("inner wrapper json".into()))?;
    if inner.v != 1 {
        return Err(SealedError::InvalidEnvelope("inner wrapper version".into()));
    }
    let inner_header = crate::mail::parse_header(&inner.inner_sig)
        .map_err(|_| SealedError::InvalidEnvelope("inner signature header".into()))?;
    if inner_header.extra.contains_key("enc") {
        return Err(SealedError::InvalidEnvelope(
            "inner header must not carry enc".into(),
        ));
    }
    let mut attachments = Vec::with_capacity(envelope.attachments.len());
    let mut digests = Vec::with_capacity(envelope.attachments.len());
    for (index, attachment) in envelope.attachments.iter().enumerate() {
        let bundle_bytes = &request.bundles[index];
        if attachment.bundle_hash != format!("sha256:{}", sha256_hex(bundle_bytes)) {
            return Err(SealedError::InvalidEnvelope(
                "attachment bundle hash".into(),
            ));
        }
        let parsed = parse_attachment_bundle(bundle_bytes)?;
        if parsed.header.i != attachment.i || parsed.header.name != attachment.name {
            return Err(SealedError::InvalidEnvelope(
                "attachment bundle header".into(),
            ));
        }
        let target = if envelope.level == SecurityLevel::Secret {
            recipient.as_str()
        } else {
            "*"
        };
        let variant = attachment
            .variants
            .iter()
            .find(|variant| variant.to == target)
            .ok_or_else(|| SealedError::InvalidEnvelope("no attachment variant".into()))?;
        let ciphertext = parsed
            .variant(target)
            .ok_or_else(|| SealedError::InvalidEnvelope("no attachment ciphertext".into()))?;
        if variant.ct_hash != format!("sha256:{}", sha256_hex(ciphertext)) {
            return Err(SealedError::InvalidEnvelope("attachment ct hash".into()));
        }
        let plaintext = decrypt_attachment(
            &att_seed,
            attachment.i,
            &attachment.name,
            target,
            &variant.n,
            &base64url_encode(ciphertext),
        )?;
        digests.push(AttachmentDigest::from_bytes(&attachment.name, &plaintext));
        attachments.push((attachment.name.clone(), plaintext));
    }
    let projection = ContentProjection {
        subject: request.subject,
        body: &inner.body,
        attachments: &digests,
    };
    let inner_bh = content_v1_hash(&projection)
        .map_err(|_| SealedError::InvalidEnvelope("inner Content-v1".into()))?;
    if inner_header.bh != inner_bh {
        return Err(SealedError::InvalidEnvelope("inner bh mismatch".into()));
    }
    if inner_header.did != outer.did
        || inner_header.t != outer.t
        || inner_header.vc != outer.vc
        || inner_header.rh != outer.rh
    {
        return Err(SealedError::InvalidEnvelope(
            "inner/outer header mismatch".into(),
        ));
    }
    if !verify_sealed_signature(&inner_header, &from, &inner_header.bh, &inner_header.rh)? {
        return Err(SealedError::Crypto);
    }
    Ok(OpenedSealedMessage {
        level: envelope.level,
        subject: request.subject.to_string(),
        body: inner.body,
        attachments,
        did: outer.did,
        vc: outer.vc,
        t: outer.t,
        rh: outer.rh,
        inner_sig: inner.inner_sig,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn address_agreement(seed: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
        let secret =
            *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(seed).unwrap();
        let public = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
        (secret, public)
    }

    fn shared_with_slot(secret: &[u8; 32], slot: &SealedSlot) -> [u8; 32] {
        let epk: [u8; 32] = base64url_decode(&slot.epk).unwrap().try_into().unwrap();
        did_sdk::keyvault_core::crypto::x25519::agree(secret, &epk).unwrap()
    }

    #[test]
    fn slot_wrap_unwrap_round_trip_and_reject_wrong_recipient() {
        let (recipient_secret, recipient_public) = address_agreement(&[3u8; 32]);
        let bundle = [9u8; BUNDLE_LEN];
        let slot = wrap_slot_with(
            &recipient_public,
            "Alice@Example.com",
            "anchor-1",
            &bundle,
            &[5u8; 32],
            &[6u8; 24],
        )
        .unwrap();
        assert_eq!(slot.to, "alice@example.com");
        let shared = shared_with_slot(&recipient_secret, &slot);
        assert_eq!(
            unwrap_slot(
                &slot,
                &shared,
                &recipient_public,
                "alice@example.com",
                "anchor-1"
            )
            .unwrap(),
            bundle
        );
        assert!(unwrap_slot(
            &slot,
            &shared,
            &recipient_public,
            "bob@example.com",
            "anchor-1"
        )
        .is_err());
        assert!(unwrap_slot(
            &slot,
            &shared,
            &recipient_public,
            "alice@example.com",
            "anchor-2"
        )
        .is_err());
    }

    #[test]
    fn body_and_attachment_round_trip() {
        let key = [1u8; 32];
        let inner = br#"{"v":1,"body":"hello","inner_sig":""}"#;
        let body = encrypt_body_with(
            &key,
            "alice@example.com",
            SecurityLevel::Confidential,
            &[2u8; 24],
            inner,
        )
        .unwrap();
        assert_eq!(
            decrypt_body(&key, SecurityLevel::Confidential, &body).unwrap(),
            inner
        );
        let (ct, hash) = encrypt_attachment_with(
            &[4u8; 32],
            1,
            "q3.pdf",
            "alice@example.com",
            &[7u8; 24],
            b"attachment bytes",
        )
        .unwrap();
        assert!(hash.starts_with("sha256:"));
        assert_eq!(
            decrypt_attachment(
                &[4u8; 32],
                1,
                "q3.pdf",
                "alice@example.com",
                &body_nonce(),
                &ct
            )
            .unwrap(),
            b"attachment bytes"
        );
    }

    fn body_nonce() -> String {
        base64url_encode(&[7u8; 24])
    }

    #[test]
    fn canonical_json_sorts_keys_and_rejects_unknown_fields() {
        let envelope = SealedEnvelope {
            v: 1,
            alg: ALG.to_string(),
            level: SecurityLevel::Restricted,
            slots: vec![SealedSlot {
                to: "alice@example.com".into(),
                kid: "anchor-1".into(),
                epk: base64url_encode(&[1u8; 32]),
                n: base64url_encode(&[2u8; 24]),
                wk: base64url_encode(&[3u8; 80]),
            }],
            bodies: vec![SealedBody {
                to: "*".into(),
                n: base64url_encode(&[4u8; 24]),
                ct: base64url_encode(&[5u8; 16]),
            }],
            attachments: Vec::new(),
        };
        let text = envelope.canonical_json().unwrap();
        let keys = [
            "\"alg\"",
            "\"attachments\"",
            "\"bodies\"",
            "\"level\"",
            "\"slots\"",
            "\"v\"",
        ];
        let mut previous = 0usize;
        for key in keys {
            let at = text.find(key).unwrap();
            assert!(at >= previous, "keys must be sorted: {text}");
            previous = at;
        }
        assert!(text.contains("\"to\":\"alice@example.com\""), "{text}");
        assert!(SealedEnvelope::parse(text.as_bytes()).unwrap() == envelope);
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value["unknown"] = serde_json::json!(true);
        assert!(SealedEnvelope::parse(value.to_string().as_bytes()).is_err());
    }

    #[test]
    fn attachment_bundle_round_trips_and_rejects_trailing_bytes() {
        let a = vec![1u8, 2, 3];
        let b = vec![4u8, 5];
        let bundle = pack_attachment_bundle(
            1,
            "q3.pdf",
            &[
                ("*".to_string(), a.clone()),
                ("alice@example.com".to_string(), b.clone()),
            ],
        )
        .unwrap();
        assert!(bundle.starts_with(SEALED_ATTACHMENT_MAGIC));
        let parsed = parse_attachment_bundle(&bundle).unwrap();
        assert_eq!(parsed.header.i, 1);
        assert_eq!(parsed.header.name, "q3.pdf");
        assert_eq!(parsed.variant("*"), Some(a.as_slice()));
        assert_eq!(parsed.variant("alice@example.com"), Some(b.as_slice()));
        let mut trailing = bundle.clone();
        trailing.push(9);
        assert!(parse_attachment_bundle(&trailing).is_err());
    }

    #[test]
    fn sealed_outer_content_uses_raw_envelope_hash_and_zero_attachment_rows() {
        let envelope = br#"{"v":1}"#;
        let content = sealed_outer_content_v1("hello", envelope).unwrap();
        let text = String::from_utf8(content).unwrap();
        assert!(text.starts_with("Content-v1 enc=sealed-v1\nhello\nsha256:"));
        assert!(text.ends_with("\n0\n"));
        assert!(text.contains(&format!("sha256:{}", sha256_hex(envelope))));
    }
}

#[cfg(test)]
mod level_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;

    fn recipient(seed_byte: u8, address: &str) -> (SealRecipient, [u8; 32], [u8; 32]) {
        let secret = *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(
            &[seed_byte; 32],
        )
        .unwrap();
        let public_key = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
        (
            SealRecipient {
                address: address.to_string(),
                public_key,
                kid: format!("anchor-{seed_byte:02x}"),
            },
            secret,
            public_key,
        )
    }

    #[test]
    fn all_sealed_levels_decrypt_for_each_recipient() {
        let (alice, alice_secret, alice_public) = recipient(1, "alice@example.com");
        let (bob, bob_secret, bob_public) = recipient(2, "bob@example.com");
        let recipients = [alice, bob];
        let secrets = [alice_secret, bob_secret];
        let publics = [alice_public, bob_public];
        let inner = br#"{"v":1,"body":"hello","inner_sig":""}"#;
        let attachments = [SealAttachmentInput {
            name: "q3.pdf".to_string(),
            plaintext: b"secret attachment".to_vec(),
        }];
        for level in [
            SecurityLevel::Restricted,
            SecurityLevel::Confidential,
            SecurityLevel::Secret,
        ] {
            let built = build_envelope(level, &recipients, inner, &attachments).unwrap();
            assert!(built.envelope.validate().is_ok());
            if level == SecurityLevel::Restricted {
                assert_eq!(built.envelope.bodies.len(), 1);
                assert_eq!(built.envelope.bodies[0].to, "*");
            } else {
                assert_eq!(built.envelope.bodies.len(), 2);
            }
            for ((recipient, secret), public) in
                recipients.iter().zip(secrets.iter()).zip(publics.iter())
            {
                let slot = built
                    .envelope
                    .slots
                    .iter()
                    .find(|slot| slot.to == recipient.address)
                    .unwrap();
                let epk: [u8; 32] = base64url_decode(&slot.epk).unwrap().try_into().unwrap();
                let shared = did_sdk::keyvault_core::crypto::x25519::agree(secret, &epk).unwrap();
                let bundle =
                    unwrap_slot(slot, &shared, public, &recipient.address, &recipient.kid).unwrap();
                let body_key: [u8; 32] = bundle[..32].try_into().unwrap();
                let att_seed: [u8; 32] = bundle[32..].try_into().unwrap();
                let body = built
                    .envelope
                    .bodies
                    .iter()
                    .find(|body| body.to == "*" || body.to == recipient.address)
                    .filter(|body| body.to == "*" || level != SecurityLevel::Restricted)
                    .unwrap();
                assert_eq!(decrypt_body(&body_key, level, body).unwrap(), inner);
                let attachment = &built.envelope.attachments[0];
                let variant = attachment
                    .variants
                    .iter()
                    .find(|variant| variant.to == "*" || variant.to == recipient.address)
                    .filter(|variant| variant.to == "*" || level == SecurityLevel::Secret)
                    .unwrap();
                let parsed = parse_attachment_bundle(&built.bundles[0]).unwrap();
                let ciphertext = parsed
                    .variant(if level == SecurityLevel::Secret {
                        &recipient.address
                    } else {
                        "*"
                    })
                    .unwrap();
                let ciphertext_b64 = base64url_encode(ciphertext);
                assert_eq!(
                    decrypt_attachment(
                        &att_seed,
                        1,
                        "q3.pdf",
                        if level == SecurityLevel::Secret {
                            &recipient.address
                        } else {
                            "*"
                        },
                        &variant.n,
                        &ciphertext_b64,
                    )
                    .unwrap(),
                    b"secret attachment"
                );
            }
        }
    }
}

#[cfg(test)]
mod signed_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
    use super::*;
    use crate::mail::parse_header;
    use did_sdk::crypto::ed25519::{public_key_from_seed, sign_with_seed, verify};
    use did_sdk::crypto::encode_did_key;

    fn recipient(seed_byte: u8, address: &str) -> (SealRecipient, [u8; 32], [u8; 32]) {
        let secret = *did_sdk::keyvault_core::crypto::x25519::derive_address_agreement_secret(
            &[seed_byte; 32],
        )
        .unwrap();
        let public_key = did_sdk::keyvault_core::crypto::x25519::public_key(&secret);
        (
            SealRecipient {
                address: address.to_string(),
                public_key,
                kid: format!("anchor-{seed_byte:02x}"),
            },
            secret,
            public_key,
        )
    }

    #[test]
    fn seal_message_signs_inner_and_outer_and_decrypts_for_a_recipient() {
        let (alice, alice_secret, alice_public) = recipient(1, "alice@example.com");
        let (bob, _, _) = recipient(2, "bob@example.com");
        let (carol, _, _) = recipient(3, "carol@example.com");
        let seed = [9u8; 32];
        let did = encode_did_key(&public_key_from_seed(&seed));
        let sign = |preimage: &[u8]| Ok(sign_with_seed(&seed, preimage));
        let attachments = [SealAttachmentInput {
            name: "q3.pdf".to_string(),
            plaintext: b"secret attachment".to_vec(),
        }];
        for level in [
            SecurityLevel::Restricted,
            SecurityLevel::Confidential,
            SecurityLevel::Secret,
        ] {
            let message = seal_message(&SealRequest {
                level,
                from: "carol@example.com",
                did: &did,
                vc: "chain:anchor-3",
                t: 1_700_000_000,
                to: std::slice::from_ref(&alice),
                cc: std::slice::from_ref(&bob),
                sender: &carol,
                subject: "sealed test",
                body: "hello",
                attachments: &attachments,
                sign: &sign,
            })
            .unwrap();
            assert!(message.envelope.validate().is_ok());
            assert!(message.outer_signature_header.contains("enc=\"sealed-v1\""));
            let outer = parse_header(&message.outer_signature_header).unwrap();
            assert_eq!(outer.bh, message.outer_bh);
            assert_eq!(outer.rh, message.rh);
            assert_eq!(outer.did, did);
            let out_preimage = signing_preimage(&SigningObject {
                did: &outer.did,
                from: "carol@example.com",
                t: outer.t,
                vc: &outer.vc,
                bh: &outer.bh,
                rh: &outer.rh,
            })
            .unwrap();
            assert!(verify(
                &public_key_from_seed(&seed),
                &out_preimage,
                &outer.signature_bytes().unwrap()
            ));

            let slot = message
                .envelope
                .slots
                .iter()
                .find(|slot| slot.to == "alice@example.com")
                .unwrap();
            let epk: [u8; 32] = base64url_decode(&slot.epk).unwrap().try_into().unwrap();
            let shared =
                did_sdk::keyvault_core::crypto::x25519::agree(&alice_secret, &epk).unwrap();
            let bundle =
                unwrap_slot(slot, &shared, &alice_public, "alice@example.com", &slot.kid).unwrap();
            let body_key: [u8; 32] = bundle[..32].try_into().unwrap();
            let target = if level == SecurityLevel::Restricted {
                "*"
            } else {
                "alice@example.com"
            };
            let body = message
                .envelope
                .bodies
                .iter()
                .find(|body| body.to == target)
                .unwrap();
            let inner_wrapper = decrypt_body(&body_key, level, body).unwrap();
            let inner_json: serde_json::Value = serde_json::from_slice(&inner_wrapper).unwrap();
            assert_eq!(inner_json["body"], "hello");
            let inner_sig = inner_json["inner_sig"].as_str().unwrap();
            let inner = parse_header(inner_sig).unwrap();
            assert_eq!(inner.bh, message.inner_bh);
            assert_eq!(inner.rh, message.rh);
            let in_preimage = signing_preimage(&SigningObject {
                did: &inner.did,
                from: "carol@example.com",
                t: inner.t,
                vc: &inner.vc,
                bh: &inner.bh,
                rh: &inner.rh,
            })
            .unwrap();
            assert!(verify(
                &public_key_from_seed(&seed),
                &in_preimage,
                &inner.signature_bytes().unwrap()
            ));
            let slot_kid = slot.kid.clone();
            let opened = open_sealed_message(&OpenSealedRequest {
                subject: "sealed test",
                envelope_bytes: &message.envelope_bytes,
                bundles: &message.bundles,
                recipient: "alice@example.com",
                recipient_shared_secret: &shared,
                recipient_public_key: &alice_public,
                recipient_kid: &slot_kid,
                outer_signature: &message.outer_signature_header,
                from: "carol@example.com",
                rh: &message.rh,
            })
            .unwrap();
            assert_eq!(opened.body, "hello");
            assert_eq!(opened.attachments.len(), 1);
            assert_eq!(opened.attachments[0].1, b"secret attachment");
            let mut tampered = message.envelope_bytes.clone();
            tampered.push(b' ');
            assert!(open_sealed_message(&OpenSealedRequest {
                subject: "sealed test",
                envelope_bytes: &tampered,
                bundles: &message.bundles,
                recipient: "alice@example.com",
                recipient_shared_secret: &shared,
                recipient_public_key: &alice_public,
                recipient_kid: &slot_kid,
                outer_signature: &message.outer_signature_header,
                from: "carol@example.com",
                rh: &message.rh,
            })
            .is_err());
        }
    }
}
