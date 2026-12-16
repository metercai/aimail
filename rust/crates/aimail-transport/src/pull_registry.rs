//! The shared pull-group lifecycle: one service per `(AgentSystemId, gateway)` group.
//!
//! Why this exists (owner directive 2026-12-06): arm / re-arm / stop / reconcile / group ownership
//! were duplicated per host. dsh kept its own handle list and re-armed every reconcile — it stopped
//! every live handle and re-opened the SSE, which the gateway sees as an abrupt close (zero grace),
//! so another client id could take the single stream slot. The lifecycle is not a host concern: the
//! group key is a fact of the binding, and the service is the kernel's.
//!
//! What this type guarantees:
//!
//! * a key that is already present is **never recreated** — its service is kept (and a second
//!   `configure` with a changed config string still keeps it: the live stream is the state that
//!   matters, and the anchor claim is re-resolved per request from the bindings on disk);
//! * a key that disappears from the desired set is stopped and forgotten;
//! * a new key starts exactly one service;
//! * `stop` removes the group, so a later `configure` can start it again (an idempotent disarm).
//!
//! The type is deliberately binding-free and JSON-in/JSON-out: the napi and pyo3 bindings wrap this
//! same struct, so the Python SDK and the TypeScript SDK cannot drift. There are no napi/pyo3 types
//! here, and the struct is `Send + Sync` (asserted below) so a binding can hold it behind its own
//! lock.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

use crate::service::{config_from_json, DeliveryVerifier, HttpLink, PullService, ServiceConfig};

/// One live group: the service, plus an id that says whether it was ever recreated.
struct Group {
    service: PullService<HttpLink>,
    /// Monotonic instance id. Not part of the public API: it makes "kept, not recreated" testable
    /// without opening a socket, and it is useful in a diagnostic.
    #[allow(dead_code)]
    generation: u64,
}

/// The process-wide set of pull services, keyed by `<agent_system_id>|<gateway_url>`.
pub struct PullRegistry {
    groups: HashMap<String, Group>,
    next_generation: u64,
    /// The binding installs the host's inbound trust hook (M3.4b). The registry lives in this
    /// transport crate so it cannot depend on aimail-engine directly; the factory keeps that
    /// dependency in the binding, where the concrete `HttpDidVerifier` lives.
    verifier_factory: Option<VerifierFactory>,
}

type VerifierFactory =
    std::sync::Arc<dyn Fn(&ServiceConfig) -> std::sync::Arc<dyn DeliveryVerifier> + Send + Sync>;

impl Default for PullRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PullRegistry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self {
            groups: HashMap::new(),
            next_generation: 1,
            verifier_factory: None,
        }
    }

    /// Install the factory for the inbound DeliveryVerifier every newly-created group receives.
    /// Bindings call this once at construction; without it the registry preserves the old
    /// no-verifier behavior (plain delivery, no sealed open, no DID selfcheck).
    pub fn set_verifier_factory<F>(&mut self, factory: F)
    where
        F: Fn(&ServiceConfig) -> std::sync::Arc<dyn DeliveryVerifier> + Send + Sync + 'static,
    {
        self.verifier_factory = Some(std::sync::Arc::new(factory));
    }

    /// Reconcile the live set against `groups_json`.
    ///
    /// Input: `[{"key": "<agent_system_id>|<gateway_url>", "config": "<ServiceConfig JSON>"}, …]`.
    /// Every group in the list is the desired set: unknown keys start, present keys are kept
    /// untouched, missing keys stop.
    ///
    /// Output: `{"started":[…],"stopped":[…],"kept":[…]}`, arrays sorted. A bad input or a bad
    /// `ServiceConfig` answers `{"started":[],"stopped":[],"kept":[],"error":"…"}` and changes
    /// nothing (the new services are built before any live one is stopped, so a typo cannot take a
    /// stream down).
    #[must_use]
    pub fn configure(&mut self, groups_json: &str) -> String {
        let specs = match parse_specs(groups_json) {
            Ok(specs) => specs,
            Err(error) => return error_report(&error),
        };
        // Last spec for a key wins; a duplicate cannot start two services for one group.
        let mut wanted: BTreeMap<String, String> = BTreeMap::new();
        for (key, config) in specs {
            wanted.insert(key, config);
        }

        // Build every new service BEFORE stopping anything: `config_from_json` is the only fallible
        // step, and doing it first is what makes the "bad config changes nothing" promise true.
        let mut fresh: Vec<(String, PullService<HttpLink>, u64)> = Vec::new();
        for (key, config_json) in &wanted {
            if self.groups.contains_key(key) {
                continue;
            }
            let config = match config_from_json(config_json) {
                Ok(config) => config,
                Err(error) => return error_report(&format!("group {key}: {error}")),
            };
            let generation = self.next_generation;
            self.next_generation = self.next_generation.saturating_add(1);
            let link = HttpLink::new(config.clone());
            let mut service = PullService::new(config.clone(), link);
            if let Some(factory) = self.verifier_factory.as_ref() {
                service.set_verifier(factory(&config));
            }
            fresh.push((key.clone(), service, generation));
        }

        // Groups no longer desired stop at their next safe point and are forgotten. A stopped
        // service keeps its counters in the caller's view; the registry drops it so a re-arm starts
        // from a fresh loop rather than calling `advance` on a service that will only say "stop".
        let mut stopped: Vec<String> = Vec::new();
        self.groups.retain(|key, group| {
            if wanted.contains_key(key) {
                return true;
            }
            group.service.stop();
            stopped.push(key.clone());
            false
        });
        // Compute `kept` before inserting the fresh ones: `started` and `kept` are disjoint.
        let mut kept: Vec<String> = wanted
            .keys()
            .filter(|key| self.groups.contains_key(*key))
            .cloned()
            .collect();
        let mut started: Vec<String> = Vec::new();
        for (key, service, generation) in fresh {
            self.groups.insert(
                key.clone(),
                Group {
                    service,
                    generation,
                },
            );
            started.push(key);
        }

        started.sort();
        stopped.sort();
        kept.sort();
        report(&started, &stopped, &kept)
    }

    /// The next thing the group's loop must do, as JSON.
    ///
    /// Always a string. A key that is no longer present answers a non-fatal `stop` step instead of
    /// panicking: a host loop that was already sleeping when its group was reconciled away must end
    /// cleanly.
    #[must_use]
    pub fn advance(&mut self, key: &str) -> String {
        match self.groups.get_mut(key) {
            Some(group) => group.service.advance_json(),
            None => json!({
                "step": "stop",
                "reason": "unknown-group",
                "fatal": false,
            })
            .to_string(),
        }
    }

    /// The host's verdict for the delivery the group's last `advance` returned.
    ///
    /// `Err` for an unknown group (a caller asking a group that was reconciled away is a bug worth
    /// surfacing, unlike `advance`, which must stay total for a loop that is already running).
    pub fn feed(&mut self, key: &str, verdict_json: &str) -> Result<(), String> {
        let group = self
            .groups
            .get_mut(key)
            .ok_or_else(|| format!("unknown pull group {key:?}"))?;
        group.service.feed_json(verdict_json)
    }

    /// Stop one group and forget it. Unknown keys are a no-op.
    ///
    /// Forgetting is part of stopping: a disarm followed by an arm must produce a working loop, and
    /// a service whose stop switch is set can never advance again.
    pub fn stop(&mut self, key: &str) {
        if let Some(mut group) = self.groups.remove(key) {
            group.service.stop();
        }
    }

    /// One group's counters as JSON; zeros for a key that is not present.
    #[must_use]
    pub fn stats(&self, key: &str) -> String {
        match self.groups.get(key) {
            Some(group) => group.service.stats_json(),
            None => json!({
                "delivered": 0,
                "acked": 0,
                "skipped": 0,
                "failed": 0,
                "intercepted": 0,
                "round_errors": 0,
            })
            .to_string(),
        }
    }

    /// Every live key, sorted.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.groups.keys().cloned().collect();
        keys.sort();
        keys
    }

    /// When this key's service was created (tests: "kept, not recreated").
    #[cfg(test)]
    fn generation(&self, key: &str) -> Option<u64> {
        self.groups.get(key).map(|group| group.generation)
    }
}

/// Parse `[{"key": …, "config": …}, …]`.
fn parse_specs(text: &str) -> Result<Vec<(String, String)>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("groups is not valid JSON: {error}"))?;
    let Some(array) = value.as_array() else {
        return Err("groups must be a JSON array".to_string());
    };
    let mut specs = Vec::with_capacity(array.len());
    for (index, item) in array.iter().enumerate() {
        let key = item.get("key").and_then(Value::as_str).unwrap_or("").trim();
        if key.is_empty() {
            return Err(format!("group {index} has no key"));
        }
        let Some(config) = item.get("config").and_then(Value::as_str) else {
            return Err(format!("group {key:?} has no config string"));
        };
        specs.push((key.to_string(), config.to_string()));
    }
    Ok(specs)
}

fn report(started: &[String], stopped: &[String], kept: &[String]) -> String {
    json!({ "started": started, "stopped": stopped, "kept": kept }).to_string()
}

fn error_report(error: &str) -> String {
    json!({
        "started": Vec::<String>::new(),
        "stopped": Vec::<String>::new(),
        "kept": Vec::<String>::new(),
        "error": error,
    })
    .to_string()
}

// The owner's constraint, enforced by the compiler: a binding may hold this behind its own lock
// (napi / pyo3), so it must cross threads. If a future field breaks this, the build says so here
// rather than at a binding call site.
#[allow(dead_code)]
fn registry_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<PullRegistry>();
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn config(n: u32) -> String {
        json!({
            "base_url": format!("http://gw{n}.test"),
            "api_key": "k",
            "identity": format!("a{n}@test.local"),
            "mode": "poll",
            "interval_ms": 1000,
        })
        .to_string()
    }

    fn parse(report: &str) -> Value {
        serde_json::from_str(report).expect("report is JSON")
    }

    #[test]
    fn configure_starts_new_stops_removed_and_keeps_unchanged() {
        let mut registry = PullRegistry::new();
        let both = json!([
            { "key": "as1|http://gw1.test", "config": config(1) },
            { "key": "as1|http://gw2.test", "config": config(2) },
        ])
        .to_string();

        let first = parse(&registry.configure(&both));
        assert_eq!(
            first["started"],
            json!(["as1|http://gw1.test", "as1|http://gw2.test"])
        );
        assert_eq!(first["stopped"], json!([]));
        assert_eq!(first["kept"], json!([]));
        assert_eq!(
            registry.keys(),
            vec![
                "as1|http://gw1.test".to_string(),
                "as1|http://gw2.test".to_string()
            ]
        );

        // Same desired set: nothing restarts, so the live service (and its stream) is untouched.
        let kept_generation = registry.generation("as1|http://gw1.test").expect("group");
        let gw2_generation = registry.generation("as1|http://gw2.test").expect("group");
        let again = parse(&registry.configure(&both));
        assert_eq!(again["started"], json!([]));
        assert_eq!(again["stopped"], json!([]));
        assert_eq!(
            again["kept"],
            json!(["as1|http://gw1.test", "as1|http://gw2.test"])
        );
        assert_eq!(
            registry.generation("as1|http://gw1.test"),
            Some(kept_generation),
            "a kept group must not be recreated"
        );

        // Even a changed config string for a live key keeps the service: the config's anchor claim
        // is re-resolved per request, while the stream is state that cannot be recreated for free.
        let changed = json!([
            { "key": "as1|http://gw1.test", "config": config(9) },
        ])
        .to_string();
        let third = parse(&registry.configure(&changed));
        assert_eq!(third["started"], json!([]));
        assert_eq!(third["stopped"], json!(["as1|http://gw2.test"]));
        assert_eq!(third["kept"], json!(["as1|http://gw1.test"]));
        assert_eq!(registry.keys(), vec!["as1|http://gw1.test".to_string()]);
        assert_eq!(
            registry.generation("as1|http://gw1.test"),
            Some(kept_generation)
        );

        // A removed key that comes back is a NEW service (the stopped one cannot run again).
        let fourth = parse(&registry.configure(&both));
        assert_eq!(fourth["started"], json!(["as1|http://gw2.test"]));
        assert_eq!(fourth["kept"], json!(["as1|http://gw1.test"]));
        assert_ne!(
            registry.generation("as1|http://gw2.test"),
            Some(gw2_generation)
        );
    }

    #[test]
    fn a_bad_config_leaves_the_registry_untouched() {
        let mut registry = PullRegistry::new();
        let _ = registry.configure(&json!([{ "key": "k", "config": config(1) }]).to_string());
        let bad = json!([
            { "key": "k", "config": config(1) },
            { "key": "broken", "config": "not json" },
        ])
        .to_string();
        let report = parse(&registry.configure(&bad));
        assert!(
            report.get("error").and_then(Value::as_str).is_some(),
            "a bad config is reported, not swallowed"
        );
        assert_eq!(registry.keys(), vec!["k".to_string()]);

        // A malformed document is the same answer.
        let report = parse(&registry.configure("not json"));
        assert!(report.get("error").and_then(Value::as_str).is_some());
        assert_eq!(registry.keys(), vec!["k".to_string()]);
    }

    #[test]
    fn unknown_keys_answer_a_stop_step_not_a_panic() {
        let mut registry = PullRegistry::new();
        let step: Value = serde_json::from_str(&registry.advance("missing")).expect("step JSON");
        assert_eq!(step["step"], "stop");
        assert_eq!(step["reason"], "unknown-group");
        assert_eq!(step["fatal"], false);
        let stats: Value = serde_json::from_str(&registry.stats("missing")).expect("stats JSON");
        assert_eq!(stats["delivered"], 0);
        assert!(registry
            .feed("missing", "{\"status\":\"accepted\"}")
            .is_err());
        registry.stop("missing"); // no panic
        assert!(registry.keys().is_empty());
    }

    #[test]
    fn stop_forgets_the_group_so_a_later_configure_restarts_it() {
        let mut registry = PullRegistry::new();
        let one = json!([{ "key": "k", "config": config(1) }]).to_string();
        let first = parse(&registry.configure(&one));
        assert_eq!(first["started"], json!(["k"]));
        let generation = registry.generation("k").expect("group");
        registry.stop("k");
        assert!(registry.keys().is_empty());
        let second = parse(&registry.configure(&one));
        assert_eq!(second["started"], json!(["k"]));
        assert_ne!(registry.generation("k"), Some(generation));
    }
}
