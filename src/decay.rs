//! Task lifetimes: how long an open task may go without attention before it decays.

#[cfg(test)]
pub(crate) mod fixture;
pub(crate) mod lifetimes;
pub(crate) mod order;
pub(crate) mod report;
pub(crate) mod restore;
pub(crate) mod select;
pub(crate) mod trend;
pub(crate) mod write;
