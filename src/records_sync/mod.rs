//! Verified publication and recovery for a detached records repository.

mod push;
mod transport;
pub(crate) use push::{PushReceipt, push};
