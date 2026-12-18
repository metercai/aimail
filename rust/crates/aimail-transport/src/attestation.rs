//! The chain-owner attestation trust root that pull verification and sealed sends trust.
//!
//! The SDK compiles the chain-owner attestation signer into the binary: the root is not chosen by
//! the gateway whose answers it verifies. Release engineering sets the production signer in the
//! compile-time constant below; a development/test build falls back to the chain-owner fixture
//! key. Operators can override it at runtime with `AIMAIL_ATTESTATION_TRUST_ROOT` for a
//! deployment or a test; an explicit `ServiceConfig` pin still wins. Per-source
//! `anchor_source_trust_roots` are deliberately not defaulted here because another gateway can
//! belong to a different chain-owner.

/// The deployment/test override for the compiled chain-owner attestation trust root.
pub const ATTESTATION_TRUST_ROOT_ENV: &str = "AIMAIL_ATTESTATION_TRUST_ROOT";

// ── Compile-time chain-owner root — release injection ─────────────────────────────────────────

/// Production chain-owner attestation signer, compiled into release binaries.
///
/// **Release engineering:** set this to the production `did:key` once chain-owner is finalized. The
/// repository helper `python3 attestation-root.py set <did:key>` updates this constant; the publish
/// workflow runs `attestation-root.py check-release`, which warns (but does not block) while this is
/// empty because the chain-owner signer is not yet finalized. While empty, all builds use the
/// current test-environment fallback [`DEVELOPMENT_ATTESTATION_TRUST_ROOT`].
pub const PRODUCTION_ATTESTATION_TRUST_ROOT: &str = "";

/// Chain-owner fixture signer used by development/test builds when no production constant is set.
///
/// This is a public test key (no secret material is compiled here). Until chain-owner is finalized,
/// `check-release` warns and builds use this test-environment key as the compiled fallback.
pub const DEVELOPMENT_ATTESTATION_TRUST_ROOT: &str =
    "did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S";

/// The compiled development/test chain-owner signer, as a `did:key` assertion method.
#[must_use]
pub fn development_attestation_trust_root() -> String {
    DEVELOPMENT_ATTESTATION_TRUST_ROOT.to_string()
}

/// The compiled chain-owner attestation signer: production when set, otherwise the development
/// fixture root. Runtime env/config overrides are applied by [`effective_attestation_trust_root`].
#[must_use]
pub fn default_attestation_trust_root() -> String {
    select_compiled_attestation_trust_root(
        PRODUCTION_ATTESTATION_TRUST_ROOT,
        DEVELOPMENT_ATTESTATION_TRUST_ROOT,
    )
    .to_string()
}

fn select_compiled_attestation_trust_root<'a>(
    production: &'a str,
    development: &'a str,
) -> &'a str {
    let production = production.trim();
    if production.is_empty() {
        development
    } else {
        production
    }
}

/// Resolve the effective root from an explicit pin, the environment override, and the compiled
/// default, in that order. Empty or whitespace-only values do not count as a pin.
///
/// `environment` is split out so tests can exercise precedence without mutating the process
/// environment.
#[must_use]
pub fn resolve_attestation_trust_root(explicit: Option<&str>, environment: Option<&str>) -> String {
    fn non_empty(value: Option<&str>) -> Option<&str> {
        value.map(str::trim).filter(|value| !value.is_empty())
    }
    non_empty(explicit)
        .or_else(|| non_empty(environment))
        .map_or_else(default_attestation_trust_root, |root| root.to_string())
}

/// The effective root for this process: explicit pin > `AIMAIL_ATTESTATION_TRUST_ROOT` > compiled
/// chain-owner default.
#[must_use]
pub fn effective_attestation_trust_root(explicit: Option<&str>) -> String {
    let environment = std::env::var(ATTESTATION_TRUST_ROOT_ENV).ok();
    resolve_attestation_trust_root(explicit, environment.as_deref())
}

#[cfg(test)]
mod tests {
    use super::{
        default_attestation_trust_root, development_attestation_trust_root,
        resolve_attestation_trust_root, select_compiled_attestation_trust_root,
        DEVELOPMENT_ATTESTATION_TRUST_ROOT, PRODUCTION_ATTESTATION_TRUST_ROOT,
    };

    #[test]
    fn the_development_root_is_the_chain_owner_fixture_did_key() {
        assert_eq!(
            development_attestation_trust_root(),
            DEVELOPMENT_ATTESTATION_TRUST_ROOT
        );
    }

    #[test]
    fn the_compiled_default_prefers_the_production_constant_when_present() {
        assert_eq!(
            select_compiled_attestation_trust_root(" did:key:z6MkProd ", "did:key:z6MkDev"),
            "did:key:z6MkProd"
        );
        assert_eq!(
            select_compiled_attestation_trust_root("  ", "did:key:z6MkDev"),
            "did:key:z6MkDev"
        );
        let production = PRODUCTION_ATTESTATION_TRUST_ROOT.trim();
        let expected = select_compiled_attestation_trust_root(
            PRODUCTION_ATTESTATION_TRUST_ROOT,
            DEVELOPMENT_ATTESTATION_TRUST_ROOT,
        );
        assert_eq!(default_attestation_trust_root(), expected);
        assert!(
            (production.is_empty() && expected == DEVELOPMENT_ATTESTATION_TRUST_ROOT)
                || expected == production
        );
    }

    #[test]
    fn a_present_production_constant_is_a_valid_ed25519_did_key() {
        let production = PRODUCTION_ATTESTATION_TRUST_ROOT.trim();
        if !production.is_empty() {
            assert!(
                did_sdk::crypto::decode_did_key_pubkey(production).is_ok(),
                "PRODUCTION_ATTESTATION_TRUST_ROOT must be an Ed25519 did:key"
            );
        }
    }

    #[test]
    fn an_explicit_pin_wins_over_the_environment_and_the_compiled_default() {
        assert_eq!(
            resolve_attestation_trust_root(
                Some("did:key:z6MkExplicitRoot"),
                Some("did:key:z6MkEnvRoot")
            ),
            "did:key:z6MkExplicitRoot"
        );
    }

    #[test]
    fn the_environment_override_wins_over_the_compiled_default() {
        assert_eq!(
            resolve_attestation_trust_root(None, Some("did:key:z6MkEnvRoot")),
            "did:key:z6MkEnvRoot"
        );
        assert_eq!(
            resolve_attestation_trust_root(Some("  "), Some(" did:key:z6MkEnvRoot ")),
            "did:key:z6MkEnvRoot"
        );
    }

    #[test]
    fn empty_sources_fall_back_to_the_compiled_default() {
        let compiled = default_attestation_trust_root();
        assert_eq!(resolve_attestation_trust_root(None, None), compiled);
        assert_eq!(
            resolve_attestation_trust_root(Some(""), Some("  ")),
            compiled
        );
    }

    #[test]
    fn an_explicit_invalid_pin_is_not_silently_replaced() {
        assert_eq!(
            resolve_attestation_trust_root(Some("not-a-did-key"), None),
            "not-a-did-key"
        );
    }
}
