//! `tasks quiet`: work parked waiting for the conditions its run declares, filtered by
//! them (records docs/specs/2026-12-06-park-run-conditions-design.md §7.1).

use super::ReadCtx;
use super::parked::{Prefer, rows_preferring};
use crate::claims::Reason;
use crate::conditions::{RequireFilter, parse_require_filter};
use crate::error::Result;
use crate::output::{Output, ParkInfo, ParkedRow, QuietOut};
use crate::pin::ValidityStatus;

/// Which parks `quiet` lists beyond the base set: every filter given must hold.
pub struct QuietFilters {
    overnight: bool,
    require: RequireFilter,
    host: Option<String>,
    validity: ValidityView,
}

/// What `--stale` and `--valid-only` select by the pin roll-up; clap keeps them apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ValidityView {
    All,
    StaleOnly,
    ValidOnly,
}

impl QuietFilters {
    pub fn parse(
        overnight: bool,
        require: &[String],
        host: Option<String>,
        stale: bool,
        valid_only: bool,
    ) -> Result<QuietFilters> {
        let validity = match (stale, valid_only) {
            (true, _) => ValidityView::StaleOnly,
            (_, true) => ValidityView::ValidOnly,
            _ => ValidityView::All,
        };
        Ok(QuietFilters {
            overnight,
            require: parse_require_filter(require)?,
            host,
            validity,
        })
    }

    /// Whether `park` passes, judged on `current_host`. A park with no declared
    /// conditions meets no condition filter.
    fn admits(&self, park: &ParkInfo, current_host: &str) -> bool {
        let stale = park
            .validity
            .as_ref()
            .is_some_and(|validity| validity.status == ValidityStatus::Invalidated);
        match self.validity {
            ValidityView::All => {}
            ValidityView::StaleOnly if stale => {}
            ValidityView::ValidOnly if !stale => {}
            ValidityView::StaleOnly | ValidityView::ValidOnly => return false,
        }
        if self.overnight && stale {
            return false;
        }
        let Some(conditions) = &park.conditions else {
            return !self.filters_conditions();
        };
        (!self.overnight || conditions.is_overnight_eligible(&park.host, current_host))
            && self
                .host
                .as_deref()
                .is_none_or(|host| conditions.matches_host(&park.host, host))
            && conditions.matches_filter(&self.require)
    }

    /// Whether any filter reads a park's declared conditions.
    fn filters_conditions(&self) -> bool {
        self.overnight || self.host.is_some() || !self.require.is_empty()
    }
}

pub fn run(mut ctx: ReadCtx, limit: Option<usize>, filters: QuietFilters) -> Result<Output> {
    let (all, claims) = ctx.scan_with_claims()?;
    let now = crate::time::parse(&crate::time::now())?;
    let mut wait = crate::park_wait::WaitEvaluator::new();
    wait.seed_scan(&ctx.registry, ctx.scope.projects(), &all);
    let rows = rows_preferring(
        &mut ctx,
        &all,
        &claims,
        now,
        Prefer::Recorded,
        Some(Reason::Quiet),
        &mut wait,
    )?;
    let current_host = crate::claims::hostname();
    let mut tasks: Vec<ParkedRow> = rows
        .into_iter()
        .filter(|row| {
            row.park
                .as_ref()
                .is_some_and(|park| park.reason == Some(Reason::Quiet))
        })
        .filter(|row| row.status.is_none_or(|status| status.is_open()))
        .filter(|row| !row.deferred.as_ref().is_some_and(|deferred| !deferred.due))
        .filter(|row| {
            row.park
                .as_ref()
                .is_some_and(|park| filters.admits(park, &current_host))
        })
        .collect();
    tasks.sort_by(|a, b| {
        let priority = |row: &ParkedRow| row.priority.unwrap_or(u8::MAX);
        let at = |row: &ParkedRow| {
            row.park
                .as_ref()
                .map(|park| park.at.clone())
                .unwrap_or_default()
        };
        priority(a)
            .cmp(&priority(b))
            .then_with(|| at(a).cmp(&at(b)))
            .then_with(|| a.id.cmp(&b.id))
    });
    if let Some(limit) = limit {
        tasks.truncate(limit);
    }
    let colors = ctx.project_colors();
    let mut out = Output::Quiet(QuietOut {
        tasks,
        warnings: ctx.warnings,
    });
    let activity = crate::activity::ActivityIndex::of_scan(&all, &ctx.registry, now);
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}
