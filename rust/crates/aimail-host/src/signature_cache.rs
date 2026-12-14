//! The approved agent signature, cached in process memory (D-3).
//!
//! The signature is **never written to disk**: a file would be an editable duplicate, and the
//! product rule is that only the gateway's approved value may be used. The cache therefore has two
//! states only:
//!
//! * `Unfetched` — never asked, or the last ask failed. The next send asks again.
//! * `Fetched(None)` — the gateway answered, and the answer was NULL/empty. No tail, no retry.
//! * `Fetched(Some(text))` — use it as the approved tail.
//!
//! Invalidation (a new `[AIMail] Persona applied`, a bind, or process restart) removes the entry,
//! which puts it back to `Unfetched`.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

/// What the cache knows about one address's approved signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignatureState {
    /// Never fetched, or the last fetch failed. The next use asks again.
    Unfetched,
    /// The gateway answered; `None` means NULL/empty (no tail, no retry).
    Fetched(Option<String>),
}

type Cache = Mutex<BTreeMap<String, SignatureState>>;

fn cache() -> &'static Cache {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// The current state for one address (case-insensitive key).
#[must_use]
pub fn get(email: &str) -> SignatureState {
    let key = email.trim().to_lowercase();
    cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&key).cloned())
        .unwrap_or(SignatureState::Unfetched)
}

/// Record a successful answer. `Some("")` is normalized to `Fetched(None)`.
pub fn store(email: &str, signature: Option<String>) {
    let key = email.trim().to_lowercase();
    let value = signature.filter(|text| !text.is_empty());
    if let Ok(mut map) = cache().lock() {
        map.insert(key, SignatureState::Fetched(value));
    }
}

/// Forget one address (a new approval, a bind, or a caller that knows the value moved).
pub fn invalidate(email: &str) {
    let key = email.trim().to_lowercase();
    if let Ok(mut map) = cache().lock() {
        map.remove(&key);
    }
}

/// Forget everything. Intended for tests; a process restart does the same in production.
pub fn clear() {
    if let Ok(mut map) = cache().lock() {
        map.clear();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    /// The cache is process-global; these tests must not clear/store it in parallel.
    static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn guard() -> std::sync::MutexGuard<'static, ()> {
        TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    fn states_are_unfetched_fetched_empty_and_fetched_value() {
        let _guard = guard();
        clear();
        assert_eq!(get("A@Test.Local"), SignatureState::Unfetched);
        store("a@test.local", Some(String::new()));
        assert_eq!(get("a@test.local"), SignatureState::Fetched(None));
        store("a@test.local", Some("-- A".to_string()));
        assert_eq!(
            get("a@test.local"),
            SignatureState::Fetched(Some("-- A".to_string()))
        );
        invalidate("a@test.local");
        assert_eq!(get("a@test.local"), SignatureState::Unfetched);
    }

    #[test]
    fn addresses_are_independent() {
        let _guard = guard();
        clear();
        store("a@test.local", Some("A".into()));
        assert_eq!(get("b@test.local"), SignatureState::Unfetched);
        invalidate("a@test.local");
        assert_eq!(get("a@test.local"), SignatureState::Unfetched);
    }
}
