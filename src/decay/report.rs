//! The report `tasks decay` prints in both modes (§7 of the task lifetimes design).

use serde::Serialize;

use super::lifetimes::Lifetimes;
use super::select::Due;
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

/// Why `--apply` did not write a task of the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    /// The decision under the lock was no longer `decay`.
    Changed,
    /// One of the goal's members was skipped.
    MemberSkipped,
    /// A guard refused the write, or its batch could not start.
    Refused,
}

impl Skip {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Skip::Changed => "changed",
            Skip::MemberSkipped => "member_skipped",
            Skip::Refused => "refused",
        }
    }
}

pub(crate) struct Applied {
    /// Each task written, with its status before and the decision that wrote it.
    pub(crate) written: Vec<(TaskId, Status, Due)>,
    pub(crate) skipped: Vec<(TaskId, Skip, String)>,
    pub(crate) warnings: Vec<String>,
}

/// `tasks revive`'s report (§7 of the task lifetimes design).
#[derive(Serialize)]
pub(crate) struct ReviveReport {
    pub(crate) revived: Vec<RevivedRow>,
    pub(crate) left_decayed: Vec<LeftRow>,
    pub(crate) warnings: Vec<String>,
}

/// A task revived, with the status it returned to and why it was in the set.
#[derive(Serialize)]
pub(crate) struct RevivedRow {
    pub(crate) id: TaskId,
    pub(crate) status: Status,
    pub(crate) reason: &'static str,
}

/// A decayed child left decayed under a revived parent.
#[derive(Serialize)]
pub(crate) struct LeftRow {
    pub(crate) id: TaskId,
    pub(crate) parent: TaskId,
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
    warnings: Vec<String>,
) -> DecayReport {
    let rows = selection
        .set
        .iter()
        .filter_map(|(id, due)| Some((id, snapshot.task(id)?.status, due)));
    let tasks = task_rows(snapshot, rows);
    build(
        snapshot,
        scope,
        lifetimes,
        selection,
        tasks,
        Vec::new(),
        warnings,
        false,
    )
}

/// The report of an `--apply` run: `tasks` lists what it wrote, with the status before,
/// and `skipped` what it decided afresh not to write; the projects and the trend read the
/// records as written.
pub(crate) fn applied(
    snapshot: &Snapshot,
    scope: &[String],
    lifetimes: Lifetimes,
    selection: Selection,
    applied: Applied,
    mut warnings: Vec<String>,
) -> DecayReport {
    let rows = applied
        .written
        .iter()
        .map(|(id, before, due)| (id, *before, due));
    let tasks = task_rows(snapshot, rows);
    let mut skipped: Vec<SkippedRow> = applied
        .skipped
        .into_iter()
        .map(|(id, skip, detail)| SkippedRow {
            id,
            reason: skip.as_str(),
            detail,
        })
        .collect();
    skipped.sort_by(|a, b| a.id.cmp(&b.id));
    warnings.extend(applied.warnings);
    build(
        snapshot, scope, lifetimes, selection, tasks, skipped, warnings, true,
    )
}

/// Rows by project, then oldest attention first.
fn task_rows<'a>(
    snapshot: &Snapshot,
    rows: impl Iterator<Item = (&'a TaskId, Status, &'a super::select::Due)>,
) -> Vec<TaskRow> {
    let mut tasks: Vec<TaskRow> = rows
        .filter_map(|(id, status, due)| {
            let task = snapshot.task(id)?;
            Some(TaskRow {
                id: id.clone(),
                title: task.title.clone(),
                status,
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
    tasks
}

#[allow(clippy::too_many_arguments)]
fn build(
    snapshot: &Snapshot,
    scope: &[String],
    lifetimes: Lifetimes,
    selection: Selection,
    tasks: Vec<TaskRow>,
    skipped: Vec<SkippedRow>,
    mut warnings: Vec<String>,
    applied: bool,
) -> DecayReport {
    let in_scope = |prefix: &str| scope.iter().any(|p| p == prefix);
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
        applied,
        now: crate::time::format(snapshot.now()),
        lifetimes,
        tasks,
        held,
        exempt,
        skipped,
        projects,
        unreachable,
        trend: trend(&scoped, snapshot.now()),
        warnings,
    }
}
