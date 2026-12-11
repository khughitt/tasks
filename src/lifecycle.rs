//! Status-change effects on a task record: the field changes a status change makes,
//! shared by the commands that change status and by the subsystems that close or
//! reopen records (decay, revive, migration, retained publication).

use crate::error::{Error, Result};
use crate::model::{Status, Task};

/// When a recurrence completed at `now` comes due again.
pub(crate) fn next_due(
    now: &str,
    every: crate::periodic::Interval,
) -> Result<time::OffsetDateTime> {
    crate::periodic::add(crate::time::parse(now)?, every).ok_or_else(|| {
        Error::Validation(format!(
            "completing now plus every {every} is not a representable timestamp"
        ))
    })
}

/// The field effects of a status change to `to` stamped at `now`, with no checks and no
/// notes: `commands::transition` runs its checks first, and `migrate` renders a drop or close
/// through this (docs/project-operations.md). `model` is recorded on a completion.
pub(crate) fn apply_status_effects(
    registry: &crate::registry::Registry,
    task: &mut Task,
    to: Status,
    now: &str,
    model: Option<String>,
) -> Result<()> {
    let completing = to == Status::Done && task.status != Status::Done;
    let closing = matches!(to, Status::Done | Status::Dropped) && task.status != to;
    if to == Status::Doing && task.started.is_none() {
        task.started = Some(now.to_string());
    }
    if completing {
        task.model = model;
        task.completed = Some(now.to_string());
    } else if task.status == Status::Done && to != Status::Done {
        task.completed = None;
    }
    // Current contract (docs/user-guide.md): every close stamps `closed`; a reopen clears it. `move` never
    // passes through here, so a tombstone carries none.
    if closing {
        task.closed = Some(now.to_string());
    } else if matches!(task.status, Status::Done | Status::Dropped) && to.is_open() {
        task.closed = None;
    }
    if task.status != to {
        // Current contract (docs/task-model.md): a deferral is spent by a status change.
        task.defer = None;
        if task.status == Status::Shelved {
            let targets = std::mem::take(&mut task.wake_on);
            crate::related::carry_wake_targets(registry, task, targets);
            task.wake_on.clear();
        }
        // Current contract (docs/user-guide.md): a status change spends a review; a return to idea
        // arrives unreviewed.
        task.reviewed = false;
        task.reviewed_at = None;
        task.awaiting_user = false;
    }
    task.status = to;
    if completing && let Some(every) = task.every {
        next_due(now, every)?;
        task.last_done = Some(now.to_string());
    }
    Ok(())
}
