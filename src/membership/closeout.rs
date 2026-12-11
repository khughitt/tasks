//! Evidence for a fresh goal completion and for prime's closeout invitation.
use super::{Membership, Walk};
use crate::dependency::{self, Verdict};
use crate::error::{Error, Result};
use crate::model::{Status, Task, TaskId};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt::Display;

#[derive(Default)]
pub(crate) struct Closeout {
    direct: Vec<Direct>,
    pub(crate) open: BTreeSet<TaskId>,
    /// Decayed members: walked as open ones are, and recorded apart (docs/task-model.md).
    pub(crate) decayed: BTreeSet<TaskId>,
    pub(crate) missing: BTreeSet<(TaskId, TaskId)>,
    has_foreign_hold: bool,
}

/// A direct prerequisite that is not satisfied, as stored, and whether it is decayed.
struct Direct {
    id: TaskId,
    /// The rendering a refusal shows: decayed entries carry their remedy.
    marked: String,
    decayed: bool,
}

impl Display for Direct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.marked)
    }
}

fn joined<T: Display>(items: impl IntoIterator<Item = T>, separator: &str) -> String {
    items
        .into_iter()
        .map(|item| item.to_string())
        .collect::<Vec<_>>()
        .join(separator)
}

impl Closeout {
    fn frontier(&self) -> String {
        joined(
            self.missing
                .iter()
                .map(|(source, target)| format!("{source} -> {target}")),
            ", ",
        )
    }

    pub(crate) fn refusal(&self, goal: &TaskId) -> Option<Error> {
        let id = goal.to_string();
        if !self.direct.is_empty() {
            return Some(Error::OpenDependencies(id, joined(&self.direct, ", ")));
        }
        if !self.missing.is_empty() {
            let mut detail = self.frontier();
            if !self.open.is_empty() {
                detail.push_str(&format!("; open members: {}", joined(&self.open, ", ")));
            }
            return Some(Error::UnresolvedGoalMembers(id, detail));
        }
        if !self.decayed.is_empty() {
            let mut detail = joined(
                self.decayed.iter().map(|member| {
                    format!("{member} (decayed: {})", crate::decayed::remedy(member))
                }),
                ", ",
            );
            if !self.open.is_empty() {
                detail.push_str(&format!("; open members: {}", joined(&self.open, ", ")));
            }
            return Some(Error::DecayedGoalMembers(id, detail));
        }
        if self.open.is_empty() {
            return None;
        }
        let detail = joined(&self.open, ", ");
        Some(if self.has_foreign_hold {
            Error::OpenGoalMembers(id, detail)
        } else {
            Error::OpenDescendants(id, detail)
        })
    }

    pub(crate) fn waived(
        &self,
        goal: &TaskId,
        registry: &crate::registry::Registry,
    ) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.direct.is_empty() {
            warnings.push(format!(
                "{goal} forced completion: direct dependencies: {}",
                joined(
                    self.direct
                        .iter()
                        .map(|direct| registry.canonical_id(&direct.id))
                        .collect::<BTreeSet<_>>(),
                    ", "
                )
            ));
        }
        if !self.missing.is_empty() {
            warnings.push(format!(
                "{goal} forced completion: unresolved goal members: {}",
                self.frontier()
            ));
        }
        if !self.decayed.is_empty() {
            warnings.push(format!(
                "{goal} forced completion: decayed members: {}",
                joined(&self.decayed, ", ")
            ));
        }
        if !self.open.is_empty() {
            warnings.push(format!(
                "{goal} forced completion: open members: {}",
                joined(&self.open, ", ")
            ));
        }
        warnings
    }

    /// Either invite the goal, or explain holds other than unfinished member work. A
    /// decayed member or prerequisite holds the goal without a line: decay raises no
    /// question at a session's start (docs/task-model.md).
    pub(crate) fn offer(&self, goal: &TaskId, warnings: &mut Vec<String>) -> bool {
        if !self.missing.is_empty() {
            warnings.push(format!(
                "{goal} has unresolved goal members: {}",
                self.frontier()
            ));
            return false;
        }
        if !self.decayed.is_empty() || !self.open.is_empty() {
            return false;
        }
        if self.direct.is_empty() {
            return true;
        }
        let open: Vec<&TaskId> = self
            .direct
            .iter()
            .filter(|direct| !direct.decayed)
            .map(|direct| &direct.id)
            .collect();
        if !open.is_empty() {
            warnings.push(format!(
                "{goal} has no open children or pieces but is held by open prerequisites: {}; it joins closeout when they close",
                joined(open, ", ")
            ));
        }
        false
    }
}

enum Visit {
    Enter(Box<Task>),
    Leave(TaskId),
}

impl Membership<'_> {
    pub(crate) fn closeout(&mut self, goal: &Task) -> Result<Closeout> {
        self.closeout_for(goal, Walk::Completion)
    }

    /// The projected member frontier. Direct prerequisites come from the action's
    /// dependency view and are evaluated independently.
    pub(crate) fn closeout_members(&mut self, goal: &Task) -> Result<Closeout> {
        self.closeout_for(goal, Walk::Projected)
    }

    fn closeout_for(&mut self, goal: &Task, walk: Walk) -> Result<Closeout> {
        let registry = self.registry;
        let root = registry.canonical_id(&goal.id);
        let mut evidence = Closeout::default();
        let mut stack = vec![Visit::Enter(Box::new(goal.clone()))];
        let mut path = Vec::<TaskId>::new();
        let mut active = HashMap::new();
        let mut finished = HashSet::new();
        while let Some(visit) = stack.pop() {
            let task = match visit {
                Visit::Leave(id) => {
                    active.remove(&id);
                    path.pop();
                    finished.insert(id);
                    continue;
                }
                Visit::Enter(task) => task,
            };
            let id = registry.canonical_id(&task.id);
            let decayed = crate::decayed::is_decayed(&task);
            if finished.contains(&id) || (task.status == Status::Dropped && !decayed) {
                continue;
            }
            if let Some(&start) = active.get(&id) {
                if matches!(walk, Walk::Projected) {
                    evidence.missing.insert((path.last().unwrap().clone(), id));
                    continue;
                }
                let mut cycle = path[start..].to_vec();
                let least = cycle.iter().enumerate().min_by_key(|(_, k)| *k).unwrap().0;
                cycle.rotate_left(least);
                cycle.push(cycle[0].clone());
                return Err(Error::GoalMembershipCycle(
                    root.to_string(),
                    joined(&cycle, " -> "),
                ));
            }
            if id != root && task.status.is_open() {
                evidence.open.insert(id.clone());
            } else if id != root && decayed {
                evidence.decayed.insert(id.clone());
            }
            active.insert(id.clone(), path.len());
            path.push(id.clone());
            stack.push(Visit::Leave(id.clone()));
            let (mut reached, missing) = self.neighbors(&task, walk)?;
            evidence
                .missing
                .extend(missing.into_iter().map(|key| (id.clone(), key)));
            reached.sort_by_key(|t| registry.canonical_id(&t.id));
            stack.extend(reached.into_iter().rev().map(|t| Visit::Enter(Box::new(t))));
        }

        if matches!(walk, Walk::Projected) {
            return Ok(evidence);
        }
        // The unique local parent chain determines whether an open member also
        // has an effective local-only path, independently of DFS visit order.
        if !evidence.open.is_empty() {
            let local = self.projects[&root.prefix]
                .as_ref()
                .expect("goal scan is seeded");
            let mut local_open = BTreeSet::new();
            let mut pending = vec![root.clone()];
            let mut seen = HashSet::new();
            while let Some(parent) = pending.pop() {
                if !seen.insert(parent.clone()) {
                    continue;
                }
                for &slot in local.index.children_of_id(&parent) {
                    let child = &local.tasks[slot];
                    if child.status != Status::Dropped || crate::decayed::is_decayed(child) {
                        let id = registry.canonical_id(&child.id);
                        if child.status.is_open() {
                            local_open.insert(id.clone());
                        }
                        pending.push(id);
                    }
                }
            }
            evidence.has_foreign_hold = !evidence.open.is_subset(&local_open);
        }
        // Pieces are entries of `depends`; one the walk recorded as a decayed member is
        // held as a member, not as a direct prerequisite.
        for dep in &goal.depends {
            let found = dependency::resolve(registry, dep, |key| self.lookup(key))?;
            let found = found.filter(|t| t.status != Status::Moved);
            if dependency::verdict(found.as_ref()) == Verdict::Satisfied {
                continue;
            }
            if found
                .as_ref()
                .is_some_and(|t| evidence.decayed.contains(&registry.canonical_id(&t.id)))
            {
                continue;
            }
            evidence.direct.push(Direct {
                id: dep.clone(),
                marked: crate::decayed::marked(dep, found.as_ref()),
                decayed: found.as_ref().is_some_and(crate::decayed::is_decayed),
            });
        }
        Ok(evidence)
    }
}
