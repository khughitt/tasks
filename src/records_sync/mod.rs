//! Verified publication and recovery for a detached records repository.

mod backup;
mod push;
pub(crate) mod route;
mod transport;
pub(crate) use backup::{BackupReceipt, backup, restore};
pub(crate) use push::{PushReceipt, push};
