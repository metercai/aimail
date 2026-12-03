//! Message ids and the on-disk sharding the tools share.
//!
//! The formats moved to `aimail-store::meta` (S7): the inbound chain writes and reads these
//! documents, and the router reads them to decide which session a reply belongs to — a document
//! format owned by the tool layer would have made those three crates depend on each other. What is
//! left here is the name this crate's callers already use.

#![forbid(unsafe_code)]

/// Re-exported from `aimail-contract`: the same rule decides the sharded `meta/` names, the snapshot
/// names and the attachment directories, so it is defined once at the base of the dependency graph.
pub use aimail_contract::sanitize_message_id;
pub use aimail_store::meta::rel_path as meta_rel_path;
pub use aimail_store::meta::{
    local_meta_payload, message_id_header, references_of, thread_id_of, thread_rel_path,
};
