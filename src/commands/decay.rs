//! `tasks decay`: the tasks past their lifetime with no attention, what an exemption or a
//! hold keeps, and the weekly trend (docs/task-model.md). Without `--apply` it writes
//! nothing: no record, no claim-store repair, no commit.
use super::ReadCtx;
use crate::decay::lifetimes::Lifetimes;
use crate::decay::{report, select};
use crate::error::Result;
use crate::output::Output;
use std::path::Path;

pub(super) fn run(ctx: ReadCtx, cwd: &Path, lifetime: &[String]) -> Result<Output> {
    let lifetimes = Lifetimes::from_host(&ctx.host).with_overrides(lifetime)?;
    let now = crate::time::parse(&crate::time::now())?;
    let snapshot = select::Snapshot::capture(&ctx.registry, cwd, now)?;
    let scope = ctx.scope.prefixes();
    let selection = select::select(&snapshot, &scope, &lifetimes);
    Ok(Output::Decay(report::dry_run(
        &snapshot,
        &scope,
        lifetimes,
        selection,
        ctx.warnings,
    )))
}
