//! Windowed activity for each task in a captured project scan.

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use time::OffsetDateTime;

use crate::hierarchy::HierarchyView;
use crate::model::{Status, Task, TaskId};
use crate::registry::Registry;

#[derive(Debug, Clone, Serialize)]
pub(crate) struct RecentRow {
    pub(crate) id: TaskId,
    pub(crate) status: Status,
    pub(crate) title: String,
    pub(crate) tags: Vec<String>,
    pub(crate) first_sentence: String,
    pub(crate) parent: Option<TaskId>,
    pub(crate) last_activity: String,
    pub(crate) events: BTreeMap<&'static str, usize>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PrimeRecentRow {
    pub(crate) id: TaskId,
    pub(crate) title: String,
    pub(crate) last_activity: String,
    pub(crate) events: BTreeMap<&'static str, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) latest_task: Option<PrimeRecentTask>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct PrimeRecentTask {
    pub(crate) id: TaskId,
    pub(crate) title: String,
}

pub(crate) fn prime_rows(
    all: &[Task],
    hierarchy: &HierarchyView<'_>,
    registry: &Registry,
    now: OffsetDateTime,
) -> Vec<PrimeRecentRow> {
    let mut groups = HashSet::new();
    ranked(all, now, 14)
        .into_iter()
        .filter_map(|event| {
            let task = event.task;
            let task_id = registry.canonical_id(&task.id);
            let group = enclosing_goal(task, &task_id.prefix, hierarchy, registry);
            let id = registry.canonical_id(&group.id);
            if !groups.insert(id.clone()) {
                return None;
            }
            let latest_task = (task_id != id).then(|| PrimeRecentTask {
                id: task_id,
                title: task.title.clone(),
            });
            Some(PrimeRecentRow {
                id,
                title: group.title.clone(),
                last_activity: crate::time::format(event.at),
                events: event.counts,
                latest_task,
            })
        })
        .take(3)
        .collect()
}

// A lane separates goals. A lane's own activity belongs to that lane alone.
fn enclosing_goal<'a>(
    task: &'a Task,
    project: &str,
    hierarchy: &HierarchyView<'a>,
    registry: &Registry,
) -> &'a Task {
    let mut seen = HashSet::new();
    let mut group = task;
    while !group.lane
        && let Some(parent_id) = &group.parent
    {
        let id = registry.canonical_id(parent_id);
        if id.prefix != project {
            break;
        }
        let Some(parent) = hierarchy.get(&id) else {
            break;
        };
        if parent.lane || parent.status == Status::Moved {
            break;
        }
        if !seen.insert(&parent.id) {
            return task; // A cycle has no outermost goal.
        }
        group = parent;
    }
    group
}

pub(crate) fn rows(all: &[Task], now: OffsetDateTime, days: i64, limit: usize) -> Vec<RecentRow> {
    ranked(all, now, days)
        .into_iter()
        .take(limit)
        .map(|event| {
            let task = event.task;
            RecentRow {
                id: task.id.clone(),
                title: task.title.clone(),
                status: task.status,
                tags: task.tags.clone(),
                parent: task.parent.clone(),
                first_sentence: first_sentence(&task.body),
                last_activity: crate::time::format(event.at),
                events: event.counts,
            }
        })
        .collect()
}

struct TaskActivity<'a> {
    at: OffsetDateTime,
    task: &'a Task,
    counts: BTreeMap<&'static str, usize>,
}

/// A zero-day window has no lower bound. Captured timestamps have whole-second precision.
fn ranked(all: &[Task], now: OffsetDateTime, days: i64) -> Vec<TaskActivity<'_>> {
    let since = (days > 0)
        .then(|| now.checked_sub(time::Duration::days(days)))
        .flatten();
    let first_day = since.map(|at| at.to_offset(time::UtcOffset::UTC).date().to_string());
    let in_window = |stamp: &str| {
        // Reject old history before parsing its timestamp or classifying the note.
        if first_day
            .as_deref()
            .is_some_and(|day| crate::time::day(stamp) < day)
        {
            return None;
        }
        let at = crate::time::parse(stamp).expect("captured timestamps are validated");
        (since.is_none_or(|lower| at >= lower) && at <= now).then_some(at)
    };
    let mut active = Vec::new();
    for task in all.iter().filter(|task| task.status != Status::Moved) {
        if let Some((at, counts)) = activity(task, &in_window) {
            active.push(TaskActivity { at, task, counts });
        }
    }
    active.sort_unstable_by(|a, b| b.at.cmp(&a.at).then_with(|| a.task.id.cmp(&b.task.id)));
    active
}

fn activity(
    task: &Task,
    in_window: &impl Fn(&str) -> Option<OffsetDateTime>,
) -> Option<(OffsetDateTime, BTreeMap<&'static str, usize>)> {
    use crate::activity::{NoteKind, classify_note};

    let mut counts = BTreeMap::new();
    let mut last = None;
    let mut record = |at, kind| {
        *counts.entry(kind).or_default() += 1;
        last = last.max(Some(at));
    };
    for (stamp, kind) in [
        (Some(task.created.as_str()), "created"),
        (task.started.as_deref(), "started"),
        (task.reviewed_at.as_deref(), "reviewed"),
    ] {
        if let Some(at) = stamp.and_then(in_window) {
            record(at, kind);
        }
    }

    // A close appends a receipt after setting the stamps, occasionally across a
    // second boundary. Keep earlier receipts, even two within the same second.
    let mut latest_done = None;
    let mut latest_drop = None;
    for note in &task.notes {
        let Some(at) = in_window(&note.at) else {
            continue;
        };
        let kind = match classify_note(&note.text) {
            NoteKind::Bookkeeping | NoteKind::Lifecycle("created") => continue,
            NoteKind::Lifecycle("started") if task.started.is_some() => continue,
            NoteKind::Lifecycle("done") => {
                latest_done = latest_done.max(Some(at));
                "done"
            }
            NoteKind::Lifecycle("dropped") => {
                latest_drop = latest_drop.max(Some(at));
                "dropped"
            }
            NoteKind::Lifecycle(kind) | NoteKind::Transition(kind) => kind,
            NoteKind::Authored => "notes",
        };
        record(at, kind);
    }
    // completed, closed and the recurrence anchor can describe one completion.
    let done = task.completed.as_deref().or_else(|| {
        (task.status == Status::Done)
            .then_some(task.closed.as_deref())
            .flatten()
    });
    for (stamp, kind, receipt) in [
        (done, "done", latest_done),
        (
            task.last_done
                .as_deref()
                .filter(|&stamp| Some(stamp) != done),
            "done",
            latest_done,
        ),
        (
            (task.status == Status::Dropped && !crate::decayed::is_decayed(task))
                .then_some(task.closed.as_deref())
                .flatten(),
            "dropped",
            latest_drop,
        ),
    ] {
        if let Some(at) = stamp.and_then(in_window)
            && Some(at) > receipt
        {
            record(at, kind);
        }
    }
    last.map(|at| (at, counts))
}

fn first_sentence(body: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let mut paragraph = String::new();
    let mut skip = false;
    for event in Parser::new(body) {
        match event {
            Event::Start(Tag::Heading { .. } | Tag::CodeBlock(_)) => skip = true,
            Event::End(TagEnd::Heading(_) | TagEnd::CodeBlock) => skip = false,
            Event::Text(text) | Event::Code(text) if !skip => paragraph.push_str(&text),
            Event::SoftBreak | Event::HardBreak if !skip => paragraph.push(' '),
            Event::End(TagEnd::Paragraph | TagEnd::Item) if !paragraph.trim().is_empty() => break,
            _ => {}
        }
    }
    let mut words = Vec::new();
    for word in paragraph.split_whitespace() {
        words.push(word);
        if word
            .trim_end_matches(['"', '\'', '”', '’', ')', ']'])
            .ends_with(['.', '?', '!'])
        {
            break;
        }
    }
    words.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hierarchy::tests::task;
    use crate::model::Note;

    const NOW: &str = "2026-12-04T13:30:00Z";
    const EDGE: &str = "2026-11-20T13:30:00Z";
    const BEFORE: &str = "2026-11-20T13:29:59Z";
    const AFTER: &str = "2026-12-04T13:30:01Z";

    fn note(at: &str, text: &str) -> Note {
        Note {
            at: at.into(),
            text: text.into(),
            by: "main".into(),
            provenance: None,
            occurrence: Default::default(),
        }
    }

    fn scan(all: &[Task], days: i64, limit: usize) -> Vec<RecentRow> {
        rows(all, crate::time::parse(NOW).unwrap(), days, limit)
    }

    #[test]
    fn inclusive_window_orders_then_limits_with_a_stable_tie_break() {
        let tasks = [
            ("app-000001", BEFORE),
            ("app-000003", NOW),
            ("app-000002", NOW),
            ("app-000004", EDGE),
            ("app-000005", AFTER),
        ]
        .map(|(id, at)| {
            let mut row = task(id, None, Status::Todo);
            row.created = at.into();
            row
        });
        let ids = |days, limit| {
            scan(&tasks, days, limit)
                .into_iter()
                .map(|row| row.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(14, 10), ["app-000002", "app-000003", "app-000004"]);
        assert_eq!(ids(14, 1), ["app-000002"]);
        assert_eq!(ids(0, 10).len(), 4);
        assert!(ids(14, 0).is_empty());
    }

    #[test]
    fn only_evidenced_activity_in_the_window_counts() {
        let mut active = task("app-000001", Some("app-000099"), Status::Doing);
        active.notes = vec![
            note(BEFORE, "earlier work"),
            note(EDGE, "progress"),
            note(EDGE, "second progress"),
            note(NOW, "retained: evidence"),
            note(AFTER, "scheduled"),
        ];
        active.updated = NOW.into();
        active.title = "Work item".into();
        active.tags = vec!["cli".into()];
        let mut quiet = task("app-000002", None, Status::Todo);
        quiet.updated = NOW.into();
        quiet.notes.push(note(EDGE, "origin backfill"));
        let mut moved = task("app-000003", None, Status::Moved);
        moved.created = NOW.into();
        let result = scan(&[active, quiet, moved], 14, 10);
        assert_eq!(result.len(), 1);
        let row = &result[0];
        assert_eq!(row.events, BTreeMap::from([("notes", 2)]));
        assert_eq!(row.last_activity, EDGE);
        assert_eq!(row.title, "Work item");
        assert_eq!(row.tags, ["cli"]);
        assert_eq!(row.status, Status::Doing);
        assert_eq!(row.parent.as_ref().unwrap().to_string(), "app-000099");
    }

    #[test]
    fn condenses_repeated_lifecycle_notes_and_counts_paired_stamps_once() {
        let mut row = task("app-000001", None, Status::Done);
        row.created = EDGE.into();
        row.started = Some(EDGE.into());
        row.closed = Some(NOW.into());
        row.completed = Some(NOW.into());
        row.last_done = Some(NOW.into());
        row.notes = [
            (EDGE, "created"),
            (EDGE, "started"),
            (EDGE, "parked (waiting on user): choose"),
            (EDGE, "resumed"),
            (EDGE, "dropped"),
            (EDGE, "reopened"),
            (EDGE, "shelved: review date"),
            (EDGE, "unshelved"),
            (EDGE, "done"),
            (EDGE, "reopened"),
            (NOW, "completed; next due 2026-12-11"),
        ]
        .map(|(at, text)| note(at, text))
        .into();
        let result = scan(&[row], 14, 10);
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].events,
            BTreeMap::from([
                ("created", 1),
                ("started", 1),
                ("parked", 1),
                ("resumed", 1),
                ("done", 2),
                ("dropped", 1),
                ("reopened", 2),
                ("shelved", 1),
                ("unshelved", 1),
            ])
        );
        assert_eq!(result[0].last_activity, NOW);
    }

    #[test]
    fn uses_stamps_when_records_lack_transition_notes() {
        let mut row = task("app-000001", None, Status::Dropped);
        row.closed = Some(NOW.into());
        row.started = Some(EDGE.into());
        let result = scan(&[row], 14, 1);
        assert_eq!(result.len(), 1);
        assert_eq!(
            result[0].events,
            BTreeMap::from([("started", 1), ("dropped", 1)])
        );
    }

    #[test]
    fn prime_reports_three_distinct_groups_using_the_latest_member_in_each() {
        let mut outer_lane = task("app-000001", None, Status::Todo);
        outer_lane.lane = true;
        let mut lane = task("app-000002", Some("app-000001"), Status::Todo);
        lane.lane = true;
        lane.notes = vec![note(EDGE, "Lane update")];
        let mut goal = task("app-000003", Some("app-000002"), Status::Todo);
        goal.title = "Ship the release".into();
        let subgoal = task("app-000004", Some("app-000003"), Status::Done);
        let mut latest = task("app-000005", Some("app-000004"), Status::Done);
        latest.notes = vec![note(EDGE, "Checked"), note(NOW, "Finished")];
        latest.title = "Release notes".into();
        let mut tie = task("app-000006", Some("app-000003"), Status::Todo);
        tie.notes = vec![note(NOW, "Also checked")];
        let mut standalone = task("app-000007", None, Status::Todo);
        standalone.created = EDGE.into();
        let mut fourth = task("app-000008", None, Status::Todo);
        fourth.created = EDGE.into();
        let mut quiet = task("app-000000", None, Status::Todo);
        quiet.title = "Just renamed".into();
        quiet.updated = NOW.into();
        let all = [
            quiet, fourth, tie, standalone, goal, lane, subgoal, latest, outer_lane,
        ];
        let registry = crate::registry::Registry::default();
        let hierarchy = crate::hierarchy::view_of(&all, &[], &registry);
        let rows = prime_rows(
            &all,
            &hierarchy,
            &registry,
            crate::time::parse(NOW).unwrap(),
        );
        let groups: Vec<_> = rows.iter().map(|row| row.id.to_string()).collect();
        assert_eq!(groups, ["app-000003", "app-000002", "app-000007"]);
        assert_eq!(rows[0].title, "Ship the release");
        assert_eq!(rows[0].last_activity, NOW);
        assert_eq!(rows[0].events, BTreeMap::from([("notes", 2)]));
        let latest = rows[0].latest_task.as_ref().unwrap();
        assert_eq!(latest.id.to_string(), "app-000005");
        assert_eq!(latest.title, "Release notes");
        assert!(rows[1..].iter().all(|row| row.latest_task.is_none()));
    }

    #[test]
    fn prime_resolves_local_aliases_and_handles_absent_foreign_and_cyclic_parents() {
        let mut registry = crate::registry::Registry::default();
        registry.aliases.insert("old".into(), "app".into());
        for parent in ["old-000001", "app-000099", "ext-000003", "app-000002"] {
            let ancestor = task("app-000001", None, Status::Todo);
            let foreign = task("ext-000003", None, Status::Todo);
            let mut working = task("old-000002", Some(parent), Status::Doing);
            working.notes.push(note(NOW, "Progress"));
            let all = [ancestor, foreign, working];
            let hierarchy = crate::hierarchy::view_of(&all, &[], &registry);
            let rows = prime_rows(
                &all,
                &hierarchy,
                &registry,
                crate::time::parse(NOW).unwrap(),
            );
            assert_eq!(rows.len(), 1, "{parent}");
            if parent.starts_with("old") {
                assert_eq!(rows[0].id.to_string(), "app-000001");
                assert_eq!(
                    rows[0].latest_task.as_ref().unwrap().id.to_string(),
                    "app-000002"
                );
            } else {
                assert_eq!(rows[0].id.to_string(), "app-000002", "{parent}");
                assert!(rows[0].latest_task.is_none());
            }
        }
    }

    #[test]
    fn first_sentence_reads_prose_after_headings_and_inside_lists() {
        for (body, expected) in [
            (
                "# Scope\n\nRead the first\nparagraph. Second sentence.",
                "Read the first paragraph.",
            ),
            (
                "## Results\n\n1. Score `v1.2` again! Then move on.\n2. Later",
                "Score v1.2 again!",
            ),
            (
                "- One item without punctuation\n- Another item",
                "One item without punctuation",
            ),
            ("# Heading alone", ""),
        ] {
            let mut row = task("app-000001", None, Status::Todo);
            row.created = EDGE.into();
            row.body = body.into();
            let result = scan(&[row], 14, 1);
            assert_eq!(result.len(), 1);
            assert_eq!(result[0].first_sentence, expected);
        }
    }
}
