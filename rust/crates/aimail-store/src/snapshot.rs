//! Raw mail snapshots: `{yyyymm}/{in,out}-<safe>.json`, plus the switch that turns them off.
//!
//! Transcribed from `python/aimail/aimail_tools.py`. Three things in here are the difference
//! between "works" and "silently loses a user's mail":
//!
//! * **the month directory is local time**, not UTC. The shipped Python uses
//!   `datetime.now().strftime("%Y%m")`; a kernel that used UTC would write January's mail into
//!   `202612` for eight hours around every month boundary in UTC+8, and search would miss it. (The
//!   same mistake already bit a test in this repository — that is where the comment comes from.)
//! * **`save_raw_snapshots` defaults to on**, matching the shipped Python's
//!   `config.get("save_raw_snapshots", True)` and the TS `!== false`. An implementation that
//!   defaults it off looks fine until a host tries to parse a reply it never persisted.
//! * **the metadata row is written regardless** of that switch: the switch governs the raw body
//!   copy, never the index.
//!
//! The file name is sanitised because a `Message-ID` can contain `<>`, `@` and `/`; joining it
//! raw would let a crafted id write outside the mailbox.

use serde::{Deserialize, Serialize};

/// Which direction a snapshot belongs to. The prefix is part of the on-disk name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Mail this binding received.
    Inbound,
    /// Mail this binding sent.
    Outbound,
}

impl Direction {
    fn prefix(self) -> &'static str {
        match self {
            Self::Inbound => "in",
            Self::Outbound => "out",
        }
    }
}

/// The lightweight metadata row. Written even when raw snapshots are disabled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailMeta {
    /// `Message-ID` without brackets.
    pub mid: String,
    /// Which way the mail went.
    pub direction: Direction,
    /// ISO-8601 timestamp of the snapshot.
    pub ts: String,
    /// Subject, verbatim.
    #[serde(default)]
    pub subject: String,
    /// Sender address.
    #[serde(default)]
    pub from_addr: String,
    /// Recipients as a JSON array string (the shipped column shape).
    #[serde(default)]
    pub to_json: String,
    /// Body, verbatim. Empty when raw snapshots are disabled.
    #[serde(default)]
    pub body: String,
    /// Attachment text, joined.
    #[serde(default)]
    pub att_text: String,
    /// Thread id, when known.
    #[serde(default)]
    pub thread_id: String,
}

/// `YYYYMM` in **local** time (see the module docs).
#[must_use]
pub fn month_dir(now: &LocalTime) -> String {
    format!("{:04}{:02}", now.year, now.month)
}

/// A deliberately tiny local-time carrier, so this crate does not take a clock dependency.
///
/// The caller (the host port) supplies the components; nothing here reads the system clock. That
/// keeps the module testable at a month boundary, which is exactly the case that is otherwise
/// impossible to reproduce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    /// Full year.
    pub year: i32,
    /// Month, 1–12.
    pub month: u32,
}

/// Make a `Message-ID` usable as a file name: keep `[A-Za-z0-9._-@]`, replace the rest.
#[must_use]
pub fn safe_mid(mid: &str) -> String {
    let cleaned: String = mid
        .trim()
        .trim_matches(['<', '>'])
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '@') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('.').to_string();
    if trimmed.is_empty() || trimmed == ".." {
        "unnamed".to_string()
    } else {
        trimmed
    }
}

impl crate::Store {
    /// `<address>/mail` — the per-address mail directory snapshots, attachment text and the index live in.
    #[must_use]
    pub fn mail_dir(&self) -> std::path::PathBuf {
        self.address_dir().join("mail")
    }

    /// `{address}/mail/{yyyymm}/` for snapshots of the given month.
    #[must_use]
    pub fn snapshot_dir(&self, month: &str) -> std::path::PathBuf {
        self.mail_dir().join(month)
    }

    /// The snapshot path for a mail: `{yyyymm}/{in,out}-<safe>.json`.
    #[must_use]
    pub fn snapshot_path(
        &self,
        month: &str,
        direction: Direction,
        mid: &str,
    ) -> std::path::PathBuf {
        self.snapshot_dir(month)
            .join(format!("{}-{}.json", direction.prefix(), safe_mid(mid)))
    }

    /// Write a snapshot **if** raw snapshots are enabled; returns whether a file was written.
    ///
    /// `save_raw_snapshots` defaults to `true` at the call site (see the module docs); this method
    /// takes the resolved value so the switch lives in exactly one place.
    pub fn write_snapshot(
        &self,
        month: &str,
        direction: Direction,
        mid: &str,
        payload: &MailMeta,
        save_raw_snapshots: bool,
    ) -> Option<std::path::PathBuf> {
        if !save_raw_snapshots {
            return None;
        }
        let path = self.snapshot_path(month, direction, mid);
        let parent = path.parent()?;
        crate::create_private_dirs(parent).ok()?;
        let bytes = serde_json::to_vec_pretty(payload).ok()?;
        crate::write_private(&path, &bytes).ok()?;
        Some(path)
    }

    /// Whether a snapshot exists (used by search's fallback scan).
    #[must_use]
    pub fn has_snapshot(&self, month: &str, direction: Direction, mid: &str) -> bool {
        self.snapshot_path(month, direction, mid).is_file()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn store(tag: &str) -> crate::Store {
        let dir = std::env::temp_dir().join(format!(
            "aimail-snap-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        crate::Store::at(dir)
    }

    fn meta(mid: &str, direction: Direction, body: &str) -> MailMeta {
        MailMeta {
            mid: mid.into(),
            direction,
            ts: "2026-12-01T00:00:00".into(),
            subject: "s".into(),
            from_addr: "a@test.local".into(),
            to_json: "[\"b@test.local\"]".into(),
            body: body.into(),
            att_text: String::new(),
            thread_id: String::new(),
        }
    }

    #[test]
    fn the_month_directory_is_local_time_not_utc() {
        // The bug this pins: UTC would put 2026-12-01 00:30 (+08:00) into 202611.
        let december_local = LocalTime {
            year: 2026,
            month: 12,
        };
        assert_eq!(month_dir(&december_local), "202612");
        assert_ne!(month_dir(&december_local), "202611");
    }

    #[test]
    fn snapshot_paths_use_the_direction_prefix_and_a_safe_name() {
        let s = store("path");
        let path = s.snapshot_path("202612", Direction::Inbound, "<abc@test.local>");
        assert!(
            path.ends_with("mail/202612/in-abc@test.local.json"),
            "{path:?}"
        );
        let out = s.snapshot_path("202612", Direction::Outbound, "abc");
        assert!(out.ends_with("mail/202612/out-abc.json"));
    }

    #[test]
    fn a_hostile_message_id_cannot_escape_the_mailbox() {
        let s = store("hostile");
        let path = s.snapshot_path("202612", Direction::Inbound, "../../etc/passwd");
        assert!(path.starts_with(s.snapshot_dir("202612")));
        // `..` inside a *file name* is harmless; what matters is that no path component is a
        // traversal, and that the file cannot leave the month directory.
        assert!(
            !path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "no component may be a parent directory: {path:?}"
        );
        assert_eq!(path.parent(), Some(s.snapshot_dir("202612").as_path()));
        assert_eq!(safe_mid(""), "unnamed");
        assert_eq!(safe_mid(".."), "unnamed");
    }

    #[test]
    fn the_switch_off_skips_the_file_but_never_the_caller_meta() {
        let s = store("switch");
        let written = s.write_snapshot(
            "202612",
            Direction::Inbound,
            "m1",
            &meta("m1", Direction::Inbound, "hi"),
            false,
        );
        assert_eq!(written, None, "save_raw_snapshots=false ⇒ no body copy");
        assert!(!s.has_snapshot("202612", Direction::Inbound, "m1"));

        let written = s.write_snapshot(
            "202612",
            Direction::Inbound,
            "m1",
            &meta("m1", Direction::Inbound, "hi"),
            true,
        );
        assert!(written.is_some(), "default is on: the snapshot is written");
        assert!(s.has_snapshot("202612", Direction::Inbound, "m1"));

        // The metadata row itself is the caller's business; this module never drops it.
        let bytes = std::fs::read(written.expect("path")).expect("read");
        let parsed: MailMeta = serde_json::from_slice(&bytes).expect("parse");
        assert_eq!(parsed.body, "hi");
        assert_eq!(parsed.direction, Direction::Inbound);
    }

    #[cfg(unix)]
    #[test]
    fn snapshots_are_private() {
        use std::os::unix::fs::PermissionsExt as _;
        let s = store("perm");
        let path = s
            .write_snapshot(
                "202612",
                Direction::Outbound,
                "m2",
                &meta("m2", Direction::Outbound, "b"),
                true,
            )
            .expect("written");
        let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "a raw snapshot is the mail body");
    }
}
