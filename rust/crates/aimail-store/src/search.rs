//! The local search index: sqlite FTS5 over this mailbox's own mail.
//!
//! Transcribed from the Python `_ensure_fts` / `search_local_mail` pair, with the same decisions:
//!
//! * **the index is a cache of what is also on disk**: a snapshot file is the record, sqlite is the
//!   fast path. Losing the database costs a rebuild, never mail — which is why opening it never
//!   fails a delivery;
//! * **`scope` filters are part of the query**, not of the caller: `inbound` / `outbound` map to the
//!   direction column, and an unknown scope is refused rather than silently ignored (a search that
//!   quietly returns the other direction is worse than one that errors);
//! * **the row count is checked after a write** by the caller who cares: sqlite can accept an
//!   `INSERT` and be unable to read it back, and that difference is exactly what the "delivered but
//!   not searchable" defect looked like.
//!
//! Bundled sqlite (`rusqlite/bundled`) on purpose: a host's own sqlite may lack FTS5, and "the
//! search works on my machine" is not a property this kernel is willing to inherit.

use rusqlite::{params, Connection};

use crate::StoreError;

/// Where a mail sits relative to this mailbox.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Mail received.
    Inbound,
    /// Mail sent.
    Outbound,
    /// Both directions.
    Any,
}

impl Scope {
    /// Parse the wire word. An unknown word is `None`, never a silent "any".
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim() {
            "inbound" => Some(Self::Inbound),
            "outbound" => Some(Self::Outbound),
            "any" | "all" | "" => Some(Self::Any),
            _ => None,
        }
    }

    fn column(self) -> Option<&'static str> {
        match self {
            Self::Inbound => Some("inbound"),
            Self::Outbound => Some("outbound"),
            Self::Any => None,
        }
    }
}

/// One search hit — enough for a caller to fetch the snapshot and nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// `Message-ID` without brackets.
    pub mid: String,
    /// Direction word as stored.
    pub direction: String,
    /// Subject, as indexed.
    pub subject: String,
    /// Timestamp, as indexed.
    pub ts: String,
}

/// A row to index. Mirrors the snapshot's metadata so both stay in step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexRow {
    /// `Message-ID` without brackets.
    pub mid: String,
    /// `inbound` or `outbound`.
    pub direction: String,
    /// ISO-8601 timestamp.
    pub ts: String,
    /// Subject.
    pub subject: String,
    /// Sender address.
    pub from_addr: String,
    /// Recipients, comma joined.
    pub to_addrs: String,
    /// Body text (empty when raw snapshots are off).
    pub body: String,
}

impl crate::Store {
    /// `<address>/mail/.search/index.sqlite`.
    #[must_use]
    pub fn search_index_path(&self) -> std::path::PathBuf {
        self.address_dir()
            .join("mail")
            .join(".search")
            .join("index.sqlite")
    }

    /// Open (creating if needed) the search index with its schema.
    pub fn open_search(&self) -> Result<Connection, StoreError> {
        let path = self.search_index_path();
        if let Some(parent) = path.parent() {
            crate::create_private_dirs(parent)?;
        }
        let conn = Connection::open(&path)
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS mail(
                 mid TEXT PRIMARY KEY,
                 direction TEXT NOT NULL,
                 ts TEXT NOT NULL,
                 subject TEXT NOT NULL,
                 from_addr TEXT NOT NULL,
                 to_addrs TEXT NOT NULL,
                 body TEXT NOT NULL
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS mail_fts USING fts5(
                 mid UNINDEXED, subject, body, tokenize='unicode61'
             );",
        )
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        Ok(conn)
    }

    /// Index one row (idempotent on `mid`). Returns the row count after the write, so a caller can
    /// check the row is really there instead of trusting the `INSERT`.
    pub fn index_mail(&self, row: &IndexRow) -> Result<i64, StoreError> {
        let path = self.search_index_path();
        let mut conn = self.open_search()?;
        let tx = conn
            .transaction()
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        tx.execute(
            "INSERT INTO mail(mid, direction, ts, subject, from_addr, to_addrs, body)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(mid) DO UPDATE SET direction=excluded.direction, ts=excluded.ts,
                 subject=excluded.subject, from_addr=excluded.from_addr,
                 to_addrs=excluded.to_addrs, body=excluded.body",
            params![
                row.mid,
                row.direction,
                row.ts,
                row.subject,
                row.from_addr,
                row.to_addrs,
                row.body
            ],
        )
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        tx.execute("DELETE FROM mail_fts WHERE mid = ?1", params![row.mid])
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        tx.execute(
            "INSERT INTO mail_fts(mid, subject, body) VALUES(?1, ?2, ?3)",
            params![row.mid, row.subject, row.body],
        )
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        tx.commit()
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;

        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM mail WHERE mid = ?1",
                params![row.mid],
                |r| r.get(0),
            )
            .map_err(|error| StoreError::Sqlite(path, error.to_string()))?;
        Ok(count)
    }

    /// How many rows the index holds (diagnostics and the "did it land?" check).
    pub fn index_count(&self) -> Result<i64, StoreError> {
        let path = self.search_index_path();
        let conn = self.open_search()?;
        conn.query_row("SELECT COUNT(*) FROM mail", [], |row| row.get(0))
            .map_err(|error| StoreError::Sqlite(path, error.to_string()))
    }

    /// Search by keyword, optionally scoped by direction. An unknown scope is an error.
    pub fn search_mail(&self, scope: Scope, query: &str) -> Result<Vec<SearchHit>, StoreError> {
        let path = self.search_index_path();
        let conn = self.open_search()?;
        let trimmed = query.trim();

        let direction = scope.column();
        let (sql, args): (String, Vec<String>) = match (direction, trimmed.is_empty()) {
            (Some(d), true) => (
                "SELECT m.mid, m.direction, m.subject, m.ts FROM mail m
                 WHERE m.direction = ?1 ORDER BY m.ts DESC"
                    .to_string(),
                vec![d.to_string()],
            ),
            (Some(d), false) => (
                "SELECT m.mid, m.direction, m.subject, m.ts FROM mail m
                 JOIN mail_fts f ON f.mid = m.mid
                 WHERE mail_fts MATCH ?1 AND m.direction = ?2 ORDER BY m.ts DESC"
                    .to_string(),
                vec![trimmed.to_string(), d.to_string()],
            ),
            (None, true) => (
                "SELECT m.mid, m.direction, m.subject, m.ts FROM mail m ORDER BY m.ts DESC"
                    .to_string(),
                vec![],
            ),
            (None, false) => (
                "SELECT m.mid, m.direction, m.subject, m.ts FROM mail m
                 JOIN mail_fts f ON f.mid = m.mid
                 WHERE mail_fts MATCH ?1 ORDER BY m.ts DESC"
                    .to_string(),
                vec![trimmed.to_string()],
            ),
        };

        let mut stmt = conn
            .prepare(&sql)
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(args.iter()), |row| {
                Ok(SearchHit {
                    mid: row.get(0)?,
                    direction: row.get(1)?,
                    subject: row.get(2)?,
                    ts: row.get(3)?,
                })
            })
            .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
        let mut hits = Vec::new();
        for row in rows {
            hits.push(row.map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?);
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn store(tag: &str) -> crate::Store {
        let dir = std::env::temp_dir().join(format!(
            "aimail-fts-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        crate::Store::at(dir)
    }

    fn row(mid: &str, direction: &str, subject: &str, body: &str) -> IndexRow {
        IndexRow {
            mid: mid.into(),
            direction: direction.into(),
            ts: "2026-12-01T00:00:00".into(),
            subject: subject.into(),
            from_addr: "a@test.local".into(),
            to_addrs: "b@test.local".into(),
            body: body.into(),
        }
    }

    #[test]
    fn a_written_row_is_readable_back_and_searchable() {
        let s = store("basic");
        assert_eq!(
            s.index_mail(&row(
                "m1",
                "inbound",
                "quarterly report",
                "numbers for the quarter"
            ))
            .expect("index"),
            1
        );
        assert_eq!(s.index_count().expect("count"), 1);

        let hits = s.search_mail(Scope::Any, "quarterly").expect("search");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].mid, "m1");
        // scope=inbound with no keyword lists by direction
        assert_eq!(s.search_mail(Scope::Inbound, "").expect("list").len(), 1);
        assert!(s.search_mail(Scope::Outbound, "").expect("list").is_empty());
    }

    #[test]
    fn re_indexing_the_same_mid_updates_instead_of_duplicating() {
        let s = store("idem");
        s.index_mail(&row("m1", "inbound", "first", "body one"))
            .expect("a");
        s.index_mail(&row("m1", "inbound", "second", "body two"))
            .expect("b");
        assert_eq!(s.index_count().expect("count"), 1, "mid is the key");
        let hits = s.search_mail(Scope::Any, "second").expect("search");
        assert_eq!(hits.len(), 1);
        // the old body must be gone from the FTS table too, or search would still find it
        assert!(s.search_mail(Scope::Any, "one").expect("search").is_empty());
    }

    #[test]
    fn scope_is_filtering_not_decoration() {
        let s = store("scope");
        s.index_mail(&row("in", "inbound", "hello", "x"))
            .expect("a");
        s.index_mail(&row("out", "outbound", "hello", "x"))
            .expect("b");
        assert_eq!(s.search_mail(Scope::Inbound, "hello").expect("in").len(), 1);
        assert_eq!(
            s.search_mail(Scope::Outbound, "hello").expect("out").len(),
            1
        );
        assert_eq!(s.search_mail(Scope::Any, "hello").expect("any").len(), 2);
        assert_eq!(Scope::parse("inbound"), Some(Scope::Inbound));
        assert_eq!(
            Scope::parse("sideways"),
            None,
            "an unknown scope is refused, not widened"
        );
    }

    #[test]
    fn the_index_is_a_cache_that_degrades_to_empty() {
        let s = store("cache");
        assert_eq!(
            s.index_count().expect("count"),
            0,
            "an empty index is a valid index"
        );
        assert!(s
            .search_mail(Scope::Any, "anything")
            .expect("search")
            .is_empty());
        // Deleting the database is survivable: the snapshots are the record.
        let _ = std::fs::remove_file(s.search_index_path());
        assert_eq!(s.index_count().expect("recreated"), 0);
    }
}
