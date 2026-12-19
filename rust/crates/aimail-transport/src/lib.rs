//! What the gateway *says*, parsed so it can be recorded — never so it can be believed.
//!
//! M1 groundwork F17/F18. Both items exist to make one mistake impossible: treating an entry-side
//! claim as a verification. Two rules from the spec drive the whole file:
//!
//! * **N10** — the receiving side takes no integrity meaning from the MTA's conclusion. The
//!   `integrity` value is *recorded*; `delegated` explicitly means "the MTA did not verify, the
//!   receiver must", and must never be read as a pass.
//! * **N24** — `integrity=pass` can only come from an MTA that computed it, and even then the SDK
//!   recomputes. So this crate has no function that returns a verdict: parsing produces data, and
//!   the decision belongs to `aimail-engine` after its own recomputation.
//!
//! F17 adds the capability probe: whether the gateway accepts DID-signed requests. M1 parses the
//! bit and uses it for nothing — a missing field must read as `false`, because "we could not tell"
//! is not "yes".

#![forbid(unsafe_code)]

pub mod aggregate;
pub mod attestation;
pub mod blocking;
pub mod broker;
pub mod credential_status;
pub mod http;
pub mod limits;
pub mod pull;
pub mod pull_machine;
pub mod pull_registry;
pub mod pull_run;
pub mod recipient_keys;
pub mod service;
pub mod slot;
pub mod sse;

use aimail_types::Reason;
use serde::{Deserialize, Serialize};

/// The three-valued judgement an entry point can report (spec §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryClaim {
    /// The entry side says it passed.
    Verified,
    /// The entry side says it failed.
    Failed,
    /// The entry side could not tell.
    Unknown,
}

/// What the entry side claims about integrity (spec §3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrityClaim {
    /// The MTA computed and passed it. Still not authoritative for the receiver (N24).
    Pass,
    /// The MTA computed and failed it.
    Fail,
    /// The MTA did **not** verify: the receiver must. Never read as a pass.
    Delegated,
}

/// A parsed `DID-Auth-Results` header (F18). Data only — see the module docs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryResults {
    /// The entry side's overall claim.
    pub result: EntryClaim,
    /// What it claims about integrity.
    pub integrity: IntegrityClaim,
    /// The address-dimension claim.
    pub address: EntryClaim,
    /// Failure attribution, when the entry side gives one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The DID the entry side resolved, when it says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub did_id: Option<String>,
    /// Unknown parameters survive, so a newer gateway is not silently truncated (rule F2).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl EntryResults {
    /// Whether this claim carries any integrity meaning the receiver may act on.
    ///
    /// Always `false`: N10 is not a policy switch. The method exists so that a caller who is
    /// tempted to branch on `integrity` has to write `if false` and notice.
    #[must_use]
    pub fn is_authoritative_for_integrity(&self) -> bool {
        false
    }

    /// The reason this claim *suggests*, for cross-checking — never for deciding.
    ///
    /// The shape is deliberately narrow: only a `failed` claim may suggest an attribution, and an
    /// unknown word maps to `None` rather than to a guessed reason.
    #[must_use]
    pub fn suggested_reason(&self) -> Option<Reason> {
        if self.result != EntryClaim::Failed {
            return None;
        }
        let word = self.reason.as_deref()?;
        Reason::ALL
            .into_iter()
            .find(|reason| reason.as_str() == word)
    }
}

/// Why a `DID-Auth-Results` header could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// The whole header, for the audit line.
    pub header: String,
    /// What was wrong with it.
    pub detail: String,
}

/// Parse a `DID-Auth-Results` header value (the part after the colon).
///
/// Grammar: `k=v; k=v; …` per spec §3.5. Parsing is deliberately strict about the fields it
/// knows (`result`, `integrity`, `address`) and tolerant about the rest, so a gateway adding a
/// parameter does not make every mail unreadable.
pub fn parse_entry_results(value: &str) -> Result<EntryResults, ParseError> {
    let mut result = None;
    let mut integrity = None;
    let mut address = None;
    let mut reason = None;
    let mut did_id = None;
    let mut extra = serde_json::Map::new();

    for raw in value.split(';') {
        let part = raw.trim();
        if part.is_empty() {
            continue;
        }
        let (key, val) = match part.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim().trim_matches('"')),
            None => {
                return Err(ParseError {
                    header: value.to_string(),
                    detail: format!("parameter without '=': {part}"),
                })
            }
        };
        match key {
            "result" => {
                result = Some(match val {
                    "verified" => EntryClaim::Verified,
                    "failed" => EntryClaim::Failed,
                    "unknown" => EntryClaim::Unknown,
                    other => {
                        return Err(ParseError {
                            header: value.to_string(),
                            detail: format!("unknown result value: {other}"),
                        })
                    }
                })
            }
            "integrity" => {
                integrity = Some(match val {
                    "pass" => IntegrityClaim::Pass,
                    "fail" => IntegrityClaim::Fail,
                    "delegated" => IntegrityClaim::Delegated,
                    other => {
                        return Err(ParseError {
                            header: value.to_string(),
                            detail: format!("unknown integrity value: {other}"),
                        })
                    }
                })
            }
            "address" => {
                address = Some(match val {
                    "verified" => EntryClaim::Verified,
                    "failed" => EntryClaim::Failed,
                    "unknown" => EntryClaim::Unknown,
                    other => {
                        return Err(ParseError {
                            header: value.to_string(),
                            detail: format!("unknown address value: {other}"),
                        })
                    }
                })
            }
            "reason" => reason = Some(val.to_string()),
            "did-id" => did_id = Some(val.to_string()),
            other => {
                extra.insert(
                    other.to_string(),
                    serde_json::Value::String(val.to_string()),
                );
            }
        }
    }

    Ok(EntryResults {
        result: result.ok_or_else(|| ParseError {
            header: value.to_string(),
            detail: "missing result".into(),
        })?,
        integrity: integrity.ok_or_else(|| ParseError {
            header: value.to_string(),
            detail: "missing integrity".into(),
        })?,
        address: address.ok_or_else(|| ParseError {
            header: value.to_string(),
            detail: "missing address".into(),
        })?,
        reason,
        did_id,
        extra,
    })
}

/// What the gateway reports about itself (F17).
///
/// M1 reads this and does nothing with it: `did_auth` is `false` unless the gateway says
/// otherwise, because "the field was missing" must not be read as support.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GatewayCapabilities {
    /// Does the gateway accept DID-signed requests?
    #[serde(default, rename = "did_auth")]
    pub did_auth: bool,
    /// Does the gateway accept sealed-v1 sends and deliver sealed payloads?
    #[serde(default, rename = "sealed")]
    pub sealed: bool,
    /// Inbound DID mode reported by the gateway (`transparent`/`verified`/`trusted`).
    #[serde(default)]
    pub did_mode: Option<String>,
}

impl GatewayCapabilities {
    /// Parse a `whoami`/version payload. Absent or non-boolean ⇒ `false`.
    #[must_use]
    pub fn from_payload(payload: &serde_json::Value) -> Self {
        let did_auth = payload
            .get("did_auth")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let sealed = payload
            .get("sealed")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let did_mode = payload
            .get("did_mode")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        Self {
            did_auth,
            sealed,
            did_mode,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn f18_parses_the_two_documented_shapes() {
        let a = parse_entry_results(
            "result=unknown; integrity=delegated; address=verified; did-id=\"did:key:z6Mk\"",
        )
        .expect("shape 1");
        assert_eq!(a.result, EntryClaim::Unknown);
        assert_eq!(a.integrity, IntegrityClaim::Delegated);
        assert_eq!(a.address, EntryClaim::Verified);
        assert_eq!(a.did_id.as_deref(), Some("did:key:z6Mk"));

        let b = parse_entry_results(
            "result=failed; integrity=pass; address=failed; reason=anchor_revoked",
        )
        .expect("shape 2");
        assert_eq!(b.integrity, IntegrityClaim::Pass);
        assert_eq!(b.suggested_reason(), Some(Reason::AnchorRevoked));
    }

    #[test]
    fn f18_delegated_is_never_authoritative_and_never_a_suggested_pass() {
        let parsed = parse_entry_results("result=verified; integrity=delegated; address=verified")
            .expect("parse");
        assert!(
            !parsed.is_authoritative_for_integrity(),
            "N10 is not a switch"
        );
        assert_eq!(
            parsed.suggested_reason(),
            None,
            "only a failed claim may suggest a reason"
        );
    }

    #[test]
    fn f18_tampering_the_header_changes_nothing_but_the_record() {
        // The whole point: the header is data. Two contradictory claims produce two records and
        // zero verdicts; no consumer can derive "verified" from either.
        let honest =
            parse_entry_results("result=verified; integrity=pass; address=verified").expect("a");
        let tampered = parse_entry_results(
            "result=failed; integrity=fail; address=failed; reason=signature_invalid",
        )
        .expect("b");
        assert_eq!(honest.integrity, IntegrityClaim::Pass);
        assert_eq!(tampered.integrity, IntegrityClaim::Fail);
        for record in [honest, tampered] {
            assert!(!record.is_authoritative_for_integrity());
        }
        // An unknown reason word is not guessed at.
        let odd =
            parse_entry_results("result=failed; integrity=fail; address=failed; reason=made_up")
                .expect("c");
        assert_eq!(odd.suggested_reason(), None);
    }

    #[test]
    fn f18_unknown_parameters_survive_and_bad_shapes_are_errors() {
        let parsed =
            parse_entry_results("result=unknown; integrity=delegated; address=unknown; future=42")
                .expect("parse");
        assert_eq!(
            parsed.extra.get("future").and_then(|v| v.as_str()),
            Some("42")
        );

        for bad in [
            "result=unknown; address=unknown",  // missing integrity
            "integrity=pass; address=verified", // missing result
            "result=maybe; integrity=pass; address=verified", // unknown word
            "result=verified; integrity=pass; address=verified; junk", // parameter without '='
        ] {
            assert!(parse_entry_results(bad).is_err(), "must reject: {bad}");
        }
    }

    #[test]
    fn f17_capability_bit_defaults_to_false() {
        assert!(!GatewayCapabilities::from_payload(&serde_json::json!({})).did_auth);
        assert!(
            !GatewayCapabilities::from_payload(&serde_json::json!({"did_auth": "yes"})).did_auth
        );
        assert!(GatewayCapabilities::from_payload(&serde_json::json!({"did_auth": true})).did_auth);
        let caps = GatewayCapabilities::from_payload(
            &serde_json::json!({"did_auth": true, "sealed": true, "did_mode": "trusted"}),
        );
        assert!(caps.sealed);
        assert_eq!(caps.did_mode.as_deref(), Some("trusted"));
        assert!(!GatewayCapabilities::default().did_auth);
        assert!(!GatewayCapabilities::default().sealed);
    }
}
