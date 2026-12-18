//! Provisional kernel-side size caps for untrusted gateway/host responses (L-04).
//!
//! These defaults are intentionally bounded but conservative: product can revise the constants
//! later. They are whole-response/frame caps, not timeouts:
//!
//! * [`MAX_HTTP_RESPONSE_BYTES`] leaves ample room for poll batches whose per-mail `body_signed` is
//!   capped at 1 MiB and for an attachment response;
//! * [`MAX_SSE_FRAME_BYTES`] covers one `smtp.max_message_size` default mail (10 MiB) plus JSON
//!   framing; the gateway's normal 32 KiB batch budget is much smaller;
//! * [`MAX_ATTACHMENT_BYTES`] aligns with the gateway's default per-attachment limit.
//!
//! The caps are enforced in the kernel HTTP client, the SSE reader and the attachment fetch paths
//! (direct and H-07 broker).

/// Provisional maximum HTTP response body (64 MiB).
pub const MAX_HTTP_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

/// Provisional maximum single SSE frame (16 MiB).
pub const MAX_SSE_FRAME_BYTES: usize = 16 * 1024 * 1024;

/// Provisional maximum inbound attachment (20 MiB).
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_bounded_and_ordered() {
        assert_eq!(MAX_HTTP_RESPONSE_BYTES, 64 * 1024 * 1024);
        assert_eq!(MAX_SSE_FRAME_BYTES, 16 * 1024 * 1024);
        assert_eq!(MAX_ATTACHMENT_BYTES, 20 * 1024 * 1024);
        const { assert!(MAX_SSE_FRAME_BYTES < MAX_HTTP_RESPONSE_BYTES) };
    }
}
