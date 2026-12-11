//! End-to-end tests of task lifetimes: the decayed state, what it satisfies, how views
//! explain it, and the commands that decay and revive (docs/task-model.md).

#[path = "../common/mod.rs"]
mod common;

mod apply;
mod feedback;
mod projects;
mod report;
mod revive;
mod satisfaction;
mod state;
mod views;
