//! Statements linking pinned work to attributed source passages.
mod capture;
mod encoding;
mod history;
mod passage;
mod statement;
#[cfg(test)]
mod tests;
use encoding::{canonical, digest};
use passage::{Address, Passage, Source};
use statement::{RecordRequest, Statement, Subject, decode, encode, entry_object, fingerprint};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Input,
    Source,
    Subject,
    Corrupt,
    Snapshot,
    Incomplete,
    Ambiguous,
    Reference,
}
type Result<T> = std::result::Result<T, Failure>;
#[cfg(test)]
mod capture_tests;
mod index;
mod query;
mod reading;
#[cfg(test)]
mod walk_tests;
