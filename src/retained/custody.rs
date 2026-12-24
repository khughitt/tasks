//! The custody evaluation behind `tasks retained state`, and the clearance a close
//! requires of it. Decay's `retained` exemption asks the same two questions
//! (docs/task-model.md).

use super::incoming::IncomingScope;
use super::state::RetainedState;
use super::{basis, state as history};
use crate::error::Result;
use crate::model::TaskId;
use crate::registry::Registry;
use crate::repo::Project;

pub(crate) use super::incoming::ScanCache;

#[cfg(test)]
thread_local! {
    pub(crate) static BEFORE_STATE_RETURN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

/// `id`'s retained state read from `project`: the pinned history at `at` (or the current
/// basis), and with no `at` the incoming custody other records hold for it, across every
/// registered project when `all_projects`. The state carries the replay's own warnings;
/// the second value holds the pinned read's and the incoming walk's, which a caller
/// places after any warnings of its own.
pub(crate) fn evaluate(
    project: &Project,
    registry: &Registry,
    id: &TaskId,
    at: Option<&str>,
    host: Option<&str>,
    all_projects: bool,
) -> Result<(RetainedState, Vec<String>)> {
    evaluate_with_scan(project, registry, id, at, host, all_projects, None)
}

pub(crate) fn evaluate_decay(
    project: &Project,
    registry: &Registry,
    id: &TaskId,
    cache: &mut ScanCache,
) -> Result<(RetainedState, Vec<String>)> {
    cache.begin_evaluation();
    evaluate_with_scan(project, registry, id, None, None, true, Some(cache))
}

fn evaluate_with_scan(
    project: &Project,
    registry: &Registry,
    id: &TaskId,
    at: Option<&str>,
    host: Option<&str>,
    all_projects: bool,
    mut cache: Option<&mut ScanCache>,
) -> Result<(RetainedState, Vec<String>)> {
    // Resolve user revision expressions live before pinning immutable proof reads.
    let at_commit = at
        .map(|revision| basis::resolve(project, revision))
        .transpose()?;
    let project = super::read::start_batched(project)?;
    let pinned = basis::read(&project, id, at_commit.as_deref())?;
    super::proof::validate_history(&project, &pinned, host)?;
    super::reconcile::validate_terminal_history(&project, &pinned)?;
    let mut out = history::replay(&project, &pinned.task, &pinned.basis, host)?;
    let mut incoming_warnings = Vec::new();
    let prepared = if at.is_none() {
        let (prepared, warnings) = super::incoming::collect(
            &project,
            registry,
            id,
            &pinned,
            host,
            all_projects,
            cache.as_deref_mut(),
        )?;
        incoming_warnings = warnings;
        Some(prepared)
    } else {
        None
    };
    #[cfg(test)]
    BEFORE_STATE_RETURN.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
    if let Some(prepared) = prepared {
        out.incoming = super::incoming::recheck_freshness(
            &project,
            registry,
            id,
            &pinned,
            prepared,
            cache.as_deref_mut(),
        )?;
    }
    if let Some(cache) = cache {
        cache.verify_replacements()?;
    }
    let mut trailing = pinned.warnings;
    trailing.extend(incoming_warnings);
    Ok((out, trailing))
}

/// Whether `state`, read with `all_projects`, clears `id` for a drop: complete, incoming
/// custody complete across all projects and empty, no unfinished operation, and every
/// `kept` item owned by the user or by another open task (`open_task` answers for an
/// owner's id). A `session:` owner does not clear a drop. The error names the first
/// reason it is not cleared.
pub(crate) fn clears_drop(
    state: &RetainedState,
    id: &TaskId,
    open_task: impl Fn(&TaskId) -> bool,
) -> std::result::Result<(), String> {
    if !state.complete {
        return Err("retained state is incomplete".into());
    }
    if state.incoming.scope != IncomingScope::AllProjects {
        return Err("incoming custody was not read across all projects".into());
    }
    if state.incoming.complete != Some(true) {
        return Err("incoming custody is incomplete".into());
    }
    if let Some(item) = state.incoming.items.first() {
        return Err(format!(
            "incoming custody holds {} item(s), the first {}",
            state.incoming.items.len(),
            serde_json::to_string(item).unwrap_or_default()
        ));
    }
    let mut last_phase = std::collections::BTreeMap::new();
    for entry in &state.operations {
        let key = (&entry.note.key.coordinator, &entry.note.key.operation_id);
        last_phase.insert(key, entry.note.phase.as_str());
    }
    if let Some(((coordinator, operation), phase)) = last_phase
        .iter()
        .find(|(_, phase)| !matches!(**phase, "completed" | "reconciled"))
    {
        return Err(format!(
            "operation {operation} of {coordinator} is unfinished at phase {phase}"
        ));
    }
    for item in &state.items {
        let Some(record) = &item.record else {
            return Err(format!(
                "retained item {} has no readable record",
                item.identity.path
            ));
        };
        if record.state != "kept" {
            continue;
        }
        let settled = record.next_owner == "user"
            || record
                .next_owner
                .strip_prefix("task:")
                .and_then(|owner| TaskId::parse(owner).ok())
                .is_some_and(|owner| owner != *id && open_task(&owner));
        if !settled {
            return Err(format!(
                "kept item {} is owned by {}",
                item.identity.path, record.next_owner
            ));
        }
    }
    Ok(())
}
