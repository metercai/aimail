//! Aggregate wiring: the three endpoints and the header are one decision, never three.
//!
//! Transcribed from `pysdk/aimail/com/pull_client.py`'s `is_aggregate_client`. The shipped comment
//! says why this is a gate rather than a convention: *"the gateway authorizes the AgentSystemId
//! per request, so a client that sets it on only one endpoint is broken by construction"*.
//!
//! The failure mode is nasty precisely because it half-works: a client that sends the aggregation
//! header on `/stream` but not on `/pending` receives mail and then cannot acknowledge it, which
//! looks like a gateway bug from the outside.
//!
//! Endpoint strings are **not** hardcoded here — they belong to the naming contract, and repeating
//! them would add literal locations for the ratchet to carry. What this module encodes is the
//! invariant: the three paths and the header are all-or-nothing.

#![forbid(unsafe_code)]

/// How a client is wired for aggregation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AggregateWiring {
    /// The stream endpoint this client uses (empty when unset).
    pub stream_path: String,
    /// The pending endpoint.
    pub pending_path: String,
    /// The ack endpoint.
    pub ack_path: String,
    /// The aggregation header value (`X-Aimail-Anchor`'s companion on every leg).
    pub header_value: String,
}

impl AggregateWiring {
    /// Whether all three endpoints and the header are present.
    ///
    /// `true` means "this client is wired for aggregation"; `false` covers both "not aggregate at
    /// all" and "half wired", which is deliberate: a half-wired client must not be treated as a
    /// working aggregate client, and it must not be silently treated as a plain one either — the
    /// caller checks [`Self::is_partial`] to tell those two apart.
    #[must_use]
    pub fn is_aggregate(&self) -> bool {
        !self.is_partial()
            && !self.header_value.trim().is_empty()
            && !self.stream_path.trim().is_empty()
    }

    /// Whether the wiring is half-done: some endpoints set, others not, or endpoints without a header.
    ///
    /// This is the state that must fail loudly rather than degrade — see the module docs.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        let paths = [
            !self.stream_path.trim().is_empty(),
            !self.pending_path.trim().is_empty(),
            !self.ack_path.trim().is_empty(),
        ];
        let set = paths.iter().filter(|set| **set).count();
        let header = !self.header_value.trim().is_empty();
        if set == 0 {
            return header; // a header with nowhere to send it
        }
        set != paths.len() || !header
    }

    /// The three endpoints, or `None` when this client is not wired for aggregation.
    #[must_use]
    pub fn endpoints(&self) -> Option<(&str, &str, &str)> {
        if self.is_aggregate() {
            Some((&self.stream_path, &self.pending_path, &self.ack_path))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn fully_wired() -> AggregateWiring {
        AggregateWiring {
            stream_path: "/stream".into(),
            pending_path: "/pending".into(),
            ack_path: "/ack".into(),
            header_value: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".into(),
        }
    }

    #[test]
    fn all_three_endpoints_and_the_header_is_aggregate() {
        let wiring = fully_wired();
        assert!(wiring.is_aggregate());
        assert!(!wiring.is_partial());
        assert_eq!(wiring.endpoints(), Some(("/stream", "/pending", "/ack")));
    }

    #[test]
    fn a_missing_endpoint_is_partial_not_plain() {
        for drop in ["stream_path", "pending_path", "ack_path"] {
            let mut wiring = fully_wired();
            match drop {
                "stream_path" => wiring.stream_path.clear(),
                "pending_path" => wiring.pending_path.clear(),
                _ => wiring.ack_path.clear(),
            }
            assert!(
                !wiring.is_aggregate(),
                "{drop} missing must not count as aggregate"
            );
            assert!(
                wiring.is_partial(),
                "{drop} missing must be reported as partial"
            );
            assert_eq!(wiring.endpoints(), None);
        }
    }

    #[test]
    fn endpoints_without_the_header_are_partial() {
        let mut wiring = fully_wired();
        wiring.header_value = "  ".into();
        assert!(
            !wiring.is_aggregate(),
            "no header ⇒ the gateway authorizes nothing"
        );
        assert!(wiring.is_partial());
    }

    #[test]
    fn a_header_without_endpoints_is_partial_and_nothing_is_neither() {
        let header_only = AggregateWiring {
            header_value: "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1".into(),
            ..Default::default()
        };
        assert!(
            header_only.is_partial(),
            "a header with nowhere to send it is a wiring bug"
        );

        let nothing = AggregateWiring::default();
        assert!(!nothing.is_aggregate());
        assert!(
            !nothing.is_partial(),
            "an unset client is simply not aggregate"
        );
        assert_eq!(nothing.endpoints(), None);
    }
}
