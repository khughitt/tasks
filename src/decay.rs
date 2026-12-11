//! Task lifetimes: how long an open task may go without attention before it decays.

pub(crate) mod lifetimes;
pub(crate) mod report;
pub(crate) mod select;
pub(crate) mod trend;
