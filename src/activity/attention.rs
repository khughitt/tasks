//! Last attention (§4 of the task lifetimes design): the newest attention event of a task
//! or its neighbours, from which decay measures a task's age.
//!
//! Attention reads the same note classes as direct activity (`classify_note`): authored
//! and transition notes are events, lifecycle and bookkeeping notes are not. Its
//! neighbourhood is narrower than the activity one: the parent unless it is a lane, the
//! children, the tasks a task depends on (pieces included) and its dependents, each
//! resolved through moves and aliases. `related`, `wake_on` and `follows` are not
//! neighbours.

use std::collections::HashMap;
use time::{OffsetDateTime, Time};

use super::{NoteKind, classify_note, precompute_move_targets};
use crate::model::{Status, Task, TaskId};
use crate::registry::Registry;

fn instant(stamp: &str) -> OffsetDateTime {
    crate::time::parse(stamp).expect("record timestamps are validated at parse")
}

/// The newest own attention event of `task` (§4), or its `created` stamp.
pub(crate) fn own_attention(task: &Task) -> OffsetDateTime {
    let stamps = [task.started.as_deref(), task.reviewed_at.as_deref()]
        .into_iter()
        .flatten()
        .chain(task.entries.iter().map(|entry| entry.at.as_str()))
        .chain(
            task.notes
                .iter()
                .filter(|note| {
                    matches!(
                        classify_note(&note.text),
                        NoteKind::Authored | NoteKind::Transition(_)
                    )
                })
                .map(|note| note.at.as_str()),
        );
    stamps.map(instant).fold(instant(&task.created), Ord::max)
}

/// What a neighbour contributes: its own attention, and its `completed` and `closed`
/// stamps unless it is decayed.
pub(crate) fn neighbour_attention(neighbour: &Task) -> OffsetDateTime {
    let own = own_attention(neighbour);
    if crate::decayed::is_decayed(neighbour) {
        return own;
    }
    [neighbour.completed.as_deref(), neighbour.closed.as_deref()]
        .into_iter()
        .flatten()
        .map(instant)
        .fold(own, Ord::max)
}

/// Last attention over a captured scan of every reachable project, keyed by canonical
/// id. Moved records have no entry: their destination carries the attention.
pub(crate) struct AttentionIndex {
    last: HashMap<TaskId, OffsetDateTime>,
}

impl AttentionIndex {
    pub(crate) fn of_scan(all: &[Task], registry: &Registry, now: OffsetDateTime) -> Self {
        let mut by_canonical_id = HashMap::with_capacity(all.len());
        for (i, task) in all.iter().enumerate() {
            by_canonical_id.insert(registry.canonical_id(&task.id), i);
        }
        let targets = precompute_move_targets(all, registry, &by_canonical_id);
        let resolve = |id: &TaskId| {
            by_canonical_id
                .get(&registry.canonical_id(id))
                .and_then(|&i| targets[i])
        };

        let mut neighbours = vec![Vec::new(); all.len()];
        for (u, task) in all.iter().enumerate() {
            if task.status == Status::Moved {
                continue;
            }
            if let Some(p) = task.parent.as_ref().and_then(resolve)
                && p != u
            {
                // A child always counts toward its parent; a lane parent never
                // counts toward its children.
                neighbours[p].push(u);
                if !all[p].lane {
                    neighbours[u].push(p);
                }
            }
            for d in task.depends.iter().chain(&task.pieces).filter_map(resolve) {
                if d != u {
                    neighbours[u].push(d);
                    neighbours[d].push(u);
                }
            }
        }

        let last = all
            .iter()
            .enumerate()
            .filter(|(_, task)| task.status != Status::Moved)
            .map(|(u, task)| {
                let near: Vec<&Task> = neighbours[u].iter().map(|&v| &all[v]).collect();
                (
                    registry.canonical_id(&task.id),
                    Self::last_for(task, &near, now),
                )
            })
            .collect();
        Self { last }
    }

    pub(crate) fn last(&self, id: &TaskId) -> Option<OffsetDateTime> {
        self.last.get(id).copied()
    }

    /// For one task against given neighbours: the per-lock re-decision in Task 10.
    pub(crate) fn last_for(
        task: &Task,
        neighbours: &[&Task],
        now: OffsetDateTime,
    ) -> OffsetDateTime {
        let elapsed_defer = task
            .defer
            .map(|defer| defer.date().with_time(Time::MIDNIGHT).assume_utc())
            .filter(|&midnight| now >= midnight);
        neighbours
            .iter()
            .map(|neighbour| neighbour_attention(neighbour))
            .chain(elapsed_defer)
            .fold(own_attention(task), Ord::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CREATED: &str = "2026-01-01T00:00:00Z";
    const FRESH: &str = "2026-11-20T10:00:00Z";
    const NOW: &str = "2026-12-01T00:00:00Z";
    const DECISION: &str = "1b4e28ba-2fa1-4d2f-9c83-2d3f9c0a1b2c";

    /// A todo record created at `CREATED` with `frontmatter` lines, notes and entries.
    fn record(id: &str, frontmatter: &str, notes: &[(&str, &str)], entries: &str) -> Task {
        let depends = if frontmatter.contains("depends:") {
            ""
        } else {
            "depends: []\n"
        };
        let mut text = format!(
            "---\nformat: 2\nid: {id}\ntitle: Task {id}\nstatus: todo\npriority: 2\n\
             created: {CREATED}\nupdated: {CREATED}\n{depends}tags: []\n{frontmatter}---\n\n\
             {entries}## Notes\n\n- {CREATED} (add): created\n"
        );
        for (at, body) in notes {
            text.push_str(&format!("- {at} (test): {body}\n"));
        }
        crate::history::fixture(&text, &format!("tasks/{id}.md")).unwrap()
    }

    fn plain(id: &str, frontmatter: &str) -> Task {
        record(id, frontmatter, &[], "")
    }

    fn noted(id: &str, frontmatter: &str) -> Task {
        record(id, frontmatter, &[(FRESH, "worked on it")], "")
    }

    fn at(stamp: &str) -> OffsetDateTime {
        instant(stamp)
    }

    fn last_in(scan: &[Task], id: &str) -> OffsetDateTime {
        let mut registry = Registry::default();
        registry.aliases.insert("old".into(), "sci".into());
        AttentionIndex::of_scan(scan, &registry, at(NOW))
            .last(&TaskId::parse(id).unwrap())
            .unwrap()
    }

    #[test]
    fn each_own_event_kind_moves_attention() {
        assert_eq!(own_attention(&plain("sci-000001", "")), at(CREATED));
        for frontmatter in [
            format!("started: {FRESH}\n"),
            format!("reviewed: true\nreviewed_at: {FRESH}\n"),
        ] {
            let task = plain("sci-000001", &frontmatter);
            assert_eq!(own_attention(&task), at(FRESH), "{frontmatter}");
        }
        for text in [
            "investigated the parser",
            "parked (waiting on user): choose",
            crate::decayed::REVIVED,
            crate::decayed::CONFIRMED,
            "reopened",
        ] {
            let task = record("sci-000001", "", &[(FRESH, text)], "");
            assert_eq!(own_attention(&task), at(FRESH), "{text}");
        }
        let decided = record(
            "sci-000001",
            &format!("open_decisions: [{DECISION}]\n"),
            &[],
            &format!(
                "## Entries\n\n{DECISION} {{\"type\":\"decision\",\"at\":\"{FRESH}\",\"by\":\"author\",\
                 \"subject\":{{\"repo\":\"records\",\"path\":\"tasks/docs/plans/p.md\",\
                 \"commit\":\"0123456789abcdef0123456789abcdef01234567\"}},\
                 \"data\":{{\"kind\":\"approval\",\"origin\":\"workflow\",\"text\":\"Approve?\"}}}}\n\n"
            ),
        );
        assert_eq!(own_attention(&decided), at(FRESH));
    }

    #[test]
    fn bookkeeping_lifecycle_and_field_edits_are_not_events() {
        for text in [
            "curate: keep",
            "attached: log.txt (12 bytes)",
            "quiet-job: quiet-job-abababababab.toml sha256:ab",
            "decayed: was todo; class default; lifetime 30d; last attention 2026-01-01",
            "dropped",
        ] {
            let task = record("sci-000001", "", &[(FRESH, text)], "");
            assert_eq!(own_attention(&task), at(CREATED), "{text}");
        }
        let mut edited = plain("sci-000001", "");
        edited.updated = FRESH.into();
        assert_eq!(own_attention(&edited), at(CREATED));
    }

    #[test]
    fn notes_on_each_neighbour_kind_count() {
        let cases: Vec<Vec<Task>> = vec![
            // child
            vec![
                plain("sci-000001", ""),
                noted("sci-000002", "parent: sci-000001\n"),
            ],
            // parent that is not a lane
            vec![
                noted("sci-000002", ""),
                plain("sci-000001", "parent: sci-000002\n"),
            ],
            // dependency
            vec![
                plain("sci-000001", "depends: [sci-000002]\n"),
                noted("sci-000002", ""),
            ],
            // dependent
            vec![
                plain("sci-000001", ""),
                noted("sci-000002", "depends: [sci-000001]\n"),
            ],
            // foreign piece
            vec![
                plain("sci-000001", "pieces: [ext-000002]\n"),
                noted("ext-000002", ""),
            ],
        ];
        for scan in cases {
            assert_eq!(last_in(&scan, "sci-000001"), at(FRESH), "{scan:?}");
        }
    }

    #[test]
    fn lane_parents_related_and_wake_targets_do_not_count() {
        let cases: Vec<Vec<Task>> = vec![
            vec![
                noted("sci-000002", "lane: true\n"),
                plain("sci-000001", "parent: sci-000002\n"),
            ],
            vec![
                plain("sci-000001", "related: [sci-000002]\n"),
                noted("sci-000002", ""),
            ],
            vec![
                plain("sci-000001", "wake_on: [sci-000002]\n"),
                noted("sci-000002", ""),
            ],
        ];
        for scan in cases {
            assert_eq!(last_in(&scan, "sci-000001"), at(CREATED), "{scan:?}");
        }
    }

    #[test]
    fn a_neighbours_close_counts_unless_it_decayed() {
        let waiter = plain("sci-000001", "depends: [sci-000002]\n");
        let mut done = plain("sci-000002", "");
        done.status = Status::Done;
        done.closed = Some(FRESH.into());
        done.completed = Some(FRESH.into());
        assert_eq!(last_in(&[waiter.clone(), done], "sci-000001"), at(FRESH));

        let mut decayed = plain("sci-000002", "");
        decayed.status = Status::Dropped;
        decayed.tags = vec![crate::decayed::TAG.into()];
        decayed.closed = Some(FRESH.into());
        assert_eq!(last_in(&[waiter, decayed], "sci-000001"), at(CREATED));
    }

    #[test]
    fn an_elapsed_defer_counts_and_a_future_one_does_not() {
        let mut task = plain("sci-000001", "");
        task.defer = Some(crate::defer::Defer::parse("2026-11-25").unwrap());
        assert_eq!(
            AttentionIndex::last_for(&task, &[], at(NOW)),
            at("2026-11-25T00:00:00Z")
        );
        task.defer = Some(crate::defer::Defer::parse("2026-12-02").unwrap());
        assert_eq!(AttentionIndex::last_for(&task, &[], at(NOW)), at(CREATED));
    }

    #[test]
    fn a_dependent_naming_a_pre_move_id_counts() {
        let mut stub = plain("sci-000009", "");
        stub.status = Status::Moved;
        stub.moved_to = Some(TaskId::parse("sci-000001").unwrap());
        let scan = vec![
            stub,
            plain("sci-000001", ""),
            noted("sci-000002", "depends: [old-000009]\n"),
        ];
        assert_eq!(last_in(&scan, "sci-000001"), at(FRESH));
    }
}
