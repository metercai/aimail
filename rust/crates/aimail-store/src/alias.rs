//! Outbound aliases: `message_id → thread root` for the mails **this binding** sent.
//!
//! Transcribed from `pysdk/aimail/com/outbound.py`. The file is `{aliases: {mid: root}, order: [mid, …]}`:
//! `aliases` answers the lookup, `order` decides what to drop when the index is full. Keeping both
//! in one map would lose the recency order — a `BTreeMap` sorts by id, and "oldest" is not a key.
//!
//! Why this exists at all: a reply to our own reply arrives with a `Message-ID` of *our* mail as
//! its `in_reply_to`. Without the alias the thread would fork on every round trip, so the root is
//! chased through this index until it stops moving.
//!
//! Two behaviours are intentional and easy to get wrong:
//!
//! * a **corrupt or missing index means "no aliases"**, never an error: threading is best-effort
//!   and must never fail a send;
//! * the chase is bounded by [`MAX_HOPS`], because a hand-edited index can contain a cycle and an
//!   unbounded walk would hang the caller inside a send.

use serde::{Deserialize, Serialize};

use crate::StoreError;

/// File name inside the binding directory.
pub const ALIAS_FILE: &str = "outbound-aliases.json";

/// Keep the index small: only recent threads can still receive a reply that matters.
pub const ALIAS_LIMIT: usize = 512;

/// Root chase depth. One hop per outbound round trip; 8 is far beyond a real conversation.
pub const MAX_HOPS: usize = 8;

/// The on-disk shape. Both fields are written even when empty, so the file is self-describing.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AliasIndex {
    /// `message_id → root`.
    #[serde(default)]
    pub aliases: std::collections::BTreeMap<String, String>,
    /// Recency order, oldest first. Drives eviction, not lookup.
    #[serde(default)]
    pub order: Vec<String>,
}

/// Canonical `Message-ID` for a key: no angle brackets, no stray whitespace.
#[must_use]
pub fn normalize(message_id: &str) -> String {
    message_id
        .trim()
        .trim_matches(['<', '>'])
        .trim()
        .to_string()
}

impl crate::Store {
    /// `<address>/outbound-aliases.json`.
    #[must_use]
    pub fn alias_path(&self) -> std::path::PathBuf {
        self.address_dir().join(ALIAS_FILE)
    }

    /// Load the index. A missing or corrupt file reads as empty (threading is best-effort).
    #[must_use]
    pub fn load_aliases(&self) -> AliasIndex {
        match std::fs::read(self.alias_path()) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(_) => AliasIndex::default(),
        }
    }

    /// Record `message_id → root`, idempotently, evicting the oldest entries past [`ALIAS_LIMIT`].
    ///
    /// A message that is its own root still gets an entry: it costs one slot and keeps the store
    /// uniform for the chase in [`Self::alias_root`].
    pub fn record_alias(&self, message_id: &str, root: &str) -> Result<bool, StoreError> {
        let mid = normalize(message_id);
        if mid.is_empty() {
            return Ok(false);
        }
        let target = {
            let root = normalize(root);
            if root.is_empty() {
                mid.clone()
            } else {
                root
            }
        };

        let mut index = self.load_aliases();
        index.aliases.insert(mid.clone(), target);
        index.order.retain(|entry| entry != &mid);
        index.order.push(mid);

        if index.order.len() > ALIAS_LIMIT {
            let excess = index.order.len() - ALIAS_LIMIT;
            let dropped: Vec<String> = index.order.drain(..excess).collect();
            for gone in dropped {
                index.aliases.remove(&gone);
            }
        }

        let path = self.alias_path();
        crate::create_private_dirs(&self.address_dir())?;
        let bytes = serde_json::to_vec_pretty(&index)
            .map_err(|error| StoreError::Corrupt(path.clone(), error))?;
        crate::write_private(&path, &bytes)?;
        Ok(true)
    }

    /// The root recorded for this binding's outbound message, or `""`.
    #[must_use]
    pub fn lookup_alias(&self, message_id: &str) -> String {
        let mid = normalize(message_id);
        if mid.is_empty() {
            return String::new();
        }
        self.load_aliases()
            .aliases
            .get(&mid)
            .cloned()
            .unwrap_or_default()
    }

    /// Chase a thread root through this binding's aliases, at most [`MAX_HOPS`] times.
    ///
    /// Returns the last value the index had for the chain — for a mail this binding never sent,
    /// that is the input unchanged.
    #[must_use]
    pub fn alias_root(&self, root: &str) -> String {
        let mut current = normalize(root);
        if current.is_empty() {
            return current;
        }
        let index = self.load_aliases();
        for _ in 0..MAX_HOPS {
            match index.aliases.get(&current) {
                Some(next) if next != &current => current = next.clone(),
                _ => break,
            }
        }
        current
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn store(tag: &str) -> crate::Store {
        let dir = std::env::temp_dir().join(format!(
            "aimail-alias-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        crate::Store::at(dir)
    }

    #[test]
    fn record_is_idempotent_and_moves_to_the_newest_slot() {
        let s = store("idem");
        assert!(s.record_alias("<m1>", "<r1>").expect("record"));
        assert!(s.record_alias("m2", "r1").expect("record"));
        assert!(s.record_alias("m1", "r1").expect("record again"));
        let index = s.load_aliases();
        assert_eq!(index.aliases.get("m1").map(String::as_str), Some("r1"));
        assert_eq!(
            index.order,
            vec!["m2".to_string(), "m1".to_string()],
            "re-record moves to the end"
        );
        assert_eq!(s.lookup_alias("<m1>"), "r1", "lookup normalises the key");
    }

    #[test]
    fn a_message_that_is_its_own_root_still_gets_an_entry() {
        let s = store("self");
        s.record_alias("m9", "").expect("record");
        assert_eq!(s.lookup_alias("m9"), "m9");
    }

    #[test]
    fn eviction_drops_the_oldest_and_keeps_the_index_bounded() {
        let s = store("evict");
        for i in 0..(ALIAS_LIMIT + 3) {
            s.record_alias(&format!("m{i}"), "root").expect("record");
        }
        let index = s.load_aliases();
        assert_eq!(index.order.len(), ALIAS_LIMIT);
        assert_eq!(index.aliases.len(), ALIAS_LIMIT);
        assert!(!index.aliases.contains_key("m0"), "oldest three are gone");
        assert!(index.aliases.contains_key(&format!("m{}", ALIAS_LIMIT + 2)));
    }

    #[test]
    fn chasing_stops_at_max_hops_and_survives_a_cycle() {
        let s = store("chase");
        s.record_alias("a", "b").expect("a");
        s.record_alias("b", "c").expect("b");
        assert_eq!(s.alias_root("a"), "c", "the chain is followed to its end");
        assert_eq!(
            s.alias_root("unknown"),
            "unknown",
            "unknown roots are returned unchanged"
        );

        // A hand-edited cycle must not hang the caller.
        s.record_alias("c", "a").expect("c");
        let result = s.alias_root("a");
        assert!(
            ["a", "b", "c"].contains(&result.as_str()),
            "cycle returns a member, got {result}"
        );
    }

    #[test]
    fn a_corrupt_index_reads_as_empty_instead_of_failing_a_send() {
        let s = store("corrupt");
        std::fs::create_dir_all(s.address_dir()).expect("dir");
        std::fs::write(s.alias_path(), b"{not json").expect("write");
        assert_eq!(
            s.lookup_alias("m1"),
            "",
            "corrupt means no aliases, not an error"
        );
        assert_eq!(s.load_aliases(), AliasIndex::default());
        // and it is repairable by recording again
        assert!(s.record_alias("m1", "r1").expect("record over corrupt"));
        assert_eq!(s.lookup_alias("m1"), "r1");
    }

    #[cfg(unix)]
    #[test]
    fn the_index_is_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let s = store("perm");
        s.record_alias("m1", "r1").expect("record");
        let mode = std::fs::metadata(s.alias_path())
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }
}
