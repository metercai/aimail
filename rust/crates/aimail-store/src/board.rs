//! `board_creds.json` — the per-agent board tokens, one document, two SDKs.
//!
//! Both sides had this: the Python side carried the path rule and a merge writer, the TypeScript side
//! rebuilt the same path from `cleanAddr` and did the same read-merge-write on invite. The document is
//! `{ "<board id>": { "gateway_url": …, "token": … } }` and its location is the address directory the
//! binding already lives in, so both halves are the layout's knowledge rather than a host's.
//!
//! Two decisions worth naming:
//!
//! * **unknown keys survive.** A credential entry is merged into whatever is already on disk, so a field
//!   written by a newer SDK (or by a human) is not erased by an older one taking an invite;
//! * **the file ends with a newline.** The two SDKs disagreed here (Python wrote no terminator,
//!   TypeScript did), which means every invite that crossed from one to the other rewrote the file. One
//!   form now, chosen as the one that diffs cleanly in a text editor; readers never looked at the tail.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::StoreError;

/// The credential file inside an address directory.
pub const FILE_NAME: &str = "board_creds.json";

/// The file for one address: the same directory as that address's binding.
#[must_use]
pub fn creds_path(layout: &crate::binding::BindingFile, system_id: &str, address: &str) -> PathBuf {
    layout.address_dir(system_id, address).join(FILE_NAME)
}

/// The whole document. Tolerant: absent, unreadable or unparsable is an empty object, as both SDKs had
/// it — a corrupt cache of board tokens must not fail a mail delivery that does not need the board.
#[must_use]
pub fn read(path: &Path) -> Map<String, Value> {
    let Ok(bytes) = std::fs::read(path) else {
        return Map::new();
    };
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    }
}

/// The Bearer token for one board, when this agent has joined it.
#[must_use]
pub fn token(path: &Path, board_id: &str) -> Option<String> {
    read(path)
        .get(board_id)
        .and_then(|entry| entry.get("token"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Merge one credential in and write the file: `0700` parent, `0600` at creation, atomic rename.
pub fn upsert(
    path: &Path,
    board_id: &str,
    gateway_url: &str,
    token: &str,
) -> Result<PathBuf, StoreError> {
    let mut document = read(path);
    let mut entry = document
        .get(board_id)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    entry.insert(
        "gateway_url".to_string(),
        Value::String(gateway_url.to_string()),
    );
    entry.insert("token".to_string(), Value::String(token.to_string()));
    document.insert(board_id.to_string(), Value::Object(entry));
    let mut text = serde_json::to_string_pretty(&Value::Object(document))
        .map_err(|error| StoreError::Corrupt(path.to_path_buf(), error))?;
    text.push('\n');
    crate::private::write_text(path, text.as_bytes())
}
