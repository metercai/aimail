//! `search_mail`: what a query means before the store is touched.
//!
//! Search is the tool where a lenient argument silently becomes a wrong answer — a `limit` of
//! `"0"` returning nothing, a `scope` typo searching everything, a reversed date window
//! returning an empty list that reads as "no such mail". So the whole argument contract lives
//! here, together with the two text helpers whose output a model actually reads (the FTS
//! query string and the hit snippet).

use serde_json::{json, Value};

/// Scope values the tool accepts, in the order the schema declares them.
pub const SCOPES: [&str; 3] = ["all", "inbound", "outbound"];

/// Hard ceiling on rows returned, and the floor: `limit` is clamped, never rejected.
pub const LIMIT_MIN: i64 = 1;
/// See [`LIMIT_MIN`].
pub const LIMIT_MAX: i64 = 50;
/// What a missing or unparseable `limit` means.
pub const LIMIT_DEFAULT: i64 = 20;

/// Extensions whose attachment text is indexed with the snapshot.
pub const TEXT_ATTACHMENT_EXTS: [&str; 20] = [
    ".txt",
    ".md",
    ".markdown",
    ".json",
    ".csv",
    ".eml",
    ".log",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".html",
    ".py",
    ".js",
    ".ts",
    ".rs",
    ".sh",
    ".ini",
    ".conf",
    ".rst",
];

/// Largest attachment (bytes) whose text is inlined and indexed.
pub const TEXT_ATTACHMENT_MAX_BYTES: u64 = 512 * 1024;

/// A validated search: every argument already normalised, nothing left to re-check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    /// `all` | `inbound` | `outbound`.
    pub scope: String,
    /// `YYYY-MM-DD` or empty.
    pub since: String,
    /// `YYYY-MM-DD` or empty.
    pub until: String,
    /// Sender substring, lowercased; empty means no filter.
    pub from: String,
    /// Clamped row cap, always within [`LIMIT_MIN`]..=[`LIMIT_MAX`].
    pub limit: i64,
    /// Lowercased keywords, whitespace dropped.
    pub words: Vec<String>,
}

/// Validate and normalise the tool arguments.
///
/// # Errors
///
/// The returned object is the exact envelope the tool returns today:
/// `{"success": false, "error_code": …, "error": …}`. Codes: `INVALID_SCOPE`, `INVALID_DATE`.
pub fn validate(
    scope: &str,
    since: &str,
    until: &str,
    from: &str,
    limit: Option<&Value>,
    query: &str,
) -> Result<SearchQuery, Value> {
    if !SCOPES.contains(&scope) {
        return Err(json!({
            "success": false,
            "error_code": "INVALID_SCOPE",
            "error": format!("scope must be all|inbound|outbound, got '{scope}'"),
        }));
    }
    for (label, value) in [("since", since), ("until", until)] {
        if !value.is_empty() && !is_date(value) {
            return Err(json!({
                "success": false,
                "error_code": "INVALID_DATE",
                "error": format!("{label} must be YYYY-MM-DD, got '{value}'"),
            }));
        }
    }
    if !since.is_empty() && !until.is_empty() && until < since {
        return Err(json!({
            "success": false,
            "error_code": "INVALID_DATE",
            "error": "until must not be earlier than since",
        }));
    }
    Ok(SearchQuery {
        scope: scope.to_string(),
        since: since.to_string(),
        until: until.to_string(),
        from: from.to_lowercase(),
        limit: clamp_limit(limit),
        words: words_of(query),
    })
}

/// `^\d{4}-\d{2}-\d{2}$`.
///
/// ASCII digits only: the shipped regex would also accept non-ASCII decimal digits, which no
/// calendar ever produced here. Narrowing a date parser can only refuse an input the store
/// cannot contain, never accept a wrong one.
#[must_use]
pub fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10 {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        match index {
            4 | 7 => {
                if *byte != b'-' {
                    return false;
                }
            }
            _ => {
                if !byte.is_ascii_digit() {
                    return false;
                }
            }
        }
    }
    true
}

/// `max(1, min(int(limit), 50))`, with `20` for anything the shipped code failed to parse.
///
/// The input is JSON so the conversion rules are the shipped ones: numbers truncate toward
/// zero, a numeric string is parsed (surrounding whitespace tolerated), booleans are 1/0, and
/// everything else falls back to the default rather than to "no rows".
#[must_use]
pub fn clamp_limit(limit: Option<&Value>) -> i64 {
    let raw = match limit {
        None | Some(Value::Null) => LIMIT_DEFAULT,
        Some(Value::Bool(flag)) => i64::from(*flag),
        Some(Value::Number(number)) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|value| value.trunc() as i64))
            .unwrap_or(LIMIT_DEFAULT),
        Some(Value::String(text)) => text.trim().parse::<i64>().unwrap_or(LIMIT_DEFAULT),
        Some(_) => LIMIT_DEFAULT,
    };
    raw.clamp(LIMIT_MIN, LIMIT_MAX)
}

/// Keywords: split on whitespace, lowercased, empties dropped.
#[must_use]
pub fn words_of(query: &str) -> Vec<String> {
    query
        .split_whitespace()
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// Whether every keyword can go to the trigram index (each ≥ 3 chars, alphanumeric only).
///
/// Short or punctuation-bearing keywords take the `LIKE` path; the results must be identical
/// either way, which is why this is a documented predicate and not an inline `if`.
#[must_use]
pub fn is_fts_safe(words: &[String]) -> bool {
    words
        .iter()
        .all(|word| word.chars().count() >= 3 && word.chars().all(char::is_alphanumeric))
}

/// `"w1" AND "w2"` — each keyword quoted so FTS syntax in the input cannot become a query.
#[must_use]
pub fn fts_query(words: &[String]) -> String {
    words
        .iter()
        .map(|word| format!("\"{word}\""))
        .collect::<Vec<String>>()
        .join(" AND ")
}

/// A window of `width` characters around the first keyword hit, `…` when the text is clipped.
///
/// The first hit wins across keywords *in the caller's order*, and an empty string means "no
/// hit" — the caller then shows the head of the body instead of a bogus snippet.
#[must_use]
pub fn make_snippet(text: &str, words: &[String], width: usize) -> String {
    // Character indices, not bytes: a snippet cut through a multi-byte character would panic
    // or render as noise, and mail bodies are routinely non-ASCII.
    let chars: Vec<char> = text.chars().collect();
    let lowered: Vec<char> = text.to_lowercase().chars().collect();
    let mut position: Option<usize> = None;
    for word in words {
        let needle: Vec<char> = word.chars().collect();
        if needle.is_empty() || needle.len() > lowered.len() {
            continue;
        }
        if let Some(found) = lowered
            .windows(needle.len())
            .position(|window| window == needle.as_slice())
        {
            position = Some(found);
            break;
        }
    }
    let Some(pos) = position else {
        return String::new();
    };
    let half = width / 2;
    let start = pos.saturating_sub(half);
    let end = pos.saturating_add(half).min(chars.len());
    if start >= end {
        return String::new();
    }
    let segment: String = chars[start..end]
        .iter()
        .collect::<String>()
        .replace('\n', " ")
        .trim()
        .to_string();
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    out.push_str(&segment);
    if end < chars.len() {
        out.push('…');
    }
    out
}

/// `"to"` normalised to a JSON array of addresses: list, `{to|cc}` object, or comma string.
///
/// The snapshot stores this string, and the index reads it back — so the byte shape (comma +
/// space, no `ensure_ascii`) is part of the data on disk, not a formatting preference.
#[must_use]
pub fn norm_to_json(value: &Value) -> String {
    let items: Vec<String> = match value {
        Value::Array(entries) => entries.iter().map(string_of).collect(),
        Value::Object(map) => {
            // `v.get("to") or v.get("cc") or []` — an empty `to` falls through to `cc`.
            let candidate = match map.get("to") {
                Some(Value::Array(entries)) if !entries.is_empty() => Some(entries),
                _ => match map.get("cc") {
                    Some(Value::Array(entries)) => Some(entries),
                    _ => None,
                },
            };
            candidate
                .map(|entries| entries.iter().map(string_of).collect())
                .unwrap_or_default()
        }
        Value::String(text) => text
            .split(',')
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect(),
        _ => Vec::new(),
    };
    let encoded: Vec<String> = items
        .iter()
        .map(|item| serde_json::to_string(item).unwrap_or_else(|_| "\"\"".to_string()))
        .collect();
    format!("[{}]", encoded.join(", "))
}

fn string_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Whether an attachment's text is inlined: a text extension and within the size cap.
#[must_use]
pub fn is_text_attachment(extension: &str, size_bytes: u64) -> bool {
    let lower = extension.to_lowercase();
    TEXT_ATTACHMENT_EXTS.contains(&lower.as_str()) && size_bytes <= TEXT_ATTACHMENT_MAX_BYTES
}

/// Which column a hit came from, and the snippet shown for it: `search_mail`'s per-row shaping.
///
/// The order is the shipped one — subject, then body, then attachment text — and a row that the
/// SQL already matched but whose columns fail the keyword test is reported as a `subject` hit
/// with the subject as the source. That fallback looks odd and is kept: it is what the shipped
/// tool returns, and changing it changes what users see for the same query.
#[must_use]
pub fn match_of(words: &[String], subject: &str, body: &str, att_text: &str) -> (String, String) {
    if words.is_empty() {
        return (String::new(), String::new());
    }
    let hits = |text: &str| -> bool {
        !text.is_empty() && {
            let lower = text.to_lowercase();
            words.iter().all(|word| lower.contains(word.as_str()))
        }
    };
    let (matched_in, source) = if hits(subject) {
        ("subject", subject)
    } else if hits(body) {
        ("body", body)
    } else if hits(att_text) {
        ("attachment", att_text)
    } else {
        ("subject", subject)
    };
    (matched_in.to_string(), make_snippet(source, words, 90))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn valid() -> SearchQuery {
        validate("all", "", "", "", None, "").expect("the empty query is legal")
    }

    #[test]
    fn scope_and_dates_are_refused_with_the_shipped_envelopes() {
        let bad_scope = validate("inbox", "", "", "", None, "").expect_err("bad scope");
        assert_eq!(bad_scope["error_code"], json!("INVALID_SCOPE"));
        assert_eq!(
            bad_scope["error"],
            json!("scope must be all|inbound|outbound, got 'inbox'")
        );

        let bad_date = validate("all", "2026-1-1", "", "", None, "").expect_err("bad date");
        assert_eq!(bad_date["error_code"], json!("INVALID_DATE"));
        assert_eq!(
            bad_date["error"],
            json!("since must be YYYY-MM-DD, got '2026-1-1'")
        );

        let reversed =
            validate("all", "2026-12-02", "2026-12-01", "", None, "").expect_err("reversed window");
        assert_eq!(
            reversed["error"],
            json!("until must not be earlier than since")
        );
    }

    #[test]
    fn dates_are_exactly_ten_characters_with_dashes_in_place() {
        assert!(is_date("2026-12-01"));
        assert!(!is_date("2026-12-1"));
        assert!(!is_date("20261201"));
        assert!(!is_date("2026_12_01"));
        assert!(!is_date(""));
        assert!(!is_date("2026-12-01T00"));
    }

    #[test]
    fn limit_is_clamped_never_rejected() {
        assert_eq!(clamp_limit(None), 20);
        assert_eq!(clamp_limit(Some(&json!(0))), 1);
        assert_eq!(clamp_limit(Some(&json!(500))), 50);
        assert_eq!(clamp_limit(Some(&json!(7))), 7);
        assert_eq!(clamp_limit(Some(&json!(7.9))), 7, "int() truncates");
        assert_eq!(clamp_limit(Some(&json!(-3))), 1);
        assert_eq!(clamp_limit(Some(&json!(" 12 "))), 12);
        assert_eq!(
            clamp_limit(Some(&json!("12.5"))),
            20,
            "unparseable → default"
        );
        assert_eq!(clamp_limit(Some(&json!("abc"))), 20);
        assert_eq!(clamp_limit(Some(&json!(true))), 1);
        assert_eq!(clamp_limit(Some(&json!([3]))), 20);
    }

    #[test]
    fn keywords_are_lowercased_and_fts_is_only_for_long_alnum_ones() {
        assert_eq!(
            words_of("  Hello   WORLD  "),
            vec!["hello".to_string(), "world".to_string()]
        );
        assert!(words_of("   ").is_empty());
        assert!(is_fts_safe(&words_of("hello world")));
        assert!(
            !is_fts_safe(&words_of("hi there")),
            "2-char keyword takes LIKE"
        );
        assert!(!is_fts_safe(&words_of("a@b.com")), "punctuation takes LIKE");
        assert_eq!(
            fts_query(&words_of("hello world")),
            "\"hello\" AND \"world\""
        );
    }

    #[test]
    fn the_snippet_windows_around_the_first_hit() {
        let words = words_of("needle");
        assert_eq!(make_snippet("hay needle hay", &words, 10), "hay needl…");
        assert_eq!(make_snippet("needle at the start", &words, 10), "needl…");
        assert_eq!(make_snippet("no match here", &words, 10), "");
        assert_eq!(
            make_snippet("line\nneedle", &words, 8),
            "…ine need…",
            "newlines become spaces so the snippet cannot break the renderer"
        );
        assert_eq!(
            make_snippet("角色 需求文档", &words_of("需求"), 6),
            "角色 需求文…",
            "indices are characters: a byte slice would cut the CJK text in half"
        );
    }

    #[test]
    fn to_is_normalised_to_the_stored_array_text() {
        assert_eq!(
            norm_to_json(&json!("a@x, b@x ,, c@x")),
            "[\"a@x\", \"b@x\", \"c@x\"]"
        );
        assert_eq!(norm_to_json(&json!(["a@x", "b@x"])), "[\"a@x\", \"b@x\"]");
        assert_eq!(
            norm_to_json(&json!({"to": ["a@x"], "cc": ["c@x"]})),
            "[\"a@x\"]"
        );
        assert_eq!(
            norm_to_json(&json!({"cc": ["c@x"]})),
            "[\"c@x\"]",
            "the object form falls back to cc"
        );
        assert_eq!(norm_to_json(&json!(null)), "[]");
        assert_eq!(norm_to_json(&json!("")), "[]");
    }

    #[test]
    fn text_attachments_are_extension_and_size_gated() {
        assert!(is_text_attachment(".MD", 10));
        assert!(is_text_attachment(".txt", TEXT_ATTACHMENT_MAX_BYTES));
        assert!(!is_text_attachment(".txt", TEXT_ATTACHMENT_MAX_BYTES + 1));
        assert!(!is_text_attachment(".png", 10));
        assert!(!is_text_attachment("", 0));
    }

    #[test]
    fn a_valid_query_carries_its_normalised_fields() {
        let query = validate(
            "inbound",
            "2026-12-01",
            "2026-12-02",
            "Alice@X.Y",
            Some(&json!("5")),
            "Invoice  Paid",
        )
        .expect("legal");
        assert_eq!(query.scope, "inbound");
        assert_eq!(query.from, "alice@x.y");
        assert_eq!(query.limit, 5);
        assert_eq!(query.words, vec!["invoice".to_string(), "paid".to_string()]);
        assert_eq!(valid().scope, "all");
    }
}
