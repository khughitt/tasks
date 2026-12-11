//! The report `tasks decay` prints in both modes (§7 of the task lifetimes design).

use serde::Serialize;

use super::lifetimes::Lifetimes;
use super::select::{Selection, Snapshot};
use super::trend::{TrendRow, trend};
use crate::model::{Status, TaskId};

#[derive(Serialize)]
pub(crate) struct DecayReport {
    pub(crate) applied: bool,
    pub(crate) now: String,
    pub(crate) lifetimes: Lifetimes,
    pub(crate) tasks: Vec<TaskRow>,
    pub(crate) held: Vec<HeldRow>,
    pub(crate) exempt: Vec<ExemptRow>,
    pub(crate) skipped: Vec<SkippedRow>,
    pub(crate) projects: Vec<ProjectRow>,
    pub(crate) unreachable: Vec<String>,
    pub(crate) trend: Vec<TrendRow>,
    pub(crate) warnings: Vec<String>,
}

/// A task the run decays (or, with `--apply`, decayed); `status` is the one before.
#[derive(Serialize)]
pub(crate) struct TaskRow {
    pub(crate) id: TaskId,
    pub(crate) title: String,
    pub(crate) status: Status,
    pub(crate) class: &'static str,
    pub(crate) last_attention: String,
    pub(crate) age_days: i64,
    pub(crate) lifetime_days: i64,
}

#[derive(Serialize)]
pub(crate) struct HeldRow {
    pub(crate) id: TaskId,
    pub(crate) by: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) holder: Option<TaskId>,
}

#[derive(Serialize)]
pub(crate) struct ExemptRow {
    pub(crate) id: TaskId,
    pub(crate) reason: &'static str,
}

/// A task `--apply` decided afresh not to write: `changed`, `member_skipped` or
/// `refused`, with the check or guard in `detail`.
#[derive(Serialize)]
pub(crate) struct SkippedRow {
    pub(crate) id: TaskId,
    pub(crate) reason: &'static str,
    pub(crate) detail: String,
}

#[derive(Serialize)]
pub(crate) struct ProjectRow {
    pub(crate) prefix: String,
    pub(crate) open: usize,
    pub(crate) decays: usize,
    pub(crate) enabled: bool,
}

/// The dry-run report of `selection` over the `scope` prefixes: tasks by project, then
/// oldest attention first; held and exempt by id; one project row per scanned project in
/// scope; the trend over the scope's records.
pub(crate) fn dry_run(
    snapshot: &Snapshot,
    scope: &[String],
    lifetimes: Lifetimes,
    selection: Selection,
    mut warnings: Vec<String>,
) -> DecayReport {
    let in_scope = |prefix: &str| scope.iter().any(|p| p == prefix);
    let mut tasks: Vec<TaskRow> = selection
        .set
        .iter()
        .filter_map(|(id, due)| {
            let task = snapshot.task(id)?;
            Some(TaskRow {
                id: id.clone(),
                title: task.title.clone(),
                status: task.status,
                class: due.class.as_str(),
                last_attention: crate::time::format(due.last_attention),
                age_days: due.age_days,
                lifetime_days: due.lifetime_days,
            })
        })
        .collect();
    tasks.sort_by(|a, b| {
        (&a.id.prefix, &a.last_attention, &a.id).cmp(&(&b.id.prefix, &b.last_attention, &b.id))
    });
    let mut held: Vec<HeldRow> = selection
        .held
        .into_iter()
        .map(|(id, by, holder)| HeldRow {
            id,
            by: by.as_str(),
            holder,
        })
        .collect();
    held.sort_by(|a, b| a.id.cmp(&b.id));
    let mut exempt: Vec<ExemptRow> = selection
        .exempt
        .into_iter()
        .map(|(id, reason)| ExemptRow {
            id,
            reason: reason.as_str(),
        })
        .collect();
    exempt.sort_by(|a, b| a.id.cmp(&b.id));
    let projects = snapshot
        .projects()
        .iter()
        .filter(|(prefix, _)| in_scope(prefix))
        .map(|(prefix, &enabled)| ProjectRow {
            prefix: prefix.clone(),
            open: snapshot
                .tasks()
                .iter()
                .filter(|t| &t.id.prefix == prefix && t.status.is_open())
                .count(),
            decays: tasks.iter().filter(|t| &t.id.prefix == prefix).count(),
            enabled,
        })
        .collect();
    let scoped: Vec<crate::model::Task> = snapshot
        .tasks()
        .iter()
        .filter(|t| in_scope(&t.id.prefix))
        .cloned()
        .collect();
    let unreachable = snapshot.unreachable().to_vec();
    if !unreachable.is_empty() {
        warnings.push(format!(
            "unreachable projects: {}; holds cannot see their tasks, so this set may be wrong",
            unreachable.join(", ")
        ));
    }
    warnings.extend(selection.warnings);
    DecayReport {
        applied: false,
        now: crate::time::format(snapshot.now()),
        lifetimes,
        tasks,
        held,
        exempt,
        skipped: Vec::new(),
        projects,
        unreachable,
        trend: trend(&scoped, snapshot.now()),
        warnings,
    }
}
