//! Statements linking pinned work to attributed source passages.
pub(crate) mod capture;
mod encoding;
pub(crate) mod history;
mod passage;
mod statement;
#[cfg(test)]
mod tests;
use encoding::{canonical, digest};
use passage::{Address, Passage, Source};
pub(crate) use statement::RecordRequest;
use statement::Subject;
use statement::{Statement, decode, encode, entry_object, fingerprint};

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum Failure {
    #[error("Invalid intent input")]
    Input,
    #[error("Source cannot be cited")]
    Source,
    #[error("Native reporting session required")]
    Author,
    #[error("Subject is unavailable or uncommitted")]
    Subject,
    #[error("Citation reference cannot be resolved")]
    Reference,
    #[error("Invalid stored citation")]
    Corrupt,
    #[error("Project changed during capture")]
    Snapshot,
    #[error("Passage handle is ambiguous")]
    Ambiguous,
    #[error("Passage handle requires complete coverage")]
    Incomplete,
}

impl Failure {
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Input => "intent_input",
            Self::Source => "intent_source",
            Self::Author => "intent_author",
            Self::Subject => "intent_subject",
            Self::Reference => "intent_reference",
            Self::Corrupt => "intent_corrupt",
            Self::Snapshot => "intent_snapshot_changed",
            Self::Ambiguous => "intent_ambiguous",
            Self::Incomplete => "intent_incomplete",
        }
    }
}
type Result<T> = std::result::Result<T, Failure>;
pub(crate) mod admission;
#[cfg(test)]
mod capture_tests;
mod index;
pub(crate) mod query;
mod reading;
#[cfg(test)]
mod walk_tests;
#[cfg(test)]
mod write_tests;
