//! Read recent activity from the same project scopes as the other task listings.
use super::ReadCtx;
use crate::error::Result;
use crate::output::{Format, Output, RecentOut};

pub(super) fn run(mut ctx: ReadCtx, days: i64, limit: usize, format: Format) -> Result<Output> {
    let tasks = ctx.scan_mixed()?;
    let now = crate::time::parse(&crate::time::now())?;
    let rows = crate::recent::rows(&tasks, now, days, limit);
    Ok(Output::Recent(RecentOut {
        tasks: rows,
        colors: ctx.project_colors(),
        activity: (format == Format::Pretty)
            .then(|| crate::activity::ActivityIndex::of_scan(&tasks, &ctx.registry, now)),
        warnings: ctx.warnings,
    }))
}
