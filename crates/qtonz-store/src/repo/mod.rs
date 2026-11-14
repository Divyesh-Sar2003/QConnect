//! Repositories: one module per table group. Functions take a `&Connection` so they
//! compose inside transactions.

pub mod attachments;
pub mod audit;
pub mod conversations;
pub mod devices;
pub mod directory;
pub mod events;
pub mod groups;
pub mod identity;
pub mod messages;
pub mod peers;
pub mod policy;
pub mod settings;
pub mod sync_queue;
