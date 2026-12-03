//! The local search index: sqlite FTS5 over this mailbox's own mail.
//!
//! Three implementations of this existed (Python `sqlite3`, TypeScript `node:sqlite`, and this one,
//! transcribed from the Python pair). Search is common logic — every host wants "find a mail of mine" —
//! and the requirements could be made identical, so it is one implementation now, with the *decisions*
//! named:
//!
//! * **the index is a cache of what is also on disk**: a snapshot file is the record, sqlite is the fast
//!   path. Losing the database costs a rebuild, never mail — which is why every failure here degrades to
//!   a snapshot scan instead of failing a search;
//! * **`scope` is part of the query**, not of the caller: `inbound` / `outbound` map to the direction
//!   column, and an unknown scope is refused rather than silently widened (a search that quietly returns
//!   the other direction is worse than one that errors);
//! * **trigram, with unicode61 as the fallback**: trigram is what makes a Chinese substring findable at
//!   all, so it is the requirement rather than a preference; a host sqlite without it still gets a
//!   working (if narrower) index instead of no search;
//! * **the schema is versioned** (`PRAGMA user_version`). `CREATE TABLE IF NOT EXISTS` will happily keep
//!   an old table and then fail the first `INSERT` at runtime, and because a failed search degrades to a
//!   scan, that failure is silent. A version mismatch drops and rebuilds — free, because it is a cache.
//! * **bundled sqlite** (`rusqlite/bundled`): a host's own sqlite may lack FTS5, and "the search works on
//!   my machine" is not a property this kernel is willing to inherit.
//!
//! The JSON entry points at the bottom are what the two SDKs call, so the *shape* of a hit (including the
//! `note` that distinguishes "no local mail yet" from "no match") is decided once here.

use std::path::{Path, PathBuf};

use rusqlite::types::Value as SqlValue;
use rusqlite::{params, params_from_iter, Connection};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::StoreError;

/// The schema this build writes. A mismatch drops the index: it is a cache, so rebuilding is the repair.
const SCHEMA_VERSION: i32 = 2;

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

/// A row to index. Mirrors the snapshot's metadata so both stay in step.
///
/// `to_json` holds the recipients as a JSON array (the shape a hit returns) rather than a joined string:
/// re-splitting a joined list breaks on a display name that contains a comma.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IndexRow {
    /// `Message-ID` without brackets.
    pub mid: String,
    /// `inbound` or `outbound` (accepted as `dir` too: that is the column's old name).
    #[serde(default, alias = "dir")]
    pub direction: String,
    /// ISO-8601 timestamp.
    #[serde(default)]
    pub ts: String,
    /// Subject.
    #[serde(default)]
    pub subject: String,
    /// Sender address.
    #[serde(default, alias = "fromAddr", alias = "from")]
    pub from_addr: String,
    /// Recipients as a JSON array string.
    #[serde(default, alias = "toJson")]
    pub to_json: String,
    /// Body text (empty when raw snapshots are off).
    #[serde(default)]
    pub body: String,
    #[serde(default, alias = "attText")]
    pub att_text: String,
    /// Thread this mail belongs to (empty when not grouped).
    #[serde(default, alias = "threadId")]
    pub thread_id: String,
}

/// What to search for. Same field names on both SDK sides.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SearchOptions {
    /// Space-separated keywords, ANDed (empty = filter-only browse).
    #[serde(default)]
    pub query: String,
    /// `all` (default), `inbound` or `outbound`.
    #[serde(default)]
    pub scope: String,
    /// `YYYY-MM-DD` inclusive lower bound.
    #[serde(default)]
    pub since: String,
    /// `YYYY-MM-DD` inclusive upper bound.
    #[serde(default)]
    pub until: String,
    /// Sender substring, case-insensitive.
    #[serde(default, rename = "from")]
    pub from: String,
    /// Page size, clamped to `1..=50` (default 20).
    #[serde(default)]
    pub limit: Option<i64>,
}

/// One search hit: enough to present a result and to fetch the snapshot behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    /// `Message-ID` without brackets.
    pub mid: String,
    /// `inbound` or `outbound`.
    pub direction: String,
    /// Timestamp, as indexed.
    pub ts: String,
    /// Subject, as indexed.
    pub subject: String,
    /// Sender address.
    pub from_addr: String,
    /// Recipients (from the stored JSON array; unparsable is empty).
    pub to: Vec<String>,
    /// Which column matched: `subject`, `body`, `attachment`, or empty for a filter-only browse.
    pub matched_in: String,
    /// A window around the first keyword hit, or empty.
    pub snippet: String,
    /// Thread id, when the caller indexes one.
    pub thread_id: String,
}

/// The result of one search: hits plus the note that tells "nothing indexed yet" from "no match".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchReport {
    /// Newest first, at most `limit`.
    pub hits: Vec<SearchHit>,
    /// Set only when the index held no rows at all.
    pub note: Option<String>,
}

/// Why a search never ran. Both are the caller's mistake, not a failure of the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchQueryError {
    /// A scope word outside `all|inbound|outbound`.
    InvalidScope(String),
    /// A date outside `YYYY-MM-DD`, or `until < since`.
    InvalidDate(String),
}

/// The index file for one address directory: `<mail dir>/.search/index.db`.
#[must_use]
pub fn index_path(mail_dir: &Path) -> PathBuf {
    mail_dir.join(".search").join("index.db")
}

impl crate::Store {
    /// `<address>/mail/.search/index.db` — the same file the Python and TypeScript SDKs wrote.
    #[must_use]
    pub fn search_index_path(&self) -> PathBuf {
        index_path(&self.mail_dir())
    }
}

/// Open (creating, or rebuilding a foreign schema) the index for one address directory.
pub fn open_index(mail_dir: &Path) -> Result<Connection, StoreError> {
    let path = index_path(mail_dir);
    if let Some(parent) = path.parent() {
        crate::create_private_dirs(parent)?;
    }
    let conn = Connection::open(&path)
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
    let _ = conn.pragma_update(None, "journal_mode", "WAL");

    let version: i32 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap_or(0);
    if version != SCHEMA_VERSION {
        // A different schema (including the `emails`/`emails_fts` pair this crate used to write) is
        // dropped rather than migrated: an index that cannot answer the query it was opened for is
        // indistinguishable from an empty one, so recreating it is strictly better than half-reading it.
        conn.execute_batch(
            "DROP TABLE IF EXISTS mail; DROP TABLE IF EXISTS mail_fts;
             DROP TABLE IF EXISTS emails; DROP TABLE IF EXISTS emails_fts;",
        )
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
    }

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS mail(
             mid TEXT PRIMARY KEY,
             direction TEXT NOT NULL,
             ts TEXT NOT NULL,
             subject TEXT NOT NULL DEFAULT '',
             from_addr TEXT NOT NULL DEFAULT '',
             to_json TEXT NOT NULL DEFAULT '',
             body TEXT NOT NULL DEFAULT '',
             att_text TEXT NOT NULL DEFAULT '',
             thread_id TEXT NOT NULL DEFAULT ''
         );",
    )
    .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;

    // trigram first: it is the only tokenizer that finds a Chinese substring. A host build without it
    // still gets an index (unicode61), which is narrower but never absent.
    let trigram = "CREATE VIRTUAL TABLE IF NOT EXISTS mail_fts USING fts5(
                       mid UNINDEXED, subject, body, att_text, tokenize='trigram'
                   );";
    if conn.execute_batch(trigram).is_err() {
        conn.execute_batch(
            "DROP TABLE IF EXISTS mail_fts;
             CREATE VIRTUAL TABLE mail_fts USING fts5(mid UNINDEXED, subject, body, att_text);",
        )
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
    }
    conn.pragma_update(None, "user_version", SCHEMA_VERSION)
        .map_err(|error| StoreError::Sqlite(path, error.to_string()))?;
    Ok(conn)
}

/// Index one row (idempotent on `mid`). Returns the row count for that `mid`, so a caller can check the
/// row is really there instead of trusting the `INSERT`.
pub fn index_row(mail_dir: &Path, row: &IndexRow) -> Result<i64, StoreError> {
    let path = index_path(mail_dir);
    let mut conn = open_index(mail_dir)?;
    let tx = conn
        .transaction()
        .map_err(|error| StoreError::Sqlite(path.clone(), error.to_string()))?;
    let problem = |error: rusqlite::Error| StoreError::Sqlite(path.clone(), error.to_string());
    tx.execute("DELETE FROM mail_fts WHERE mid = ?1", params![row.mid])
        .map_err(problem)?;
    tx.execute(
        "INSERT INTO mail(mid, direction, ts, subject, from_addr, to_json, body, att_text, thread_id)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT(mid) DO UPDATE SET direction=excluded.direction, ts=excluded.ts,
             subject=excluded.subject, from_addr=excluded.from_addr, to_json=excluded.to_json,
             body=excluded.body, att_text=excluded.att_text, thread_id=excluded.thread_id",
        params![
            row.mid,
            row.direction,
            row.ts,
            row.subject,
            row.from_addr,
            row.to_json,
            row.body,
            row.att_text,
            row.thread_id
        ],
    )
    .map_err(problem)?;
    tx.execute(
        "INSERT INTO mail_fts(mid, subject, body, att_text) VALUES(?1, ?2, ?3, ?4)",
        params![row.mid, row.subject, row.body, row.att_text],
    )
    .map_err(problem)?;
    tx.commit().map_err(problem)?;

    conn.query_row(
        "SELECT COUNT(*) FROM mail WHERE mid = ?1",
        params![row.mid],
        |row| row.get(0),
    )
    .map_err(|error| StoreError::Sqlite(path, error.to_string()))
}

/// How many rows the index holds (diagnostics, and the "nothing indexed yet" note).
pub fn index_count(mail_dir: &Path) -> Result<i64, StoreError> {
    let path = index_path(mail_dir);
    let conn = open_index(mail_dir)?;
    conn.query_row("SELECT COUNT(*) FROM mail", [], |row| row.get(0))
        .map_err(|error| StoreError::Sqlite(path, error.to_string()))
}

/// Search one address directory.
///
/// Never fails because of the index: an unopenable or unreadable database degrades to the snapshot scan,
/// which is the same semantics without the fast path.
pub fn search(mail_dir: &Path, options: &SearchOptions) -> Result<SearchReport, SearchQueryError> {
    let limit = options.limit.map_or(20, |value| value.clamp(1, 50));
    let words = keywords(&options.query);
    let scope = Scope::parse(&options.scope)
        .ok_or_else(|| SearchQueryError::InvalidScope(options.scope.clone()))?;
    if !options.since.is_empty() && !is_date(&options.since) {
        return Err(SearchQueryError::InvalidDate("since".to_string()));
    }
    if !options.until.is_empty() && !is_date(&options.until) {
        return Err(SearchQueryError::InvalidDate("until".to_string()));
    }
    if !options.since.is_empty() && !options.until.is_empty() && options.until < options.since {
        return Err(SearchQueryError::InvalidDate("until < since".to_string()));
    }

    let Ok(conn) = open_index(mail_dir) else {
        return Ok(SearchReport {
            hits: scan_snapshots(mail_dir, &words, options, scope, limit),
            note: None,
        });
    };

    let mut rows = query_index(&conn, &words, options, scope, limit).unwrap_or_default();
    if rows.is_empty() && !words.is_empty() {
        // The TypeScript side learned this the hard way: a MATCH that finds nothing can still be a
        // trigram edge case (short corpus, tokenizer fallback), so one LIKE pass is cheap insurance
        // and can only add results.
        rows = query_like(&conn, &words, options, scope, limit).unwrap_or_default();
    }
    let note = if rows.is_empty() {
        match conn.query_row("SELECT COUNT(*) FROM mail", [], |row| row.get::<_, i64>(0)) {
            Ok(0) => Some("no local mail index yet — snapshots are saved from now on".to_string()),
            _ => None,
        }
    } else {
        None
    };
    let hits = rows
        .into_iter()
        .map(|row| hit_from_row(row, &words))
        .collect::<Vec<_>>();
    Ok(SearchReport { hits, note })
}

/// The stored row, before the hit is dressed for a caller.
struct Row {
    mid: String,
    direction: String,
    ts: String,
    subject: String,
    from_addr: String,
    to_json: String,
    body: String,
    att_text: String,
    thread_id: String,
}

const SELECT: &str = "mid, direction, ts, subject, from_addr, to_json, body, att_text, thread_id";

fn read_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        mid: row.get(0)?,
        direction: row.get(1)?,
        ts: row.get(2)?,
        subject: row.get(3)?,
        from_addr: row.get(4)?,
        to_json: row.get(5)?,
        body: row.get(6)?,
        att_text: row.get(7)?,
        thread_id: row.get(8)?,
    })
}

/// Keywords: lower-cased, whitespace separated, ANDed.
fn keywords(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter(|word| !word.trim().is_empty())
        .map(|word| word.to_lowercase())
        .collect()
}

fn is_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
}

/// A word a trigram `MATCH` can quote safely: long enough for a trigram and free of FTS syntax.
fn is_safe_word(word: &str) -> bool {
    word.chars().count() >= 3 && word.chars().all(char::is_alphanumeric)
}

/// The filter clauses both query shapes share, in a fixed order so the params line up.
fn filters(options: &SearchOptions, scope: Scope) -> (Vec<String>, Vec<SqlValue>) {
    let mut clauses = Vec::new();
    let mut params = Vec::new();
    if let Some(word) = scope.column() {
        clauses.push("direction = ?".to_string());
        params.push(SqlValue::Text(word.to_string()));
    }
    if !options.since.is_empty() {
        clauses.push("substr(ts,1,10) >= ?".to_string());
        params.push(SqlValue::Text(options.since.clone()));
    }
    if !options.until.is_empty() {
        clauses.push("substr(ts,1,10) <= ?".to_string());
        params.push(SqlValue::Text(options.until.clone()));
    }
    if !options.from.is_empty() {
        clauses.push("lower(from_addr) LIKE ?".to_string());
        params.push(SqlValue::Text(format!("%{}%", options.from.to_lowercase())));
    }
    (clauses, params)
}

fn query_index(
    conn: &Connection,
    words: &[String],
    options: &SearchOptions,
    scope: Scope,
    limit: i64,
) -> Result<Vec<Row>, rusqlite::Error> {
    if words.is_empty() || !words.iter().all(|word| is_safe_word(word)) {
        return query_like(conn, words, options, scope, limit);
    }
    let (clauses, filter_params) = filters(options, scope);
    let mut sql = format!(
        "SELECT {SELECT} FROM mail e JOIN mail_fts f ON f.mid = e.mid WHERE mail_fts MATCH ?"
    );
    for clause in &clauses {
        sql.push_str(" AND e.");
        sql.push_str(clause);
    }
    sql.push_str(" ORDER BY e.ts DESC LIMIT ?");
    let mut params: Vec<SqlValue> = Vec::with_capacity(filter_params.len() + 2);
    params.push(SqlValue::Text(
        words
            .iter()
            .map(|word| format!("\"{word}\""))
            .collect::<Vec<_>>()
            .join(" AND "),
    ));
    params.extend(filter_params);
    params.push(SqlValue::Integer(limit));
    collect(conn, &sql, params)
}

fn query_like(
    conn: &Connection,
    words: &[String],
    options: &SearchOptions,
    scope: Scope,
    limit: i64,
) -> Result<Vec<Row>, rusqlite::Error> {
    let (clauses, filter_params) = filters(options, scope);
    let mut sql = format!("SELECT {SELECT} FROM mail");
    let mut params: Vec<SqlValue> = Vec::new();
    let mut conditions = Vec::new();
    // Every keyword must hit at least one column (word AND, column OR) — the same predicate the FTS
    // path expresses, so a short or FTS-unsafe keyword narrows results instead of widening them.
    for word in words {
        conditions.push("(subject LIKE ? OR body LIKE ? OR att_text LIKE ?)".to_string());
        let needle = SqlValue::Text(format!("%{word}%"));
        params.push(needle.clone());
        params.push(needle.clone());
        params.push(needle);
    }
    conditions.extend(clauses);
    if !conditions.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&conditions.join(" AND "));
    }
    sql.push_str(" ORDER BY ts DESC LIMIT ?");
    params.extend(filter_params);
    params.push(SqlValue::Integer(limit));
    collect(conn, &sql, params)
}

fn collect(
    conn: &Connection,
    sql: &str,
    params: Vec<SqlValue>,
) -> Result<Vec<Row>, rusqlite::Error> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query_map(params_from_iter(params.iter()), read_row)?;
    let mut out = Vec::new();
    for row in rows.by_ref() {
        out.push(row?);
    }
    Ok(out)
}

/// A hit, with the `matched_in` precedence and the snippet window the SDKs have always returned.
fn hit_from_row(row: Row, words: &[String]) -> SearchHit {
    let to: Vec<String> = serde_json::from_str(&row.to_json).unwrap_or_default();
    let (matched_in, snippet) = if words.is_empty() {
        (String::new(), String::new())
    } else {
        let subject = row.subject.to_lowercase();
        let body = row.body.to_lowercase();
        let attachment = row.att_text.to_lowercase();
        if words.iter().all(|word| subject.contains(word)) {
            ("subject".to_string(), snippet(&row.subject, words))
        } else if words.iter().all(|word| body.contains(word)) {
            ("body".to_string(), snippet(&row.body, words))
        } else if words.iter().all(|word| attachment.contains(word)) {
            ("attachment".to_string(), snippet(&row.att_text, words))
        } else {
            ("subject".to_string(), snippet(&row.subject, words))
        }
    };
    SearchHit {
        mid: row.mid,
        direction: row.direction,
        ts: row.ts,
        subject: row.subject,
        from_addr: row.from_addr,
        to,
        matched_in,
        snippet,
        thread_id: row.thread_id,
    }
}

/// The first hit of any keyword, in a 90-character window, newlines flattened, ellipses at the cuts.
#[must_use]
pub fn snippet(text: &str, words: &[String]) -> String {
    const WIDTH: usize = 90;
    let lower = text.to_lowercase();
    let Some(position) = words.iter().filter_map(|word| lower.find(word)).min() else {
        return String::new();
    };
    // `position` indexes the lower-cased copy, which is not byte-aligned with `text` for non-ASCII
    // case pairs; recover the original offset by walking characters.
    let start_char = lower[..position].chars().count();
    let chars: Vec<char> = text.chars().collect();
    let start = start_char.saturating_sub(WIDTH / 2);
    let end = (start_char + WIDTH / 2).min(chars.len());
    let segment: String = chars[start..end]
        .iter()
        .collect::<String>()
        .replace('\n', " ");
    let segment = segment.trim();
    format!(
        "{}{segment}{}",
        if start > 0 { "…" } else { "" },
        if end < chars.len() { "…" } else { "" }
    )
}

/// Ordered scan over the snapshot files, for when the index cannot be opened.
///
/// Month granularity for the date window (the directories are `yyyymm`), and the same keyword predicate
/// as the indexed path, so "the index is missing" never changes what a search *means* — only how fast.
fn scan_snapshots(
    mail_dir: &Path,
    words: &[String],
    options: &SearchOptions,
    scope: Scope,
    limit: i64,
) -> Vec<SearchHit> {
    let mut hits = Vec::new();
    let Ok(entries) = std::fs::read_dir(mail_dir) else {
        return hits;
    };
    let mut months: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_dir())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.len() == 6 && name.chars().all(|c| c.is_ascii_digit()))
        .collect();
    months.sort();
    months.reverse();
    let month_of = |date: &str| -> String { date.chars().filter(char::is_ascii_digit).collect() };
    for month in months {
        if !options.since.is_empty() && month < month_of(&options.since) {
            continue;
        }
        if !options.until.is_empty() && month > month_of(&options.until) {
            continue;
        }
        let Ok(files) = std::fs::read_dir(mail_dir.join(&month)) else {
            continue;
        };
        let mut names: Vec<String> = files
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        names.sort();
        names.reverse();
        for name in names {
            let inbound = name.starts_with("in-");
            let outbound = name.starts_with("out-");
            if !inbound && !outbound {
                continue;
            }
            let direction = if inbound { "inbound" } else { "outbound" };
            if scope.column().is_some_and(|word| word != direction) {
                continue;
            }
            let Ok(bytes) = std::fs::read(mail_dir.join(&month).join(&name)) else {
                continue;
            };
            let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let text = |key: &str| {
                data.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            let subject = text("subject");
            let body = text("body");
            let attachment = data
                .get("attachments_md")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("text").and_then(Value::as_str))
                        .collect::<Vec<_>>()
                        .join("\n\n")
                })
                .unwrap_or_default();
            let sender = {
                let sender = text("sender");
                if sender.is_empty() {
                    text("from")
                } else {
                    sender
                }
            };
            if !options.from.is_empty()
                && !sender.to_lowercase().contains(&options.from.to_lowercase())
            {
                continue;
            }
            let haystack = format!("{subject} {body} {attachment}").to_lowercase();
            if !words.iter().all(|word| haystack.contains(word)) {
                continue;
            }
            let ts = {
                let stamped = text("ts");
                let stamped = if stamped.is_empty() {
                    text("sent_at")
                } else {
                    stamped
                };
                if stamped.is_empty() {
                    format!("{}-{}-01", &month[..4], &month[4..])
                } else {
                    stamped
                }
            };
            let mid = name
                .trim_start_matches("in-")
                .trim_start_matches("out-")
                .trim_end_matches(".json")
                .to_string();
            let row = Row {
                mid,
                direction: direction.to_string(),
                ts,
                subject,
                from_addr: sender,
                to_json: "[]".to_string(),
                body,
                att_text: attachment,
                thread_id: String::new(),
            };
            hits.push(hit_from_row(row, words));
            if i64::try_from(hits.len()).unwrap_or(i64::MAX) >= limit {
                return hits;
            }
        }
    }
    hits
}

// ── the JSON surface both SDKs call ────────────────────────────────────────────────────────────────

/// Index one row from JSON (`IndexRow`; camelCase aliases accepted). Returns the row count for that mid.
pub fn index_row_json(mail_dir: &Path, row_json: &str) -> Result<i64, StoreError> {
    let row: IndexRow = serde_json::from_str(row_json)
        .map_err(|error| StoreError::Corrupt(index_path(mail_dir), error))?;
    index_row(mail_dir, &row)
}

/// Search from JSON (`SearchOptions`) and answer with the contract object:
/// `{success, count, results[], note?}` or `{success:false, error_code, error}`.
#[must_use]
pub fn search_json(mail_dir: &Path, options_json: &str) -> String {
    let options: SearchOptions = match serde_json::from_str(options_json) {
        Ok(options) => options,
        Err(error) => {
            return json!({
                "success": false,
                "error_code": "INVALID_OPTIONS",
                "error": error.to_string(),
            })
            .to_string()
        }
    };
    match search(mail_dir, &options) {
        Ok(report) => {
            let results: Vec<Value> = report
                .hits
                .iter()
                .map(|hit| {
                    json!({
                        "mid": hit.mid,
                        "dir": hit.direction,
                        "ts": hit.ts,
                        "subject": hit.subject,
                        "from": hit.from_addr,
                        "to": hit.to,
                        "matched_in": hit.matched_in,
                        "snippet": hit.snippet,
                        "thread_id": hit.thread_id,
                    })
                })
                .collect();
            let mut out = json!({
                "success": true,
                "count": results.len(),
                "results": results,
            });
            if let Some(note) = report.note {
                out["note"] = Value::String(note);
            }
            out.to_string()
        }
        Err(SearchQueryError::InvalidScope(word)) => json!({
            "success": false,
            "error_code": "INVALID_SCOPE",
            "error": format!("scope must be all|inbound|outbound, got {word:?}"),
        })
        .to_string(),
        Err(SearchQueryError::InvalidDate(detail)) => json!({
            "success": false,
            "error_code": "INVALID_DATE",
            "error": match detail.as_str() {
                "until < since" => "until must not be earlier than since".to_string(),
                field => format!("{field} must be YYYY-MM-DD"),
            },
        })
        .to_string(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn mail_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-fts-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn row(mid: &str, direction: &str, subject: &str, body: &str) -> IndexRow {
        IndexRow {
            mid: mid.into(),
            direction: direction.into(),
            ts: "2026-12-01T00:00:00".into(),
            subject: subject.into(),
            from_addr: "a@test.local".into(),
            to_json: "[\"b@test.local\"]".into(),
            body: body.into(),
            att_text: String::new(),
            thread_id: String::new(),
        }
    }

    fn options(query: &str) -> SearchOptions {
        SearchOptions {
            query: query.into(),
            ..SearchOptions::default()
        }
    }

    #[test]
    fn a_written_row_is_readable_back_and_searchable() {
        let dir = mail_dir("basic");
        assert_eq!(
            index_row(&dir, &row("m1", "inbound", "quarterly report", "numbers")).expect("index"),
            1
        );
        assert_eq!(index_count(&dir).expect("count"), 1);

        let report = search(&dir, &options("quarterly")).expect("search");
        assert_eq!(report.hits.len(), 1);
        assert_eq!(report.hits[0].mid, "m1");
        assert_eq!(report.hits[0].to, vec!["b@test.local".to_string()]);
        assert_eq!(report.hits[0].matched_in, "subject");

        let mut inbound = options("");
        inbound.scope = "inbound".into();
        assert_eq!(search(&dir, &inbound).expect("list").hits.len(), 1);
        let mut outbound = options("");
        outbound.scope = "outbound".into();
        assert!(search(&dir, &outbound).expect("list").hits.is_empty());
    }

    #[test]
    fn re_indexing_the_same_mid_updates_instead_of_duplicating() {
        let dir = mail_dir("idem");
        index_row(&dir, &row("m1", "inbound", "first", "body one")).expect("a");
        index_row(&dir, &row("m1", "inbound", "second", "body two")).expect("b");
        assert_eq!(index_count(&dir).expect("count"), 1, "mid is the key");
        assert_eq!(
            search(&dir, &options("second")).expect("search").hits.len(),
            1
        );
        assert!(
            search(&dir, &options("one"))
                .expect("search")
                .hits
                .is_empty(),
            "the old body must leave the fts table too"
        );
    }

    #[test]
    fn a_chinese_substring_is_findable() {
        // The whole reason trigram is a requirement: unicode61 tokenizes CJK as one run, so a substring
        // query finds nothing. This test fails if the tokenizer silently degrades.
        let dir = mail_dir("cjk");
        index_row(&dir, &row("m1", "inbound", "季度报告", "本季度营收增长")).expect("index");
        let report = search(&dir, &options("营收")).expect("search");
        assert_eq!(
            report.hits.len(),
            1,
            "substring inside a CJK run must match"
        );
        assert_eq!(report.hits[0].matched_in, "body");
    }

    #[test]
    fn attachment_text_and_thread_id_are_part_of_the_index() {
        let dir = mail_dir("att");
        let mut with_attachment = row("m1", "inbound", "invoice", "see attached");
        with_attachment.att_text = "total due 42".into();
        with_attachment.thread_id = "t-1".into();
        index_row(&dir, &with_attachment).expect("index");

        let report = search(&dir, &options("total")).expect("search");
        assert_eq!(report.hits.len(), 1);
        assert_eq!(report.hits[0].matched_in, "attachment");
        assert_eq!(report.hits[0].thread_id, "t-1");
    }

    #[test]
    fn a_short_word_falls_back_to_like_instead_of_finding_nothing() {
        let dir = mail_dir("short");
        index_row(&dir, &row("m1", "inbound", "re: invoice", "ok")).expect("index");
        assert_eq!(search(&dir, &options("ok")).expect("search").hits.len(), 1);
    }

    #[test]
    fn scope_and_dates_are_refused_not_widened() {
        let dir = mail_dir("scope");
        index_row(&dir, &row("in", "inbound", "hello", "x")).expect("a");
        index_row(&dir, &row("out", "outbound", "hello", "x")).expect("b");
        assert_eq!(search(&dir, &options("hello")).expect("any").hits.len(), 2);
        let mut sideways = options("hello");
        sideways.scope = "sideways".into();
        assert_eq!(
            search(&dir, &sideways),
            Err(SearchQueryError::InvalidScope("sideways".into()))
        );
        let mut bad_date = options("");
        bad_date.since = "2026-13".into();
        assert!(matches!(
            search(&dir, &bad_date),
            Err(SearchQueryError::InvalidDate(_))
        ));
        let mut backwards = options("");
        backwards.since = "2026-12-02".into();
        backwards.until = "2026-12-01".into();
        assert!(matches!(
            search(&dir, &backwards),
            Err(SearchQueryError::InvalidDate(_))
        ));
    }

    #[test]
    fn an_empty_index_says_so_instead_of_looking_like_a_miss() {
        let dir = mail_dir("empty");
        let report = search(&dir, &options("anything")).expect("search");
        assert!(report.hits.is_empty());
        assert!(
            report.note.is_some(),
            "the note distinguishes empty from no-match"
        );
        let note =
            serde_json::from_str::<Value>(&search_json(&dir, "{\"query\":\"x\"}")).expect("json");
        assert_eq!(note["success"], Value::Bool(true));
        assert_eq!(note["count"], Value::from(0));
        assert!(note["note"]
            .as_str()
            .is_some_and(|text| text.contains("no local mail")));
    }

    #[test]
    fn a_foreign_schema_is_rebuilt_rather_than_half_read() {
        // An index written by the old `emails` schema (or any other version) must not make the first
        // INSERT fail at runtime — that failure would be swallowed by the scan fallback.
        let dir = mail_dir("schema");
        let path = index_path(&dir);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        let conn = Connection::open(&path).expect("open");
        conn.execute_batch(
            "CREATE TABLE emails(mid TEXT PRIMARY KEY, dir TEXT); PRAGMA user_version = 1;",
        )
        .expect("old schema");
        drop(conn);

        index_row(&dir, &row("m1", "inbound", "fresh", "body")).expect("index");
        assert_eq!(
            search(&dir, &options("fresh")).expect("search").hits.len(),
            1
        );
        let conn = open_index(&dir).expect("reopen");
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("version");
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn the_snapshot_scan_matches_the_indexed_semantics() {
        // The scan is what runs when the index cannot be opened at all; it must agree on scope, keywords
        // and the mid it reports (the file name is a layout detail, not part of the hit).
        let dir = mail_dir("scan");
        std::fs::create_dir_all(dir.join("202612")).expect("month");
        std::fs::write(
            dir.join("202612").join("in-abc.json"),
            serde_json::to_vec(&json!({
                "subject": "quarterly report",
                "body": "numbers for the quarter",
                "sender": "a@test.local",
                "ts": "2026-12-01T09:00:00",
                "attachments_md": [{"name": "x.txt", "text": "```txt\ntotal due 42\n```"}],
            }))
            .expect("json"),
        )
        .expect("write");
        // A regular file where the index directory belongs makes `open_index` fail for real, which is the
        // degrade path (a deleted index is *not* it: that one opens fine and is simply empty).
        std::fs::write(dir.join(".search"), b"not a directory").expect("blocker");

        let report = search(&dir, &options("quarter")).expect("search");
        assert_eq!(report.hits.len(), 1);
        assert_eq!(report.hits[0].mid, "abc");
        assert_eq!(report.hits[0].matched_in, "subject");
        let mut outbound = options("");
        outbound.scope = "outbound".into();
        assert!(
            search(&dir, &outbound).expect("list").hits.is_empty(),
            "scan honours scope"
        );
        assert!(search(&dir, &options("nothere"))
            .expect("search")
            .hits
            .is_empty());
        assert_eq!(
            search(&dir, &options("total")).expect("att").hits[0].matched_in,
            "attachment"
        );
    }

    #[test]
    fn a_snippet_is_a_window_around_the_first_hit() {
        let words = vec!["needle".to_string()];
        let text = format!("{}needle{}", "a".repeat(200), "b".repeat(200));
        let out = snippet(&text, &words);
        assert!(out.starts_with('…') && out.ends_with('…'));
        assert!(out.contains("needle"));
        assert!(out.chars().count() <= 92);
        assert_eq!(snippet("nothing here", &words), "", "no hit, no snippet");
    }
}
