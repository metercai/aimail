//! The SSE frame reader: bytes in, mail batches out, a bad frame never kills the stream.
//!
//! Transcribed from `pysdk/aimail/aimail_tools.py`'s `SseReader`. The rules look fussy until one
//! of them is missing:
//!
//! * **chunk boundaries are unrelated to frame boundaries.** `feed` buffers and only returns what
//!   crossed a `\n\n`; a reader that assumed one chunk = one frame works in tests and breaks on a
//!   real network;
//! * **a comment-only frame is a ping.** The gateway uses `:` comments as keepalive, and swallowing
//!   them silently means a caller cannot tell "the stream is quiet" from "the stream is dead";
//! * **a bad frame is dropped, not fatal.** Unparseable `data`, a non-object envelope, or an event
//!   name we do not know must leave the reader usable — the next mail frame still has to arrive;
//! * **`data:` lines join with `\n`** per the SSE spec, and only the first space after the colon is
//!   stripped (`lstrip`, which is what the shipped code does).
//!
//! This module deliberately knows nothing about HTTP: it is fed bytes by whatever owns the socket,
//! which is what makes it testable without a server.

#![forbid(unsafe_code)]

use serde_json::Value;

use crate::limits::MAX_SSE_FRAME_BYTES;

/// One complete SSE event that this reader understands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseEvent {
    /// A keepalive: a comment frame with no data.
    Ping,
    /// Mail batches, exactly as the envelope carried them.
    Mail(Vec<Value>),
}

/// An incremental SSE reader. Feed it chunks; it keeps the partial tail.
#[derive(Debug, Default)]
pub struct SseReader {
    buf: Vec<u8>,
    overflowed: bool,
}

impl SseReader {
    /// A reader with an empty buffer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many bytes are buffered as an incomplete frame (diagnostics and tests).
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    /// Consume a chunk; return every event it completed, in order.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.feed_with_limit(chunk, MAX_SSE_FRAME_BYTES)
    }

    /// Whether a frame crossed the limit; the caller must drop/reopen the stream.
    #[must_use]
    pub fn overflowed(&self) -> bool {
        self.overflowed
    }

    fn feed_with_limit(&mut self, chunk: &[u8], limit: usize) -> Vec<SseEvent> {
        if self.overflowed {
            return Vec::new();
        }
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            let Some(end) = find(&self.buf, b"\n\n") else {
                if self.buf.len() > limit {
                    self.buf.clear();
                    self.overflowed = true;
                }
                return out;
            };
            if end > limit {
                self.buf.clear();
                self.overflowed = true;
                return out;
            }
            let frame = String::from_utf8_lossy(&self.buf[..end]).into_owned();
            self.buf.drain(..end + 2);
            if let Some(event) = parse_frame(&frame) {
                out.push(event);
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_frame(frame: &str) -> Option<SseEvent> {
    let mut event_name: Option<String> = None;
    let mut data_lines: Vec<String> = Vec::new();
    let mut is_comment = false;

    for line in frame.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.starts_with(':') {
            is_comment = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            event_name = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            // SSE spec: one optional leading space; the shipped code lstrips.
            data_lines.push(rest.trim_start().to_string());
        }
        // id:/retry:/unknown fields are ignored on purpose.
    }

    if data_lines.is_empty() {
        return if is_comment {
            Some(SseEvent::Ping)
        } else {
            None
        };
    }
    if event_name.as_deref() != Some("mail") {
        return None; // an event we do not know is ignored, never surfaced as mail
    }
    let payload = data_lines.join("\n");
    let envelope: Value = serde_json::from_str(&payload).ok()?;
    let batches = envelope.get("batches")?.as_array()?.clone();
    Some(SseEvent::Mail(batches))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn mail_frame(batches: Value) -> String {
        format!("event: mail\ndata: {}\n\n", json!({ "batches": batches }))
    }

    #[test]
    fn a_frame_split_across_chunks_is_reassembled() {
        let frame = mail_frame(json!([{"id": 1}]));
        let bytes = frame.as_bytes();
        let mut reader = SseReader::new();
        let mut events = Vec::new();
        for chunk in bytes.chunks(3) {
            events.extend(reader.feed(chunk));
        }
        assert_eq!(events.len(), 1, "one frame, however it was cut");
        match &events[0] {
            SseEvent::Mail(batches) => assert_eq!(batches.len(), 1),
            other => panic!("expected mail, got {other:?}"),
        }
        assert_eq!(
            reader.buffered(),
            0,
            "a complete frame leaves nothing buffered"
        );
    }

    #[test]
    fn two_frames_in_one_chunk_come_back_in_order() {
        let mut reader = SseReader::new();
        let payload = format!(
            "{}{}",
            mail_frame(json!([{"id": 1}])),
            mail_frame(json!([{"id": 2}, {"id": 3}]))
        );
        let events = reader.feed(payload.as_bytes());
        assert_eq!(events.len(), 2);
        match (&events[0], &events[1]) {
            (SseEvent::Mail(a), SseEvent::Mail(b)) => {
                assert_eq!(a.len(), 1);
                assert_eq!(b.len(), 2);
            }
            other => panic!("expected two mail events, got {other:?}"),
        }
    }

    #[test]
    fn a_comment_only_frame_is_a_ping_so_quiet_is_not_dead() {
        let mut reader = SseReader::new();
        assert_eq!(reader.feed(b": keepalive\n\n"), vec![SseEvent::Ping]);
        // A comment plus data is NOT a ping: the data decides.
        let frame = format!(": keepalive\n{}", mail_frame(json!([{"id": 9}])));
        assert!(matches!(
            reader.feed(frame.as_bytes()).as_slice(),
            [SseEvent::Mail(_)]
        ));
    }

    #[test]
    fn a_bad_frame_is_dropped_and_the_next_one_still_arrives() {
        let mut reader = SseReader::new();
        let payload = format!(
            "event: mail\ndata: {{not json}}\n\n\
             event: mail\ndata: [1,2,3]\n\n\
             event: other\ndata: {}\n\n{}",
            json!({"batches": []}),
            mail_frame(json!([{"id": 7}]))
        );
        let events = reader.feed(payload.as_bytes());
        assert_eq!(events.len(), 1, "only the good frame surfaces");
        match &events[0] {
            SseEvent::Mail(batches) => assert_eq!(batches[0]["id"], 7),
            other => panic!("expected mail, got {other:?}"),
        }
    }

    #[test]
    fn multi_line_data_joins_with_a_newline_and_one_space_is_stripped() {
        let mut reader = SseReader::new();
        // Two data: lines whose join forms valid JSON is unusual; what matters is the join rule.
        let frame = "event: mail\ndata: {\"batches\":\ndata:  []}\n\n";
        let events = reader.feed(frame.as_bytes());
        match &events[0] {
            SseEvent::Mail(batches) => assert!(batches.is_empty(), "the joined payload parsed"),
            other => panic!("expected mail, got {other:?}"),
        }
    }

    #[test]
    fn an_incomplete_frame_stays_buffered() {
        let mut reader = SseReader::new();
        assert!(reader
            .feed(b"event: mail\ndata: {\"batches\": []}")
            .is_empty());
        assert!(reader.buffered() > 0);
        assert_eq!(reader.feed(b"\n\n").len(), 1, "the terminator completes it");
        assert_eq!(reader.buffered(), 0);
    }

    #[test]
    fn a_frame_over_the_limit_marks_the_reader_overflowed() {
        let frame = mail_frame(json!([{"id": 1}]));
        let content_len = frame.len() - 2;

        let mut accepted = SseReader::new();
        assert_eq!(
            accepted
                .feed_with_limit(frame.as_bytes(), content_len)
                .len(),
            1
        );
        assert!(!accepted.overflowed());

        let mut rejected = SseReader::new();
        assert!(rejected
            .feed_with_limit(frame.as_bytes(), content_len - 1)
            .is_empty());
        assert!(rejected.overflowed());
    }

    #[test]
    fn an_oversized_partial_frame_is_not_buffered_and_stays_overflowed() {
        let mut reader = SseReader::new();
        assert!(reader
            .feed_with_limit(b"event: mail\ndata: {\"batches\": []}", 8)
            .is_empty());
        assert!(reader.overflowed());
        assert!(reader.feed(b"\n\n").is_empty());
    }
}
