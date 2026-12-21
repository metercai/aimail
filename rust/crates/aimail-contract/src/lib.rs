//! Contract constants — the zero-dependency end of the dependency graph.
//!
//! # What this crate owns, and what it does not (yet)
//!
//! OWNS: the ABI version, the mail-layer DID surface (header name, parameter names, error
//! codes), the reserved audit templates, and the capability-bit names. These are values the
//! kernel, the gateway and the four frontends must agree on byte for byte.
//!
//! OWNS: the tool spec (`tool-spec.json`, M1.9). The 14 tool definitions used to live in
//! `pysdk/aimail/tool-spec.json` and were projected by hand into four registration surfaces;
//! the file now sits here and is embedded at compile time, so the Python copy is generated
//! (`cargo xtask gen`) exactly like the naming shim, and the TypeScript codegen reads the
//! generated copy — one text, one place to edit.
//!
//! Byte-level rules (seven-line signing object, `Content-v1`, anchor preimages) live in the
//! protocol spec, not here; this crate carries only the names and codes they are addressed by.
//!
//! No `std::fs`, no network, no async, no `serde` in this crate's public paths unless a value is
//! genuinely JSON-shaped (the audit templates are, because the gate compares them as text).

#![forbid(unsafe_code)]

/// ABI major: a change here means the four frontends must ship in the same release.
pub const ABI_MAJOR: u16 = 1;
/// ABI minor: additive only (new optional fields, new enum variants with defaults, new templates).
pub const ABI_MINOR: u16 = 29;

/// Mail-layer protocol version (M2). The third version line the M1 freeze record registers as a
/// GAP: bumps only when `Content-v1` / the signing object / the header grammar changes
/// incompatibly, and always together with an `abi` bump for the frontends.
pub const MAIL_PROTOCOL_VERSION: &str = "0.1";

/// Anchor-layer protocol version (M2). Covers the three preimages and the payload-hash rule;
/// it moves independently of the mail layer.
pub const ANCHOR_PROTOCOL_VERSION: &str = "0.1";

/// The `(major, minor)` pair the bindings assert at load time (rule F5).
///
/// A mismatched major must produce a diagnosable error, never a best-effort run.
#[must_use]
pub const fn abi_version() -> (u16, u16) {
    (ABI_MAJOR, ABI_MINOR)
}

/// Mail-layer header name carrying the signature (spec §3.4).
pub const DID_SIGNATURE_HEADER: &str = "DID-Signature";

/// Parameters of the `DID-Signature` header, in the order they are emitted (spec §3.4).
///
/// Parsers must unfold first, reject repeated parameters, and tolerate unknown ones (N5).
pub const DID_SIGNATURE_PARAMS: [&str; 6] = ["v", "did", "t", "s", "vc", "bh"];

/// Recipient hash parameter, emitted after `bh`; kept separate because `rh` is optional in the
/// parser (a header without it is `signature_invalid`, not a parse failure).
pub const DID_SIGNATURE_PARAM_RCPT: &str = "rh";

/// Canonical first line of the content projection (spec §3.1). `enc=` is optional and, when
/// absent, must be byte-identical to the pre-sealed format (N2).
pub const CONTENT_V1_FIRST_LINE: &str = "Content-v1";

/// Reason/error codes the mail layer emits (spec §8). Values are the wire strings, so they are
/// compared by the gate and by the gateway.
/// Evidence-line templates for the pull loop (F26): the ledger may only carry these.
pub mod ledger;

/// Gateway endpoints the client calls (inventory §2 A: "endpoints" are contract surface).
///
/// They live here, not in an SDK, because an endpoint written twice is two chances to typo a path
/// that only fails against a live gateway. Only the ones with a consumer today are listed; the
/// rest arrive with theirs (a constant nobody calls is a comment with intent).
pub mod endpoints {
    /// Batch contact profile lookup: `?addresses=<comma-joined>` (B1 in the enrichment pipeline).
    pub const CONTACTS: &str = "/api/v1/contacts";
    /// The authenticated identity document; the SDK reads `agent_signature` from here (D-3).
    pub const WHOAMI: &str = "/api/v1/whoami";
}

/// Error codes the mail layer reports (spec §5), snake_case and stable.
pub mod codes {
    /// No signature header at all — accepted as-is (mixed-state compatibility).
    pub const DID_ABSENT: &str = "did_absent";
    /// Key method or header shape we do not implement.
    pub const DID_UNSUPPORTED: &str = "did_unsupported";
    /// Verification failed.
    pub const SIGNATURE_INVALID: &str = "signature_invalid";
    /// Content projection recomputed to a different hash than the header claims.
    pub const BODY_HASH_MISMATCH: &str = "body_hash_mismatch";
    /// Recipient hash mismatch.
    pub const RCPT_HASH_MISMATCH: &str = "rcpt_hash_mismatch";
    /// Timestamp outside the clock window.
    pub const TIMESTAMP_OUT_OF_WINDOW: &str = "timestamp_out_of_window";
    /// Anchor missing / wrong type / payload hash not reproducible.
    pub const ANCHOR_NOT_FOUND: &str = "anchor_not_found";
    /// Anchor exists but has another type.
    pub const ANCHOR_TYPE_MISMATCH: &str = "anchor_type_mismatch";
    /// Anchor exists but the rebuilt payload hash differs.
    pub const ANCHOR_HASH_MISMATCH: &str = "anchor_hash_mismatch";
    /// Anchor revoked (immediate, independent of `valid_until`).
    pub const ANCHOR_REVOKED: &str = "anchor_revoked";
    /// Anchor expired.
    pub const ANCHOR_EXPIRED: &str = "anchor_expired";
    /// Anchor source unavailable — accepted with a mark, never rejected (N23).
    pub const CHAIN_UNAVAILABLE: &str = "chain_unavailable";
    /// Attachment could not be fetched.
    pub const ATTACHMENT_FETCH_FAILED: &str = "attachment_fetch_failed";
    /// Missing field / oversized signed body: accepted with a warning, never `verified` (N11).
    pub const NOT_VERIFIABLE: &str = "not_verifiable";
    /// Sender side: no usable signing key.
    pub const DID_UNAVAILABLE: &str = "did_unavailable";
    /// Sender side: recipient filtered by policy.
    pub const DID_RCPT_FILTERED: &str = "did_rcpt_filtered";
    /// Sender side: the address needs a domain-control anchor first.
    pub const DOMAIN_CONTROL_REQUIRED: &str = "domain_control_required";
    /// Sealed content met an implementation that does not know it.
    pub const SEALED_UNSUPPORTED: &str = "sealed_unsupported";
    /// No KEM slot for this recipient: store ciphertext, do not deliver, do not index (N28).
    pub const KEM_NO_SLOT: &str = "kem_no_slot";
    /// Recipient publishes no encryption key: the send fails, it does not fall back to plaintext.
    pub const KEM_NO_KEY: &str = "kem_no_key";
    /// Peer announced sealed but plaintext arrived.
    pub const DOWNGRADE: &str = "downgrade";
    /// Envelope RCPT does not equal the header To∪Cc set.
    pub const ENVELOPE_MISMATCH: &str = "envelope_mismatch";
    /// HTTP auth: the DID is not bound to this address.
    pub const DID_UNBOUND: &str = "did_unbound";
    /// HTTP auth: nonce already seen (N27).
    pub const REPLAY_DETECTED: &str = "replay_detected";
    /// HTTP auth: caller is not the owner of the DID it signed with.
    pub const NOT_THE_DID_OWNER: &str = "not_the_did_owner";
    /// HTTP auth: this address no longer accepts the retired scheme.
    pub const AUTH_SCHEME_RETIRED: &str = "auth_scheme_retired";
}

/// The naming surface: four values, nothing else (contract §7.3 / §14).
///
/// These moved here in M1.3 from `pysdk/aimail/aimail_contract.py`, which used to be the source
/// and the TypeScript file a hand-maintained mirror. Both sides now import a shim generated from
/// these constants (`cargo xtask gen`), and the L0 gate compares the shims — so "written once"
/// is a mechanical property rather than a convention two files agree to honour.
pub mod naming {
    /// Agent skill registration name; equals `SKILL.md` frontmatter `name:`.
    pub const AGENT_SKILL_NAME: &str = "agentmail";
    /// Agent toolset registration name; equals `SKILL.md` frontmatter `toolset:`.
    pub const AGENT_TOOLSET_NAME: &str = "agentmail";
    /// Per-address binding file name.
    pub const BINDING_FILE: &str = "agentmail.json";
    /// Per-agent pointer file name (sits next to the host's home).
    pub const POINTER_FILE: &str = ".agentmail";

    /// Every naming value, for generator loops and for the gate's coverage check.
    pub const ALL: [(&str, &str); 4] = [
        ("AGENT_SKILL_NAME", AGENT_SKILL_NAME),
        ("AGENT_TOOLSET_NAME", AGENT_TOOLSET_NAME),
        ("BINDING_FILE", BINDING_FILE),
        ("POINTER_FILE", POINTER_FILE),
    ];
}

///
/// The set is the shipped one (`/ \ : * ? " < > | @` and space) and it is deliberately not
/// "everything but alphanumerics": ids are round-tripped through these file names, so widening the
/// set would rename existing files on upgrade — which reads as lost mail.
pub const MESSAGE_ID_UNSAFE: [char; 11] = ['/', '\\', ':', '*', '?', '"', '<', '>', '|', '@', ' '];

/// `Message-ID` → a file-name-safe key.
///
/// Strips the surrounding angle brackets the header carries, then replaces path-hostile characters
/// with `_`. Order matters: strip first, then replace, so `<a@b>` becomes `a_b` and not `_a@b_`.
///
/// Lives here rather than in a tools crate because three consumers need the same answer for the same
/// file names — the sharded `meta/` paths, the snapshot names and the attachment directories.
#[must_use]
pub fn sanitize_message_id(message_id: &str) -> String {
    let trimmed = message_id.trim();
    let trimmed = trimmed.trim_start_matches('<');
    let trimmed = trimmed.trim_end_matches('>');
    let sanitized: String = trimmed
        .chars()
        .map(|ch| {
            if MESSAGE_ID_UNSAFE.contains(&ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    // A path segment made only of dots is still a traversal segment (`..` moves up one level).
    // Existing message ids are never "just dots"; use the same deterministic fallback as an empty
    // id so no caller can write one directory above its attachment/meta bucket.
    if !sanitized.is_empty() && sanitized.chars().all(|ch| ch == '.') {
        "unnamed".to_string()
    } else {
        sanitized
    }
}

/// Capability bits reported by `capabilities()` (rule F24).
///
/// All four are `false` for the whole of M1: the bits exist so the four frontends agree on the
/// shape early, not so they can be switched on before M2/M3 implement the behaviour.
pub const CAPABILITY_BITS: [&str; 4] = ["did-sign", "did-verify", "sealed-v1", "did-http-auth"];

/// Audit templates reserved in M1 (rule F23 / M1 §3.6).
///
/// Reserve-now-fill-later: M1 registers the shape so the four frontends can rely on it, and M2
/// onward may only fill the placeholders. Adding a new template later would change the evidence
/// surface the L2/L3 gates assert on.
pub const AUDIT_TEMPLATES_DID: [&str; 6] = [
    "[aimail-did] verify addr={addr} result={result} integrity={integrity} address={address} reason={reason}",
    "[aimail-did] dropped id={mail_id} reason={reason} audit=did/rejected/{mail_id}.json (acked)",
    "[aimail-did] anchor addr={addr} type={anchor_type} anchor={anchor_id} state={state}",
    "[aimail-did] seal addr={addr} level={level} slots={slots} result={result}",
    "[aimail-auth] scheme={hmac|did} did={did8} nonce={n8} result={ok|replay}",
    "[aimail-did] rotate addr={addr} purpose={purpose} from={old8} to={new8}",
];

/// The shared tool spec: the 14 agent-tool definitions, byte for byte (M1.9).
///
/// Parsing is deliberately *not* here: this crate has no dependencies, and the spec is a
/// JSON document whose consumers all already speak JSON. `aimail-tools` parses it and
/// asserts the 14 entries match its `Tool` enum one for one.
pub const TOOL_SPEC_JSON: &str = include_str!("../tool-spec.json");

/// The tool spec as text — the value the generator writes back to the Python copy.
#[must_use]
pub const fn tool_spec_json() -> &'static str {
    TOOL_SPEC_JSON
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn abi_version_is_one_twenty_nine() {
        assert_eq!(
            abi_version(),
            (1, 29),
            "S7: additive exports ⇒ minor, never major"
        );
    }

    #[test]
    fn codes_are_unique_and_snake_case() {
        let codes = [
            codes::DID_ABSENT,
            codes::DID_UNSUPPORTED,
            codes::SIGNATURE_INVALID,
            codes::BODY_HASH_MISMATCH,
            codes::RCPT_HASH_MISMATCH,
            codes::TIMESTAMP_OUT_OF_WINDOW,
            codes::ANCHOR_NOT_FOUND,
            codes::ANCHOR_TYPE_MISMATCH,
            codes::ANCHOR_HASH_MISMATCH,
            codes::ANCHOR_REVOKED,
            codes::ANCHOR_EXPIRED,
            codes::CHAIN_UNAVAILABLE,
            codes::ATTACHMENT_FETCH_FAILED,
            codes::NOT_VERIFIABLE,
            codes::DID_UNAVAILABLE,
            codes::DID_RCPT_FILTERED,
            codes::DOMAIN_CONTROL_REQUIRED,
            codes::SEALED_UNSUPPORTED,
            codes::KEM_NO_SLOT,
            codes::KEM_NO_KEY,
            codes::DOWNGRADE,
            codes::DID_UNBOUND,
            codes::REPLAY_DETECTED,
            codes::NOT_THE_DID_OWNER,
            codes::AUTH_SCHEME_RETIRED,
        ];
        let unique: BTreeSet<&str> = codes.iter().copied().collect();
        assert_eq!(unique.len(), codes.len(), "duplicate error code");
        for code in codes {
            assert!(
                code.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "code {code} is not snake_case"
            );
            assert!(!code.is_empty());
        }
    }

    #[test]
    fn header_params_and_capability_bits_are_unique() {
        let params: BTreeSet<&str> = DID_SIGNATURE_PARAMS.iter().copied().collect();
        assert_eq!(params.len(), DID_SIGNATURE_PARAMS.len());
        let bits: BTreeSet<&str> = CAPABILITY_BITS.iter().copied().collect();
        assert_eq!(bits.len(), CAPABILITY_BITS.len());
        assert_eq!(
            CAPABILITY_BITS,
            ["did-sign", "did-verify", "sealed-v1", "did-http-auth"]
        );
    }

    #[test]
    fn audit_templates_are_unique_and_placeholdered() {
        let unique: BTreeSet<&str> = AUDIT_TEMPLATES_DID.iter().copied().collect();
        assert_eq!(unique.len(), AUDIT_TEMPLATES_DID.len());
        for template in AUDIT_TEMPLATES_DID {
            assert!(
                template.starts_with("[aimail-"),
                "template lacks the log prefix: {template}"
            );
            assert!(
                template.contains('{'),
                "template carries no placeholder: {template}"
            );
        }
    }

    #[test]
    fn contract_values_are_stable_strings() {
        // These are wire values: a typo here is a protocol break, so pin them as literals.
        assert_eq!(DID_SIGNATURE_HEADER, "DID-Signature");
        assert_eq!(DID_SIGNATURE_PARAM_RCPT, "rh");
        assert_eq!(CONTENT_V1_FIRST_LINE, "Content-v1");
        assert_eq!(codes::DID_ABSENT, "did_absent");
        assert_eq!(MAIL_PROTOCOL_VERSION, "0.1");
        assert_eq!(ANCHOR_PROTOCOL_VERSION, "0.1");
    }

    /// Structural facts about the embedded spec. The tool *names* are pinned by
    /// `aimail-tools` (its `Tool` enum must equal them one for one); here we only assert
    /// what every consumer depends on: 15 entries, unique non-empty names, object schemas.
    #[test]
    fn the_tool_spec_carries_fourteen_well_formed_entries() {
        let spec = TOOL_SPEC_JSON;
        assert!(
            spec.starts_with("[\n  {\n    \"name\": "),
            "tool spec is no longer a JSON array of objects: a Python/TS consumer would fail to parse it"
        );
        assert!(spec.ends_with("]\n"), "tool spec lost its trailing newline");
        assert!(
            !spec.contains("\\\\u"),
            "tool spec must stay UTF-8 literal (no \\u escapes): descriptions are read by models"
        );

        let names: Vec<&str> = spec
            .lines()
            .filter_map(|line| {
                let rest = line.trim_start().strip_prefix("\"name\": \"")?;
                rest.strip_suffix("\",")
            })
            .collect();
        assert_eq!(names.len(), 14, "the tool surface is 14 tools: {names:?}");
        let unique: BTreeSet<&str> = names.iter().copied().collect();
        assert_eq!(unique.len(), names.len(), "duplicate tool name");
        for name in &names {
            assert!(
                !name.is_empty() && !name.contains(' '),
                "tool name {name:?} is not a bare identifier"
            );
        }
        assert_eq!(
            spec.matches("    \"parameters\": {").count(),
            names.len(),
            "every tool must carry a parameters object"
        );
        assert_eq!(
            spec.matches("      \"required\": [").count(),
            names.len(),
            "every tool must declare its required array (empty is fine)"
        );
    }
}
