//! What `tasks revive` restores, and the record transformation it applies (§7 of the
//! task lifetimes design, Ruling 3).

use std::collections::{BTreeMap, BTreeSet};

use crate::decayed::{Standing, events, is_decayed};
use crate::error::{Error, Result};
use crate::model::{HarnessProvenance, Note, Status, Task, TaskId};
use crate::registry::Registry;

/// Why a task is in the restore set: the first that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Reason {
    Requested,
    Ancestor,
    Prerequisite,
}

impl Reason {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Reason::Requested => "requested",
            Reason::Ancestor => "ancestor",
            Reason::Prerequisite => "prerequisite",
        }
    }
}

/// A decayed task to restore, to the status its standing receipt names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub(crate) id: TaskId,
    pub(crate) to: Status,
    pub(crate) reason: Reason,
    /// The standing receipt's stamp and text, which the write checks again.
    pub(crate) receipt: (String, String),
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RestoreSet {
    /// In write order: an ancestor before its descendants, otherwise by project, then id.
    pub(crate) members: Vec<Member>,
    /// Named ids that are already open.
    pub(crate) already_open: Vec<TaskId>,
    /// Ancestors the walk reached that are closed and not decayed: they stay closed.
    pub(crate) closed_ancestors: Vec<TaskId>,
}

/// One visited task: how it was reached and where its parent chain goes.
struct Visit {
    reasons: BTreeSet<Reason>,
    parent: Option<TaskId>,
    decayed: Option<(Status, (String, String))>,
}

/// Builds and checks the whole set (Ruling 3): the walk from `ids` through every
/// ancestor of a visited task, and through what a named id, or a task visited as a
/// prerequisite, depends on; it passes through open tasks, stops below a closed task
/// that is not decayed, and restores only the decayed tasks it reaches. `lookup` reads
/// any project by canonical id.
pub(crate) fn restore_set(
    registry: &Registry,
    ids: &[TaskId],
    mut lookup: impl FnMut(&TaskId) -> Result<Option<Task>>,
) -> Result<RestoreSet> {
    let mut visits: BTreeMap<TaskId, Visit> = BTreeMap::new();
    let mut set = RestoreSet::default();
    // (task, reason it is reached by, whether its prerequisites are walked)
    let mut queue: Vec<(Task, Reason)> = Vec::new();
    for named in ids {
        let task = crate::dependency::resolve(registry, named, &mut lookup)?
            .ok_or_else(|| Error::TaskNotFound(named.to_string()))?;
        if task.status.is_open() {
            set.already_open.push(registry.canonical_id(&task.id));
        } else if !is_decayed(&task) {
            return Err(Error::Validation(format!(
                "{} is {} and not decayed, so there is nothing to revive; reopen it with `tasks edit {} --status todo`",
                task.id,
                task.status.as_str(),
                task.id
            )));
        }
        queue.push((task, Reason::Requested));
    }
    while let Some((task, reason)) = queue.pop() {
        let id = registry.canonical_id(&task.id);
        let first = !visits.contains_key(&id);
        let walks_prerequisites = reason != Reason::Ancestor;
        let walked_before = visits
            .get(&id)
            .is_some_and(|v| v.reasons.iter().any(|r| *r != Reason::Ancestor));
        if first {
            let decayed = if is_decayed(&task) {
                Some(standing(&task)?)
            } else {
                None
            };
            visits.insert(
                id.clone(),
                Visit {
                    reasons: BTreeSet::new(),
                    parent: task.parent.as_ref().map(|p| registry.canonical_id(p)),
                    decayed,
                },
            );
        }
        visits
            .get_mut(&id)
            .expect("inserted above")
            .reasons
            .insert(reason);
        // A closed task that is not decayed is where the walk stops.
        if !task.status.is_open() && !is_decayed(&task) {
            if reason == Reason::Ancestor && first {
                set.closed_ancestors.push(id);
            }
            continue;
        }
        if first
            && let Some(parent) = &task.parent
            && let Some(parent) = crate::dependency::resolve(registry, parent, &mut lookup)?
        {
            queue.push((parent, Reason::Ancestor));
        }
        if walks_prerequisites && !walked_before {
            for prerequisite in &task.depends {
                if let Some(found) =
                    crate::dependency::resolve(registry, prerequisite, &mut lookup)?
                {
                    queue.push((found, Reason::Prerequisite));
                }
            }
        }
    }
    set.members = order(&visits);
    Ok(set)
}

/// The status and receipt a decayed task's single standing receipt names.
fn standing(task: &Task) -> Result<(Status, (String, String))> {
    match events(task).standing {
        Standing::One { note, receipt, .. } => {
            Ok((receipt.was, (note.at.clone(), note.text.clone())))
        }
        Standing::None => Err(Error::Validation(format!(
            "{} is decayed but has no standing receipt, so the status to restore is unknown; confirm the drop with `tasks edit {} --rm-tag decayed`, then reopen it with `tasks edit {} --status todo`",
            task.id, task.id, task.id
        ))),
        Standing::Ambiguous(notes) => {
            let named: Vec<String> = notes
                .iter()
                .map(|note| format!("{} {:?}", note.at, note.text))
                .collect();
            Err(Error::Validation(format!(
                "{} has {} standing receipts ({}), so the status to restore is ambiguous; confirm the drop with `tasks edit {} --rm-tag decayed`, then reopen it with `tasks edit {} --status todo`",
                task.id,
                notes.len(),
                named.join("; "),
                task.id,
                task.id
            )))
        }
    }
}

/// The decayed visits in write order: an ancestor before its descendants, otherwise by
/// project, then id.
fn order(visits: &BTreeMap<TaskId, Visit>) -> Vec<Member> {
    let members: BTreeMap<&TaskId, &Visit> = visits
        .iter()
        .filter(|(_, visit)| visit.decayed.is_some())
        .collect();
    // Each member's member ancestors, through open tasks the walk passed.
    let ancestors = |id: &TaskId| -> Vec<&TaskId> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut next = visits.get(id).and_then(|v| v.parent.as_ref());
        while let Some(parent) = next {
            if !seen.insert(parent) {
                break;
            }
            if let Some((key, _)) = members.get_key_value(parent) {
                out.push(*key);
            }
            next = visits.get(parent).and_then(|v| v.parent.as_ref());
        }
        out
    };
    let mut written: BTreeSet<&TaskId> = BTreeSet::new();
    let mut out = Vec::with_capacity(members.len());
    while out.len() < members.len() {
        let next = members
            .keys()
            .filter(|id| !written.contains(*id))
            .find(|id| {
                ancestors(id)
                    .iter()
                    .all(|a| written.contains(a) || a == *id)
            })
            .copied()
            .unwrap_or_else(|| {
                // A parent cycle: no member is free; take the first left.
                *members
                    .keys()
                    .find(|id| !written.contains(*id))
                    .expect("one left")
            });
        written.insert(next);
        let visit = members[next];
        let (to, receipt) = visit.decayed.clone().expect("members are decayed");
        out.push(Member {
            id: next.clone(),
            to,
            reason: *visit.reasons.first().expect("a visit has a reason"),
            receipt,
        });
    }
    out
}

/// Returns the record to `to`: the status effects (which clear `closed`, and leave an
/// idea unreviewed), the `decayed` tag removed, and the `revived` note appended at `now`.
pub(crate) fn mark_revived(
    registry: &Registry,
    task: &mut Task,
    to: Status,
    by: &str,
    provenance: Option<HarnessProvenance>,
    now: &str,
) -> Result<()> {
    crate::lifecycle::apply_status_effects(registry, task, to, now, None)?;
    task.tags.retain(|tag| tag != crate::decayed::TAG);
    task.notes.push(Note {
        at: now.to_string(),
        by: by.to_string(),
        text: crate::decayed::REVIVED.to_string(),
        provenance,
        occurrence: Default::default(),
    });
    Ok(())
}

#[cfg(test)]
mod tests;
