//! A queued job's typed declaration, its binding to the task record, and the check rows
//! tasks can answer about it. Nothing here queries or changes the host beyond reading Git
//! and the declared files, and nothing runs a declared command. See docs/quiet-jobs.md.

mod approvals;
mod binding;
mod checks;
mod declaration;
mod documents;

pub use binding::{NOTE_PREFIX, Prepared, prepare};
pub use checks::{CheckKind, Readiness, Subject, declared_rows, readiness};
