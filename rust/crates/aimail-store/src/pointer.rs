//! The system pointer — the two-field document that says "this profile belongs to that system".
//!
//! Why this is the kernel's and not each host's: three writers (Python, pi, openclaw) produced the same
//! two fields with the same indentation from the same layout, which is the definition of a document
//! nobody should re-derive. What differs per host is only *where* the file lives — a profile directory —
//! so the path is the caller's argument and the bytes are ours.
//!
//! Read semantics are deliberately tolerant (missing, unreadable and unparsable all mean "no pointer"):
//! the pointer is a *cache*. The binding is the authority for which address an agent owns; a pointer
//! that cannot be read costs a re-bind, never mail, and every shipped reader already treated it that way.
//! A stricter read here would turn one truncated byte into a host that refuses to start.

use std::path::{Path, PathBuf};

use crate::StoreError;

/// What a pointer holds. Both fields default to empty, matching the `?? ''` every reader had.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pointer {
    /// The agent system this profile is bound to.
    pub system_id: String,
    /// The address bound in that system.
    pub email: String,
}

impl Pointer {
    /// The bytes the SDK has always written: two-space indent, `system_id` first, trailing newline.
    ///
    /// Rendered by hand rather than through `serde_json` on the struct so the field order cannot follow a
    /// declaration change: this file is compared by eye against what earlier versions wrote, and a
    /// reordering would look like corruption to anyone diffing two machines.
    #[must_use]
    pub fn render(&self) -> String {
        format!(
            "{{\n  \"system_id\": {},\n  \"email\": {}\n}}\n",
            quote(&self.system_id),
            quote(&self.email)
        )
    }
}

/// One JSON string literal, UTF-8 as-is (no `\u` escaping), the way `ensure_ascii=False` wrote it.
fn quote(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string())
}

/// Read a pointer: `None` when the file is absent, unreadable, not an object, or either field is missing.
#[must_use]
pub fn read(path: &Path) -> Option<Pointer> {
    let bytes = std::fs::read(path).ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let object = value.as_object()?;
    let field = |name: &str| {
        object
            .get(name)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    Some(Pointer {
        system_id: field("system_id"),
        email: field("email"),
    })
}

/// Write a pointer atomically: `0700` parent, `0600` at creation.
pub fn write(path: &Path, pointer: &Pointer) -> Result<PathBuf, StoreError> {
    crate::private::write_text(path, pointer.render().as_bytes())
}
