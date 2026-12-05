//! The audit ledger: one JSON object per line, appended, never rewritten.
//!
//! Ported from the shipped `python/aimail/aimail_base.py::_append_email_log` (the Python writer was
//! retired when this crate took over). The file sits in the address directory and is the SDK's own
//! record — L2's verdict reads from it, so a lost or truncated line is not cosmetic: it makes a
//! delivery unprovable.
//!
//! Three properties, each of which is a defect when dropped:
//!
//! * **append-only**: the file is opened in append mode and one `write` call carries the whole
//!   line, so two writers cannot interleave halves of a record. A rewritten ledger loses history;
//! * **`0600`**: the lines carry subjects, addresses and mail ids;
//! * **a bad line is a bad line**: reading reports it instead of silently skipping, because "the
//!   audit says nothing happened" and "the audit is unreadable" must not look the same to a gate.

use serde_json::Value;
use std::io::Write as _;

/// Ledger file name inside the address directory (contract §5.4: one JSON per line).
pub const LEDGER_FILE: &str = "agentmail.log";

/// One unreadable line, reported with its number so a human can look at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerDefect {
    /// 1-based line number.
    pub line: usize,
    /// What the parser said.
    pub detail: String,
}

impl crate::Store {
    /// The ledger path for this address.
    #[must_use]
    pub fn ledger_path(&self) -> std::path::PathBuf {
        self.address_dir().join(LEDGER_FILE)
    }

    /// Append one record. The whole line is written in a single call, so interleaving is impossible.
    pub fn append_ledger(&self, entry: &Value) -> Result<(), crate::StoreError> {
        let path = self.ledger_path();
        crate::create_private_dirs(&self.address_dir())?;
        let mut line = serde_json::to_string(entry)
            .map_err(|error| crate::StoreError::Corrupt(path.clone(), error))?;
        line.push('\n');
        append_private(&path, line.as_bytes()).map_err(|error| crate::StoreError::Io(error, path))
    }

    /// Read every record, plus the defects found on the way.
    ///
    /// Empty lines are skipped (a trailing newline is not a defect); a non-empty line that does not
    /// parse is reported, never dropped.
    #[must_use]
    pub fn read_ledger(&self) -> (Vec<Value>, Vec<LedgerDefect>) {
        let mut records = Vec::new();
        let mut defects = Vec::new();
        let Ok(text) = std::fs::read_to_string(self.ledger_path()) else {
            return (records, defects);
        };
        for (index, line) in text.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<Value>(line) {
                Ok(value) => records.push(value),
                Err(error) => defects.push(LedgerDefect {
                    line: index + 1,
                    detail: error.to_string(),
                }),
            }
        }
        (records, defects)
    }

    /// Whether the ledger records this delivery id at all (used before claiming "it was recorded").
    #[must_use]
    pub fn ledger_mentions(&self, field: &str, value: &str) -> bool {
        let (records, _) = self.read_ledger();
        records
            .iter()
            .any(|record| record.get(field).and_then(Value::as_str) == Some(value))
    }
}

fn append_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    let mut options = {
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut options = std::fs::OpenOptions::new();
        options.mode(0o600);
        options
    };
    #[cfg(not(unix))]
    let mut options = std::fs::OpenOptions::new();

    let mut file = options.append(true).create(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_data()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn store(tag: &str) -> crate::Store {
        let dir = std::env::temp_dir().join(format!(
            "aimail-ledger-{tag}-{}-{:?}",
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
    fn one_record_per_line_and_order_is_preserved() {
        let s = store("append");
        s.append_ledger(&json!({"event": "inbound", "mid": "m1"}))
            .expect("a");
        s.append_ledger(&json!({"event": "ack", "ids": 1}))
            .expect("b");
        let text = std::fs::read_to_string(s.ledger_path()).expect("read");
        assert_eq!(text.lines().count(), 2);
        assert!(
            text.ends_with('\n'),
            "every line ends with a newline, including the last"
        );

        let (records, defects) = s.read_ledger();
        assert!(defects.is_empty());
        assert_eq!(records[0].get("mid").and_then(Value::as_str), Some("m1"));
        assert_eq!(records[1].get("event").and_then(Value::as_str), Some("ack"));
        assert!(s.ledger_mentions("mid", "m1"));
        assert!(!s.ledger_mentions("mid", "nope"));
    }

    #[test]
    fn an_unreadable_line_is_reported_not_skipped() {
        let s = store("defect");
        s.append_ledger(&json!({"event": "inbound"})).expect("a");
        std::fs::OpenOptions::new()
            .append(true)
            .open(s.ledger_path())
            .expect("open")
            .write_all(b"{not json\n")
            .expect("write");
        s.append_ledger(&json!({"event": "ack"})).expect("b");

        let (records, defects) = s.read_ledger();
        assert_eq!(records.len(), 2, "the good lines still read");
        assert_eq!(
            defects.len(),
            1,
            "the bad line is reported, not silently dropped"
        );
        assert_eq!(defects[0].line, 2, "the defect names its line number");
    }

    #[test]
    fn a_missing_ledger_is_empty_not_an_error() {
        let s = store("missing");
        let (records, defects) = s.read_ledger();
        assert!(records.is_empty() && defects.is_empty());
        assert!(!s.ledger_mentions("event", "inbound"));
    }

    #[cfg(unix)]
    #[test]
    fn the_ledger_is_private_and_append_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let s = store("perm");
        s.append_ledger(&json!({"event": "inbound", "subject": "secret"}))
            .expect("a");
        let before = std::fs::read_to_string(s.ledger_path()).expect("read");
        s.append_ledger(&json!({"event": "ack"})).expect("b");
        let after = std::fs::read_to_string(s.ledger_path()).expect("read");
        assert!(
            after.starts_with(&before),
            "append never rewrites earlier lines"
        );

        let mode = std::fs::metadata(s.ledger_path())
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "the ledger carries subjects and addresses");
    }
}
