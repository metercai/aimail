//! The 15 mail tools' **semantics**, with the I/O left to the caller.
//!
//! M1.9 (master §2.1 `aimail-tools`, inventory §H). This crate answers the questions every
//! host asks the same way and used to answer separately: what does `send_mail` do to a
//! `cc` string, which board handles are refused before a request is built, how does
//! `search_mail` clamp `limit`, what exactly does `set_email_summary` refuse, and which
//! bytes does `board` put on the wire.
//!
//! Two rules shape the split:
//!
//! * **arguments and envelopes are semantics** — validation, normalisation and the shape of
//!   a refusal are what the model sees, so they must not differ between the Python SDK, the
//!   TypeScript SDK and a Rust host. Those live here, as pure functions over JSON;
//! * **I/O is not** — HTTP, the local store, the clock and the host's profile are injected by
//!   the caller. Nothing in this crate opens a file or a socket, which is what makes the
//!   vectors (`aimail-conformance/vectors/tools.json`) reproducible in both directions.
//!
//! The tool *definitions* (names, descriptions, schemas) are not here either: they are the
//! contract's (`aimail_contract::tool_spec_json`), and [`spec::definitions`] is the only
//! parser of that text. `spec::Tool` is the enum the 15 names are pinned to, so a spec entry
//! added without a Rust variant fails `cargo test` instead of shipping an unroutable tool.

#![forbid(unsafe_code)]

pub mod address;
pub mod board;
pub mod calibrator;
pub mod conformance;
pub mod contacts;
pub mod ids;
pub mod lifecycle;
pub mod search;
pub mod send;
pub mod spec;
pub mod summary;
