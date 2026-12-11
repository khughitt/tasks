//! Hand-built records and snapshots the decay unit tests share.

use std::collections::BTreeMap;

use time::OffsetDateTime;

use super::select::{Clearance, Snapshot};
use crate::claims::ClaimSnapshot;
use crate::model::{Task, TaskId};
use crate::registry::Registry;

pub(crate) const OLD: &str = "2026-01-01T00:00:00Z";
pub(crate) const FRESH: &str = "2026-11-25T00:00:00Z";
pub(crate) const NOW: &str = "2026-12-01T00:00:00Z";

pub(crate) fn at(stamp: &str) -> OffsetDateTime {
    crate::time::parse(stamp).unwrap()
}

pub(crate) fn id(text: &str) -> TaskId {
    TaskId::parse(text).unwrap()
}

/// A record created at `OLD` with `status`, extra frontmatter lines and notes.
pub(crate) fn record(task: &str, status: &str, frontmatter: &str, notes: &[(&str, &str)]) -> Task {
    let mut lines = String::new();
    if !frontmatter.contains("depends:") {
        lines.push_str("depends: []\n");
    }
    if !frontmatter.contains("tags:") {
        lines.push_str("tags: []\n");
    }
    if !frontmatter.contains("priority:") {
        lines.push_str("priority: 2\n");
    }
    let mut text = format!(
        "---\nid: {task}\ntitle: Task {task}\nstatus: {status}\n\
         created: {OLD}\nupdated: {OLD}\n{lines}{frontmatter}---\n\n\
         ## Notes\n\n- {OLD} (add): created\n"
    );
    for (stamp, body) in notes {
        text.push_str(&format!("- {stamp} (test): {body}\n"));
    }
    crate::history::fixture(&text, &format!("tasks/{task}.md")).unwrap()
}

/// A stale todo.
pub(crate) fn stale(task: &str, frontmatter: &str) -> Task {
    record(task, "todo", frontmatter, &[])
}

/// A snapshot at `NOW` over the given scans (prefix, decay enabled, tasks).
pub(crate) fn snapshot_with(
    scans: Vec<(&str, bool, Vec<Task>)>,
    claims: ClaimSnapshot,
    clearances: BTreeMap<TaskId, Clearance>,
) -> Snapshot {
    let scans = scans
        .into_iter()
        .map(|(prefix, on, tasks)| (prefix.to_string(), on, tasks))
        .collect();
    Snapshot::of_parts(Registry::default(), scans, claims, clearances, at(NOW))
}
