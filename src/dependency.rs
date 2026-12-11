//! What a stored dependency means once resolved, shared by every caller that judges one:
//! the move-aware lookup and the single satisfaction rule. Each caller supplies its own
//! lookup, so which copy of a record answers stays the caller's policy. See
//! docs/task-model.md (existing contracts).

use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::registry::Registry;

/// `Error::UnresolvableId` with the registration, availability or worktree-publication
/// suffix for foreign targets; shared by `dep` and `pieces` writers.
pub(crate) fn unresolvable(registry: &Registry, own_prefix: &str, id: &TaskId) -> Result<Error> {
    let error = Error::UnresolvableId(id.to_string());
    if id.prefix == registry.canonical_prefix(own_prefix) {
        return Ok(error);
    }
    let next = match crate::scope::config_dir(registry, &id.prefix) {
        None => format!(
            "; project {} is not registered on this host; check tasks projects --paths and register its authoritative records before linking",
            id.prefix
        ),
        Some(dir) if !crate::scope::has_config(&dir)? => format!(
            "; registered records at {} are unavailable; restore or repair that project's registration before linking",
            dir.display()
        ),
        Some(dir) => format!(
            "; foreign dependencies read registered records at {}, even when invoked from the upstream worktree; this record is absent there. Check the ID; if it exists only in a worktree, coordinate with its owner to publish the record and needed artifacts there before linking, and publish completion before expecting downstream readiness. A tasks show location hint does not publish records; see docs/project-operations.md#publish-records-for-cross-project-dependencies",
            dir.display()
        ),
    };
    Ok(error.with_suffix(&next))
}

/// What one resolved dependency says. Callers keep their own handling of `Unresolved`;
/// none of them may treat it as satisfied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Satisfied,
    Open,
    Unresolved,
}

/// The record a dependency on `id` means: the end of its `moved_to` chain, read through
/// `lookup` with every hop canonicalized first. `None` for a missing record or a move loop;
/// a failing lookup is the caller's error.
pub fn resolve(
    registry: &Registry,
    id: &TaskId,
    lookup: impl FnMut(&TaskId) -> Result<Option<Task>>,
) -> Result<Option<Task>> {
    resolve_canonical(registry, &registry.canonical_id(id), lookup)
}

/// Like `resolve`, with an already canonicalized first ID; moved-to hops are still raw.
pub fn resolve_canonical(
    registry: &Registry,
    id: &TaskId,
    mut lookup: impl FnMut(&TaskId) -> Result<Option<Task>>,
) -> Result<Option<Task>> {
    let first = lookup(id)?;
    crate::tombstone::follow(first, |id| lookup(&registry.canonical_id(id)))
}

/// The one satisfaction rule: a settled record satisfies (done, recurring done until it is
/// restarted, dropped); an open one, shelved included, does not, and neither does a
/// decayed one, which answers as open (docs/task-model.md).
pub fn verdict(task: Option<&Task>) -> Verdict {
    match task {
        Some(task) if crate::decayed::is_settled(task) => Verdict::Satisfied,
        Some(_) => Verdict::Open,
        None => Verdict::Unresolved,
    }
}

/// When a satisfied record was settled: a confirmed drop at its `decay confirmed` note,
/// since it satisfied nothing while it stood decayed; any other closure at `closed`.
pub fn satisfied_at(task: &Task) -> Option<String> {
    match crate::decayed::events(task).standing {
        crate::decayed::Standing::One {
            confirmed: Some(note),
            ..
        } => Some(note.at.clone()),
        _ => task.closed.clone(),
    }
}

/// Every task in `scan` whose `depends` names `target` under any spelling (a retired
/// prefix counts). The match is literal: it does not follow move chains. `target` must
/// already be canonical; it is not canonicalized again (see `Registry::canonical_id`).
/// Shared by `show`'s dependents and `move`'s inbound inventory.
pub fn dependents<'a>(
    registry: &'a Registry,
    scan: &'a [Task],
    target: &'a TaskId,
) -> impl Iterator<Item = &'a Task> + 'a {
    scan.iter().filter(move |task| {
        task.depends
            .iter()
            .any(|dep| registry.canonical_id(dep) == *target)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Error;
    use crate::model::{Status, Task, TaskId};
    use crate::registry::Registry;
    use std::collections::HashMap;

    fn task(id: &str, status: Status, extra: &str) -> Task {
        let text = format!(
            "---\nid: {id}\ntitle: T\nstatus: {}\npriority: 2\n\
created: 2026-10-01T00:00:00Z\nupdated: 2026-10-01T00:00:00Z\ndepends: []\ntags: []\n{extra}---\n",
            status.as_str(),
        );
        crate::history::fixture(&text, &format!("tasks/{id}.md")).unwrap()
    }

    fn id(text: &str) -> TaskId {
        TaskId::parse(text).unwrap()
    }

    fn map(tasks: &[Task]) -> HashMap<TaskId, Task> {
        tasks
            .iter()
            .map(|task| (task.id.clone(), task.clone()))
            .collect()
    }

    fn judge(registry: &Registry, records: &HashMap<TaskId, Task>, of: &str) -> Verdict {
        let found = resolve(registry, &id(of), |id| Ok(records.get(id).cloned())).unwrap();
        verdict(found.as_ref())
    }

    fn record(status: &str, tags: &str, notes: &[(&str, &str)]) -> Task {
        let mut text = format!(
            "---\nid: sci-00000d\ntitle: T\nstatus: {status}\npriority: 2\n\
created: 2026-10-01T00:00:00Z\nupdated: 2026-10-01T00:00:00Z\n\
closed: 2026-11-01T00:00:00Z\ndepends: []\ntags: [{tags}]\n---\n\n## Notes\n\n"
        );
        for (at, body) in notes {
            text.push_str(&format!("- {at} (fixture): {body}\n"));
        }
        crate::history::fixture(&text, "tasks/sci-00000d.md").unwrap()
    }

    #[test]
    fn decayed_record_satisfies_nothing_and_a_confirmed_drop_settles_at_confirmation() {
        let receipt = (
            "2026-11-01T00:00:00Z",
            "decayed: was todo; class default; lifetime 30d; last attention 2026-09-01",
        );
        let decayed = record("dropped", "decayed", &[receipt]);
        assert_eq!(verdict(Some(&decayed)), Verdict::Open);
        let stray = record("done", "decayed", &[]);
        assert_eq!(verdict(Some(&stray)), Verdict::Satisfied);
        assert_eq!(
            satisfied_at(&stray).as_deref(),
            Some("2026-11-01T00:00:00Z")
        );
        let confirmed = record(
            "dropped",
            "",
            &[receipt, ("2026-11-03T00:00:00Z", "decay confirmed")],
        );
        assert_eq!(verdict(Some(&confirmed)), Verdict::Satisfied);
        assert_eq!(
            satisfied_at(&confirmed).as_deref(),
            Some("2026-11-03T00:00:00Z")
        );
        let deliberate = record("dropped", "", &[("2026-11-01T00:00:00Z", "dropped")]);
        assert_eq!(
            satisfied_at(&deliberate).as_deref(),
            Some("2026-11-01T00:00:00Z")
        );
    }

    #[test]
    fn dependency_lookup_authority_and_verdicts() {
        let registry = Registry::default();
        let closed = "closed: 2026-10-02T00:00:00Z\n";

        // The lookup the caller passes is the authority: one id, two copies, two answers.
        let a = map(&[task("sci-000001", Status::Todo, "")]);
        let b = map(&[task("sci-000001", Status::Done, closed)]);
        assert_eq!(judge(&registry, &a, "sci-000001"), Verdict::Open);
        assert_eq!(judge(&registry, &b, "sci-000001"), Verdict::Satisfied);
        let found = resolve(&registry, &id("sci-000001"), |id| Ok(b.get(id).cloned()))
            .unwrap()
            .unwrap();
        assert_eq!(found.closed.as_deref(), Some("2026-10-02T00:00:00Z"));

        // A recurring done satisfies even when its next occurrence is long due; a
        // restarted occurrence blocks again.
        let due = map(&[task(
            "sci-000002",
            Status::Done,
            &format!("every: 1d\n{closed}"),
        )]);
        assert_eq!(judge(&registry, &due, "sci-000002"), Verdict::Satisfied);
        let restarted = map(&[task("sci-000002", Status::Doing, "every: 1d\n")]);
        assert_eq!(judge(&registry, &restarted, "sci-000002"), Verdict::Open);

        let dropped = map(&[task("sci-000003", Status::Dropped, closed)]);
        assert_eq!(judge(&registry, &dropped, "sci-000003"), Verdict::Satisfied);
        let shelved = map(&[task("sci-000004", Status::Shelved, "")]);
        assert_eq!(judge(&registry, &shelved, "sci-000004"), Verdict::Open);
        assert_eq!(judge(&registry, &a, "sci-00000f"), Verdict::Unresolved);
        let looped = map(&[
            task("sci-000005", Status::Moved, "moved_to: fam-000005\n"),
            task("fam-000005", Status::Moved, "moved_to: sci-000005\n"),
        ]);
        assert_eq!(judge(&registry, &looped, "sci-000005"), Verdict::Unresolved);

        // An alias resolves to its live prefix before every lookup, including each move
        // hop, and the terminal record keeps its own canonical id.
        let mut aliased = Registry::default();
        aliased.aliases.insert("old".into(), "sci".into());
        aliased.aliases.insert("was".into(), "fam".into());
        let chain = map(&[
            task("sci-000006", Status::Moved, "moved_to: was-000006\n"),
            task("fam-000006", Status::Todo, ""),
        ]);
        let mut asked = Vec::new();
        let found = resolve(&aliased, &id("old-000006"), |id| {
            asked.push(id.to_string());
            Ok(chain.get(id).cloned())
        })
        .unwrap()
        .unwrap();
        assert_eq!(found.id, id("fam-000006"));
        assert_eq!(asked, ["sci-000006", "fam-000006"]);
        assert_eq!(verdict(Some(&found)), Verdict::Open);

        // A lookup that fails is the caller's error, never an unresolved dependency.
        let failed = resolve(&registry, &id("sci-000007"), |_| {
            Err(Error::Validation("corrupt record".into()))
        });
        assert!(matches!(failed, Err(Error::Validation(message)) if message == "corrupt record"));
    }
}
