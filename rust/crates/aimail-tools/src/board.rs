//! The six board tools: handle validation, id derivation, and the exact path built.
//!
//! A board is addressed by its `.a2a@` mail address; the 20-hex id in the URL path is derived
//! locally from that address, the same derivation the gateway uses. The refusal rules exist
//! because a board id or a task id used as a handle used to produce a *wrong* URL instead of
//! an error (N4) — a 404 the caller could not tell apart from "not a member".
//!
//! Everything here is pure: the caller supplies the member address, the gateway URL and the
//! token. That is why the vectors can pin the bytes on the wire without a network.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// `sha256(lower(trim(address)))[:20]`, hex — empty for an empty address.
#[must_use]
pub fn board_id_of(board_address: &str) -> String {
    let address = board_address.trim().to_lowercase();
    if address.is_empty() {
        return String::new();
    }
    let digest = Sha256::digest(address.as_bytes());
    let mut hex = String::with_capacity(20);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
        if hex.len() >= 20 {
            break;
        }
    }
    hex.truncate(20);
    hex
}

/// Validate an agent-supplied board handle → the board id, or the message to show.
///
/// Accepts only a `.a2a@` address. Anything that looks like an internal id is refused
/// locally with an actionable error, before any request is built.
///
/// # Errors
///
/// The returned string is the caller-facing message; it is what the tool returns inside
/// `{"error": …}`, so its wording is part of the surface and is pinned by the vectors.
pub fn normalize_board(handle: &str) -> Result<String, String> {
    let h = handle.trim();
    if h.is_empty() {
        return Err("board (the board's .a2a@ address) is required".to_string());
    }
    if is_hex20(h) || h.starts_with("t_") || h.starts_with("b_") {
        return Err(format!(
            "board must be the board's .a2a@ address (got \"{h}\"); pass the address shown in \
             the board invitation, not a board id or task id"
        ));
    }
    if !h.to_lowercase().contains(".a2a@") {
        return Err(format!(
            "board must be a board address like xk9mp2q.a2a@mail.example.com (got \"{h}\")"
        ));
    }
    Ok(board_id_of(h))
}

fn is_hex20(text: &str) -> bool {
    text.len() == 20 && text.chars().all(|ch| ch.is_ascii_hexdigit())
}

/// `urllib.parse.quote(s)` with the default safe set: `A-Z a-z 0-9 _ . - ~` and `/`.
///
/// Hand-rolled rather than pulled from a crate because the exact byte set is the contract:
/// `quote` keeps `/`, encodes everything else as uppercase `%XX` of the UTF-8 bytes, and a
/// board address or task id with a space must land on the wire as `%20`, not `+`.
#[must_use]
pub fn quote(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'.' | b'-' | b'~' | b'/');
        if keep {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// One board call, fully shaped: method, path (member email included), JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardRequest {
    /// HTTP method.
    pub method: &'static str,
    /// Path *and* query, with `email=<member>` appended the way the board contract expects.
    pub path: String,
    /// JSON body; empty object for the GETs (the shipped helper always sends one).
    pub body: Value,
}

/// The error envelope every board tool returns instead of a request.
#[must_use]
pub fn error_envelope(message: &str) -> Value {
    json!({ "error": message })
}

fn assemble(
    board: &str,
    member: &str,
    method: &'static str,
    path: &str,
    body: Value,
) -> Result<BoardRequest, String> {
    let board_id = normalize_board(board)?;
    let path = path.replace("{board_id}", &board_id);
    let separator = if path.contains('?') { '&' } else { '?' };
    Ok(BoardRequest {
        method,
        path: format!("{path}{separator}email={}", quote(member)),
        body,
    })
}

/// `GET /api/v1/board/{id}/status`.
///
/// # Errors
///
/// The handle is not a board address (see [`normalize_board`]).
pub fn status(board: &str, member: &str) -> Result<BoardRequest, String> {
    assemble(
        board,
        member,
        "GET",
        "/api/v1/board/{board_id}/status",
        json!({}),
    )
}

/// `GET /api/v1/board/{id}/tasks` with optional `status` / `assignee` filters.
///
/// # Errors
///
/// The handle is not a board address.
pub fn task_list(
    board: &str,
    status: &str,
    assignee: &str,
    member: &str,
) -> Result<BoardRequest, String> {
    let mut params: Vec<String> = Vec::new();
    if !status.is_empty() {
        params.push(format!("status={}", quote(status)));
    }
    if !assignee.is_empty() {
        params.push(format!("assignee={}", quote(assignee)));
    }
    let query = if params.is_empty() {
        String::new()
    } else {
        format!("?{}", params.join("&"))
    };
    assemble(
        board,
        member,
        "GET",
        &format!("/api/v1/board/{{board_id}}/tasks{query}"),
        json!({}),
    )
}

/// `GET /api/v1/board/{id}/task/{task_id}`.
///
/// # Errors
///
/// The handle is not a board address.
pub fn task_show(board: &str, task_id: &str, member: &str) -> Result<BoardRequest, String> {
    assemble(
        board,
        member,
        "GET",
        &format!("/api/v1/board/{{board_id}}/task/{}", quote(task_id)),
        json!({}),
    )
}

/// `POST /api/v1/board/{id}/task/{task_id}/heartbeat?actor=toolset`.
///
/// # Errors
///
/// The handle is not a board address.
pub fn heartbeat(
    board: &str,
    task_id: &str,
    note: &str,
    member: &str,
) -> Result<BoardRequest, String> {
    assemble(
        board,
        member,
        "POST",
        &format!(
            "/api/v1/board/{{board_id}}/task/{}/heartbeat?actor=toolset",
            quote(task_id)
        ),
        json!({ "note": note }),
    )
}

/// `GET /api/v1/board/{id}/members`, optionally filtered by address.
///
/// The filter rides as `email=` before the member's own `email=` parameter — two different
/// things with the same key, which is why the path is asserted byte for byte.
///
/// # Errors
///
/// The handle is not a board address.
pub fn members(board: &str, email_filter: &str, member: &str) -> Result<BoardRequest, String> {
    let query = if email_filter.is_empty() {
        String::new()
    } else {
        format!("?email={}", quote(email_filter))
    };
    assemble(
        board,
        member,
        "GET",
        &format!("/api/v1/board/{{board_id}}/members{query}"),
        json!({}),
    )
}

/// `GET /api/v1/board/{id}/roles`, optionally filtered by role.
///
/// # Errors
///
/// The handle is not a board address.
pub fn roles(board: &str, role_filter: &str, member: &str) -> Result<BoardRequest, String> {
    let query = if role_filter.is_empty() {
        String::new()
    } else {
        format!("?role={}", quote(role_filter))
    };
    assemble(
        board,
        member,
        "GET",
        &format!("/api/v1/board/{{board_id}}/roles{query}"),
        json!({}),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn the_board_id_is_twenty_hex_of_the_lowercased_address() {
        assert_eq!(
            board_id_of("xk9mp2q.a2a@mail.example.com"),
            board_id_of("  XK9MP2Q.A2A@MAIL.EXAMPLE.COM  ")
        );
        assert_eq!(board_id_of("xk9mp2q.a2a@mail.example.com").len(), 20);
        assert_eq!(board_id_of(""), "");
        assert!(board_id_of("xk9mp2q.a2a@mail.example.com")
            .chars()
            .all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn only_a_board_address_is_accepted() {
        assert!(normalize_board("xk9mp2q.a2a@mail.example.com").is_ok());
        assert_eq!(
            normalize_board("").expect_err("empty"),
            "board (the board's .a2a@ address) is required"
        );
        let id_error = normalize_board("0123456789abcdef0123").expect_err("hex id");
        assert!(id_error.contains("not a board id or task id"));
        let task_error = normalize_board("t_abc").expect_err("task id");
        assert!(task_error.starts_with("board must be the board's .a2a@ address"));
        let shape = normalize_board("plain.example.com").expect_err("not a board address");
        assert_eq!(
            shape,
            "board must be a board address like xk9mp2q.a2a@mail.example.com (got \
             \"plain.example.com\")"
        );
    }

    #[test]
    fn quoting_matches_urllib_defaults() {
        assert_eq!(quote("abc-_.~/"), "abc-_.~/");
        assert_eq!(quote("a b"), "a%20b");
        assert_eq!(quote("a+b"), "a%2Bb");
        assert_eq!(quote("角色"), "%E8%A7%92%E8%89%B2");
        assert_eq!(quote("t_1/2"), "t_1/2");
    }

    #[test]
    fn paths_carry_the_member_email_and_the_actor_flag() {
        let request = status("xk9mp2q.a2a@mail.example.com", "agent@test.local")
            .expect("board address is valid");
        assert_eq!(request.method, "GET");
        assert!(
            request.path.ends_with("/status?email=agent%40test.local"),
            "{}",
            request.path
        );
        assert!(
            request.path.starts_with("/api/v1/board/"),
            "{}",
            request.path
        );

        let beat = heartbeat(
            "xk9mp2q.a2a@mail.example.com",
            "t_42",
            "still here",
            "agent@test.local",
        )
        .expect("board address is valid");
        assert_eq!(beat.method, "POST");
        assert!(
            beat.path
                .ends_with("/task/t_42/heartbeat?actor=toolset&email=agent%40test.local"),
            "{}",
            beat.path
        );
        assert_eq!(beat.body, json!({ "note": "still here" }));
    }

    #[test]
    fn filters_are_optional_and_ordered_as_declared() {
        let plain = task_list("b.a2a@x.y", "", "", "me@x.y").expect("valid");
        assert!(
            plain.path.contains("/tasks?email=me%40x.y"),
            "{}",
            plain.path
        );
        let filtered = task_list("b.a2a@x.y", "open", "alice@x.y", "me@x.y").expect("valid");
        assert!(
            filtered
                .path
                .contains("/tasks?status=open&assignee=alice%40x.y&email=me%40x.y"),
            "{}",
            filtered.path
        );
        let by_name = members("b.a2a@x.y", "bob@x.y", "me@x.y").expect("valid");
        assert!(
            by_name
                .path
                .contains("/members?email=bob%40x.y&email=me%40x.y"),
            "{}",
            by_name.path
        );
        let by_role = roles("b.a2a@x.y", "reviewer", "me@x.y").expect("valid");
        assert!(
            by_role.path.contains("/roles?role=reviewer&email=me%40x.y"),
            "{}",
            by_role.path
        );
    }

    #[test]
    fn a_bad_handle_never_builds_a_request() {
        let error = task_show("t_1", "t_1", "me@x.y").expect_err("task id as board");
        assert!(error.contains("not a board id or task id"));
        assert_eq!(error_envelope("boom"), json!({ "error": "boom" }));
    }
}
