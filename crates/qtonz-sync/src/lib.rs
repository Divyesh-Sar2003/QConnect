//! # qtonz-sync
//!
//! The event log and its synchronization (`docs/02-p2p-protocol.md` §4–§6).
//!
//! Every change to a conversation is an immutable event signed by its authoring
//! device. This crate authors events, validates received ones, materializes them into
//! the `messages`/`reactions`/`read_markers` tables, and decides what to send to whom:
//!
//! * [`SyncEngine::author`] — create, sign, store, apply, enqueue for every member device;
//! * [`SyncEngine::receive_batch`] — verify, store, apply; returns the ids to `ACK`
//!   (only after the transaction committed);
//! * [`SyncEngine::offer`] / [`SyncEngine::on_offer`] — exchange per-author frontiers on
//!   connect and compute exactly the events the other side lacks;
//! * [`SyncEngine::take_queue`] / [`SyncEngine::on_ack`] — the store-and-forward queue.
//!
//! The engine is transport-agnostic and synchronous; `qtonz-core` moves frames
//! between it and the authenticated peer connections.

pub mod apply;
pub mod broadcast;
pub mod channel;
pub mod engine;
pub mod error;
pub mod group;

pub use engine::{Authored, DirectoryOutcome, OfferReply, ReceiveOutcome, SyncEngine};
pub use error::SyncError;
