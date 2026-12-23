//! The pure core of the inbound enrichment (S5, first half).
//!
//! The 13-step pipeline is mostly *plumbing* (fetch contacts, download attachments, read role
//! files) wrapped around four pure functions that decide what the model is told about a mail:
//! the persona math, the recipients flattening, the `{{KEY}}` template filler, and the `build_ctx`
//! field set. Those four are ported here, byte-for-byte against the shipped Python, and pinned by
//! `preprocess_enrich.json` — because a drift in them changes an agent's behaviour without changing
//! a single byte on the wire, which is precisely the kind of drift nobody notices in review.
//!
//! What is deliberately **not** here (inventory §2.1 — "policy goes into the kernel, values stay
//! with the host"):
//!
//! * SOUL / skills / toolset / personas **values**: they come from host introspection, so they
//!   arrive through [`aimail_host::ContextPort`]. This module only renders them, and renders them
//!   as `""` / `[]` when the host injected nothing — the fallback is the contract.
//! * contact lookups, attachment downloads, role-file reads: I/O, so they belong to the caller that
//!   holds a client and a store.
//!
//! Everything here is `&str`/`serde_json::Value` in and `String` out: no filesystem, no network, no
//! clock, so a golden vector can pin it.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use aimail_host::CarrierContext;
use serde_json::Value;

/// One parsed address: `persona.profile.sys_name@domain` → the three local parts.
///
/// The three-part form exists because one domain carries several agents (`myco`,
/// `ql-biopharm.myco`); the short form (`myco@…`) means "the default agent of that system", and the
/// two-part non-shared form (`support.alice@agent.com`) means persona + profile with no system.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Address {
    /// The role/persona (`support`), `""` when the address has none.
    pub persona: String,
    /// The agent profile (`alice`, `ql-biopharm`, `default`).
    pub profile: String,
    /// The system name for a shared domain (`myco`), `""` otherwise.
    pub sys_name: String,
}

/// Parse an aimail address into persona / profile / system name.
///
/// Parity: `pysdk/aimail/aimail_base.py::parse_aimail_persona` (and the TS mirror
/// `core/preprocess.ts::parseAimailPersona`). The cases pinned in `preprocess_enrich.json` are the
/// ones in that function's docstring plus the degenerate inputs (`""`, no `@`, four parts).
#[must_use]
pub fn parse_address(email: &str, system_name: &str) -> Address {
    let local = email.split('@').next().unwrap_or(email);
    let parts: Vec<&str> = local.split('.').collect();

    // The short form is only "default" when the caller knows the system name: without it,
    // `myco` is just a profile.
    if !system_name.is_empty() && parts.len() == 1 && parts[0] == system_name {
        return Address {
            persona: String::new(),
            profile: "default".to_string(),
            sys_name: system_name.to_string(),
        };
    }

    // Three-part: persona.profile.sys_name — the trailing part must be the known system name,
    // otherwise it is a profile that happens to look like one.
    if !system_name.is_empty() && parts.len() >= 2 && parts[parts.len() - 1] == system_name {
        let sys = parts[parts.len() - 1];
        let profile_parts = &parts[..parts.len() - 1];
        if profile_parts.len() >= 2 {
            return Address {
                persona: profile_parts[..profile_parts.len() - 1].join("."),
                profile: profile_parts[profile_parts.len() - 1].to_string(),
                sys_name: sys.to_string(),
            };
        }
        return Address {
            persona: String::new(),
            profile: profile_parts[0].to_string(),
            sys_name: sys.to_string(),
        };
    }

    // Two-part: persona.profile (non-shared domain).
    if parts.len() >= 2 {
        return Address {
            persona: parts[..parts.len() - 1].join("."),
            profile: parts[parts.len() - 1].to_string(),
            sys_name: String::new(),
        };
    }
    Address {
        persona: String::new(),
        profile: parts[0].to_string(),
        sys_name: String::new(),
    }
}

/// The recipients as one space-separated string (`to` then `cc`).
///
/// Parity: `aimail_base::_recipients_text`. A non-dict `recipients` value is stringified verbatim —
/// the shipped code accepts both shapes because two gateways emit both.
#[must_use]
pub fn recipients_text(payload: &Value) -> String {
    match payload.get("recipients") {
        Some(Value::Object(map)) => {
            let mut parts: Vec<String> = Vec::new();
            for key in ["to", "cc"] {
                if let Some(Value::Array(list)) = map.get(key) {
                    parts.extend(list.iter().map(scalar_to_string));
                }
            }
            parts.join(" ")
        }
        Some(Value::Null) | None => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => scalar_to_string(other),
    }
}

/// Replace `{{KEY}}` placeholders from a context map (`aimail_base::fill_template`).
///
/// Unknown placeholders are **left visible** rather than blanked: in a mail pipeline a missing
/// field should be readable in the prompt, not silently disappear (the same rule the ledger's
/// `LedgerTemplate::render` uses).
#[must_use]
pub fn fill_template(text: &str, ctx: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let tail = &rest[open + 2..];
        let Some(close) = tail.find("}}") else {
            out.push_str(&rest[open..]);
            return out;
        };
        let key = &tail[..close];
        match ctx.get(key) {
            Some(value) => out.push_str(value),
            None => {
                out.push_str("{{");
                out.push_str(key);
                out.push_str("}}");
            }
        }
        rest = &tail[close + 2..];
    }
    out.push_str(rest);
    out
}

/// The template context the pipeline renders (`aimail_base::build_ctx`).
///
/// Nine keys, all strings. The three host-injected ones (SOUL / skills / toolset) come from
/// [`CarrierContext`] and are `""` when the host injected nothing — that fallback is the pinned part.
#[must_use]
pub fn build_ctx(payload: &Value, context: &CarrierContext) -> BTreeMap<String, String> {
    let text = |key: &str| -> String {
        match payload.get(key) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => scalar_to_string(other),
        }
    };
    let mut ctx = BTreeMap::new();
    ctx.insert("AGENTMAIL_ADDRESS".to_string(), text("my_aimail_addr"));
    ctx.insert("BOARD_ID".to_string(), text("board_id"));
    ctx.insert("BOARD_ROLE".to_string(), text("board_role"));
    ctx.insert("FROM_ROLE".to_string(), text("from_role"));
    ctx.insert("INQUIRY_SENDER".to_string(), text("from"));
    ctx.insert("INQUIRY_SUBJECT".to_string(), text("subject"));
    // Host-injected, with the un-injected fallback the vector pins.
    ctx.insert(
        "SOUL_MD_CONTENT".to_string(),
        context.extra_str("soul").to_string(),
    );
    ctx.insert("SKILLS_LIST".to_string(), context.skills.join(", "));
    ctx.insert(
        "TOOLSET_LIST".to_string(),
        context.toolset.clone().unwrap_or_default(),
    );
    ctx
}

/// A JSON scalar as the string Python's `str()` would produce for it.
///
/// Numbers matter here: `2026` must render `2026`, not `2026.0`, and a float must keep its decimal.
fn scalar_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Bool(flag) => if *flag { "True" } else { "False" }.to_string(),
        Value::Null => "None".to_string(),
        Value::Number(number) => number.to_string(),
        Value::Array(_) | Value::Object(_) => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn ctx(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn the_three_address_forms_are_distinguished() {
        let three = parse_address("support.ql-biopharm.myco@aimail.token.tm", "myco");
        assert_eq!(three.persona, "support");
        assert_eq!(three.profile, "ql-biopharm");
        assert_eq!(three.sys_name, "myco");

        let two = parse_address("ql-biopharm.myco@aimail.token.tm", "myco");
        assert_eq!(
            (two.persona.as_str(), two.profile.as_str()),
            ("", "ql-biopharm")
        );

        let short = parse_address("myco@aimail.token.tm", "myco");
        assert_eq!(
            short.profile, "default",
            "the short form is the default agent"
        );

        let plain = parse_address("support.alice@agent.com", "");
        assert_eq!(
            (plain.persona.as_str(), plain.profile.as_str()),
            ("support", "alice")
        );
    }

    #[test]
    fn the_short_form_needs_the_system_name_to_be_knowable() {
        // Without a system name `myco` is a profile, not "the default agent of myco".
        let plain = parse_address("myco@aimail.token.tm", "");
        assert_eq!(plain.profile, "myco");
        assert_eq!(plain.sys_name, "");
    }

    #[test]
    fn recipients_flatten_to_one_line_in_to_then_cc_order() {
        let payload = json!({"recipients": {"to": ["a@x.test", "b@x.test"], "cc": ["c@x.test"]}});
        assert_eq!(recipients_text(&payload), "a@x.test b@x.test c@x.test");
        assert_eq!(recipients_text(&json!({})), "");
        assert_eq!(
            recipients_text(&json!({"recipients": "a@x.test, b@x.test"})),
            "a@x.test, b@x.test",
            "the string form is passed through, not split"
        );
    }

    #[test]
    fn a_missing_placeholder_stays_visible() {
        let rendered = fill_template(
            "from {{INQUIRY_SENDER}}",
            &ctx(&[("INQUIRY_SENDER", "a@x")]),
        );
        assert_eq!(rendered, "from a@x");
        let missing = fill_template("{{MISSING}} stays", &ctx(&[("A", "x")]));
        assert_eq!(
            missing, "{{MISSING}} stays",
            "a missing field must be readable"
        );
        // An unterminated placeholder is copied, not truncated.
        assert_eq!(fill_template("tail {{A", &ctx(&[])), "tail {{A");
    }

    #[test]
    fn build_ctx_carries_nine_keys_and_the_uninjected_fallbacks() {
        let context = CarrierContext::default();
        let built = build_ctx(&json!({"my_aimail_addr": "me@x.test"}), &context);
        assert_eq!(built.len(), 9);
        assert_eq!(built["AGENTMAIL_ADDRESS"], "me@x.test");
        assert_eq!(built["SOUL_MD_CONTENT"], "");
        assert_eq!(built["SKILLS_LIST"], "");
        assert_eq!(built["TOOLSET_LIST"], "");
    }

    #[test]
    fn build_ctx_renders_what_the_host_injected() {
        let mut extra = aimail_types::JsonMap::new();
        extra.insert("soul".into(), json!("you are helpful"));
        let context = CarrierContext {
            skills: vec!["mail".into(), "board".into()],
            toolset: Some("toolset-x".into()),
            extra,
            ..CarrierContext::default()
        };
        let built = build_ctx(&json!({}), &context);
        assert_eq!(built["SKILLS_LIST"], "mail, board", "the separator is ', '");
        assert_eq!(built["TOOLSET_LIST"], "toolset-x");
        assert_eq!(built["SOUL_MD_CONTENT"], "you are helpful");
    }
}
