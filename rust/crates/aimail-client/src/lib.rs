//! SDK-side client operations that are neither pure byte rules nor pure transport.
//!
//! `bind` owns the activation lifecycle (pending key, proof, HTTP, adoption, binding file);
//! `send` owns the HTTP/auth implementation of the send tool's port. Both are shared by every
//! host, so they live in the kernel rather than in the Python/TypeScript adapters.

#![forbid(unsafe_code)]

pub mod bind;
pub mod client_leave;
pub mod client_rebind;
pub mod key_encryption;
pub mod mail_rotation;
pub mod release;
pub mod send;
pub mod status;
