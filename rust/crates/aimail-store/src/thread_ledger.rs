//! The thread ledger: which anchor this thread's session was created under.
//!
//! Transcribed from `pysdk/aimail/com/thread.py`. Layout: `{aimail_dir}/anchor/<xx>/<hash(root)>.json`
//! with `{root, anchor, workspace_path, session_id, updated_at}`.
//!
//! This exists because the session id alone cannot answer "may I reuse this session?". After a
//! `move`, or an unbind-then-bind on another profile, the id is still in the ledger but its anchor
//! is now foreign — and reusing it would deliver a user's mail into somebody else's session. The
//! ledger is what lets the kernel say `anchor-moved` instead of silently re-attaching.
//!
//! Three rules carried over verbatim, each of which is a bug when dropped:
//!
//! * a missing **or corrupt** record means "no edge", never an error: bookkeeping must not break
//!   delivery;
//! * a record under the **same** anchor is reused as-is, so an id created before anchors existed
//!   keeps working after an upgrade;
//! * a record under **another** anchor is abandoned — a fresh id is used and the old session is
//!   never touched again. That is a delivery-integrity rule, not a tidiness rule.

use serde::{Deserialize, Serialize};

/// One recorded edge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadEdge {
    /// The thread root this edge belongs to.
    #[serde(default)]
    pub root: String,
    /// The anchor the session was created under (empty when the host has no workspace).
    #[serde(default)]
    pub anchor: String,
    /// The workspace path, kept for diagnostics and for re-deriving the anchor.
    #[serde(default)]
    pub workspace_path: String,
    /// The host session this thread lives in.
    #[serde(default)]
    pub session_id: String,
    /// When the edge was last written (RFC3339, host-local like the shipped Python).
    #[serde(default)]
    pub updated_at: String,
}

/// What a delivery may do with this thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadResolution {
    /// No edge yet: create a session and record it under the current anchor.
    New,
    /// The edge is under the current anchor: reuse the recorded session.
    Followup,
    /// The edge is under another anchor: abandon it, use `session_id`, record the new edge.
    AnchorMoved,
}

/// The answer to "which session may this delivery use, and was an edge abandoned?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionChoice {
    /// What happened.
    pub resolution: ThreadResolution,
    /// The session to use (the caller supplies the fresh id for `New`/`AnchorMoved`).
    pub session_id: String,
    /// The foreign anchor this thread used to live under, for the `anchor-moved` marker.
    pub moved_from: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

impl crate::Store {
    /// `anchor/<xx>/<sha256(root)>.json` — two hex characters of sharding, like the shipped layout.
    #[must_use]
    pub fn thread_edge_path(&self, root: &str) -> std::path::PathBuf {
        let key = sha256_hex(root.as_bytes());
        self.address_dir()
            .join("anchor")
            .join(&key[..2])
            .join(format!("{key}.json"))
    }

    /// Read the edge for a root. Missing or corrupt ⇒ `None` (bookkeeping must not break delivery).
    #[must_use]
    pub fn read_thread_edge(&self, root: &str) -> Option<ThreadEdge> {
        let bytes = std::fs::read(self.thread_edge_path(root)).ok()?;
        let edge: ThreadEdge = serde_json::from_slice(&bytes).ok()?;
        if edge.session_id.is_empty() && edge.anchor.is_empty() && edge.root.is_empty() {
            return None;
        }
        Some(edge)
    }

    /// Record (or refresh) the edge. Returns whether it was written; failure is not an error the
    /// caller has to handle, because a delivery must not fail on ledger bookkeeping.
    pub fn write_thread_edge(&self, edge: &ThreadEdge) -> bool {
        let path = self.thread_edge_path(&edge.root);
        let Some(parent) = path.parent() else {
            return false;
        };
        if crate::create_private_dirs(parent).is_err() {
            return false;
        }
        // The shipped Python writes the record readable-but-plain (`json.dump`), not private:
        // it holds a session id and an anchor, never a secret. Private here would be untruthful
        // about what the file contains and would break a host that reads it as another user.
        match serde_json::to_vec_pretty(edge) {
            Ok(bytes) => std::fs::write(&path, bytes).is_ok(),
            Err(_) => false,
        }
    }

    /// Decide what this delivery may do with the thread.
    ///
    /// `current_anchor` empty means the host cannot express anchors: no second anchor exists, so a
    /// recorded id is reused and nothing is ever reported as moved.
    #[must_use]
    pub fn resolve_thread(
        &self,
        root: &str,
        current_anchor: &str,
        fresh_session: impl FnOnce() -> String,
    ) -> SessionChoice {
        let current = current_anchor.trim();
        match self.read_thread_edge(root) {
            None => SessionChoice {
                resolution: ThreadResolution::New,
                session_id: fresh_session(),
                moved_from: None,
            },
            Some(edge)
                if edge.anchor.trim().is_empty()
                    || current.is_empty()
                    || edge.anchor.trim() == current =>
            {
                SessionChoice {
                    resolution: ThreadResolution::Followup,
                    session_id: edge.session_id,
                    moved_from: None,
                }
            }
            Some(edge) => SessionChoice {
                resolution: ThreadResolution::AnchorMoved,
                session_id: fresh_session(),
                moved_from: Some(edge.anchor),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn store(tag: &str) -> crate::Store {
        let dir = std::env::temp_dir().join(format!(
            "aimail-thread-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        crate::Store::at(dir)
    }

    fn edge(root: &str, anchor: &str, session: &str) -> ThreadEdge {
        ThreadEdge {
            root: root.into(),
            anchor: anchor.into(),
            workspace_path: "/work".into(),
            session_id: session.into(),
            updated_at: "2026-12-01T00:00:00".into(),
        }
    }

    #[test]
    fn the_path_is_sharded_by_two_hex_characters_of_the_root_hash() {
        let s = store("path");
        let path = s.thread_edge_path("root-1");
        let parts: Vec<String> = path
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let anchor_at = parts
            .iter()
            .position(|p| p == "anchor")
            .expect("anchor segment");
        assert_eq!(parts[anchor_at + 1].len(), 2, "shard prefix");
        assert!(parts.last().expect("file").ends_with(".json"));
        assert_eq!(s.thread_edge_path("root-1"), path, "deterministic");
        assert_ne!(s.thread_edge_path("root-2"), path);
    }

    #[test]
    fn no_edge_means_new_and_a_fresh_session() {
        let s = store("new");
        let choice = s.resolve_thread("r1", "anchor-a", || "sess-new".to_string());
        assert_eq!(choice.resolution, ThreadResolution::New);
        assert_eq!(choice.session_id, "sess-new");
        assert_eq!(choice.moved_from, None);
    }

    #[test]
    fn same_anchor_reuses_the_recorded_session() {
        let s = store("same");
        assert!(s.write_thread_edge(&edge("r1", "anchor-a", "sess-1")));
        let choice = s.resolve_thread("r1", "anchor-a", || "unused".to_string());
        assert_eq!(choice.resolution, ThreadResolution::Followup);
        assert_eq!(
            choice.session_id, "sess-1",
            "the recorded id wins over a fresh one"
        );
    }

    #[test]
    fn a_foreign_anchor_abandons_the_edge_and_is_named() {
        let s = store("moved");
        assert!(s.write_thread_edge(&edge("r1", "anchor-old", "sess-old")));
        let choice = s.resolve_thread("r1", "anchor-new", || "sess-fresh".to_string());
        assert_eq!(choice.resolution, ThreadResolution::AnchorMoved);
        assert_eq!(choice.session_id, "sess-fresh");
        assert_eq!(
            choice.moved_from.as_deref(),
            Some("anchor-old"),
            "the marker needs the old anchor"
        );
        // The old session is never reused again, and the caller is expected to rewrite the edge.
        assert!(s.write_thread_edge(&edge("r1", "anchor-new", "sess-fresh")));
        assert_eq!(
            s.resolve_thread("r1", "anchor-new", || "x".to_string())
                .resolution,
            ThreadResolution::Followup
        );
    }

    #[test]
    fn a_host_without_an_anchor_never_reports_a_move() {
        let s = store("noanchor");
        assert!(s.write_thread_edge(&edge("r1", "anchor-old", "sess-old")));
        let choice = s.resolve_thread("r1", "", || "unused".to_string());
        assert_eq!(choice.resolution, ThreadResolution::Followup);
        assert_eq!(
            choice.session_id, "sess-old",
            "no second anchor ⇒ legacy id is reused"
        );
    }

    #[test]
    fn a_pre_anchor_edge_keeps_working_after_an_upgrade() {
        let s = store("legacy");
        assert!(s.write_thread_edge(&edge("r1", "", "sess-legacy")));
        let choice = s.resolve_thread("r1", "anchor-new", || "unused".to_string());
        assert_eq!(
            choice.resolution,
            ThreadResolution::Followup,
            "empty recorded anchor is upgrade-safe"
        );
        assert_eq!(choice.session_id, "sess-legacy");
    }

    #[test]
    fn a_corrupt_or_empty_record_reads_as_no_edge() {
        let s = store("corrupt");
        let path = s.thread_edge_path("r1");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, b"{not json").expect("write");
        assert!(
            s.read_thread_edge("r1").is_none(),
            "corruption ⇒ no edge, not a crash"
        );
        assert_eq!(
            s.resolve_thread("r1", "a", || "fresh".to_string())
                .resolution,
            ThreadResolution::New
        );
        std::fs::write(&path, b"{}").expect("write");
        assert!(
            s.read_thread_edge("r1").is_none(),
            "an empty object is not an edge"
        );
    }
}
