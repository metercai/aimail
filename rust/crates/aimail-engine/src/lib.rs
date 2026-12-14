//! The delivery chain, as a pure step: route decision + host verdict → what happened, and whether
//! it must be acked.
//!
//! # The question this crate had to answer first
//!
//! Two rules looked contradictory:
//!
//! * `DeliverOutcome::Dropped` **requires an ack** (N33: landed ⇒ ack, and a rejection copy counts as
//!   landed);
//! * the host verdict **skip** (`paused` / `unknown`) is explicitly **not acked**.
//!
//! The shipped (now retired) Python loop settled it: its `_deliver_batches` acked
//! `[i for i in deliveries if i is not None]`, and skipped deliveries never entered that list. So a
//! skip produces **no outcome at all** — the mail is neither delivered nor dropped nor refused, it
//! is simply still pending, and the loop forgets the id so the next round re-evaluates it.
//!
//! later". Modelling a skip as `Dropped` would have acked a mail nobody took; modelling it as
//! `Refused` would have told the sender it was rejected. Both are lies, and both are permanent in an
//! audit trail.

#![forbid(unsafe_code)]

pub mod arm;
pub mod delivery;
pub mod reconcile;
pub mod verify;
