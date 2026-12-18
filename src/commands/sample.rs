//! `tasks sample`: draw flagged tasks first, then draw from the rest of the curable pool.
//!
//! The pool admits unclaimed ideas, todos and blocked tasks outside the age window.
//! A curation flag bypasses the age window. Deferrals, claims and pending decisions
//! still exclude a task. Each group is sampled uniformly without replacement.

use super::ReadCtx;
use crate::error::Result;
use crate::model::{Status, Task};
use crate::output::{DateColumn, ListOut, Output, SampleCounts, TaskSummary};

pub(super) const DEFAULT_AGE_DAYS: i64 = 7;

fn flagged(task: &Task) -> bool {
    task.tags.iter().any(|tag| tag == "needs-curation")
}

pub(super) struct Window {
    pub days: i64,
    cutoff: Option<time::OffsetDateTime>,
}

impl Window {
    pub(super) fn new(days: i64, now: time::OffsetDateTime) -> Self {
        // The CLI caps the day count. Zero disables age filtering even with clock skew.
        Self {
            days,
            cutoff: (days > 0).then(|| now - time::Duration::days(days)),
        }
    }

    pub(super) fn excludes_for_age(&self, task: &Task) -> Result<bool> {
        match self.cutoff {
            Some(cutoff) => Ok(crate::time::parse(&task.updated)? > cutoff && !flagged(task)),
            None => Ok(false),
        }
    }
}

fn draw(pool: &mut [&Task], take: usize, rng: &mut fastrand::Rng) {
    // Partial Fisher–Yates. The u64 generator keeps seeds portable across word sizes.
    for i in 0..take {
        let j = rng.u64(i as u64..pool.len() as u64) as usize;
        pool.swap(i, j);
    }
}

pub fn sample(
    mut ctx: ReadCtx,
    limit: usize,
    older_than: i64,
    seed: Option<u64>,
) -> Result<Output> {
    let (all, claims) = ctx.scan_with_claims()?;
    let now = crate::time::parse(&crate::time::now())?;
    let window = Window::new(older_than, now);

    let mut pool: Vec<&Task> = Vec::new();
    for task in &all {
        if !matches!(task.status, Status::Idea | Status::Todo | Status::Blocked) {
            continue;
        }
        if crate::defer::is_deferred(task, now) {
            continue;
        }
        if window.excludes_for_age(task)? {
            continue;
        }
        if let Some(claim) = claims.held(&task.id) {
            ctx.warnings
                .push(super::select::claim_omission(&task.id, claim));
            continue;
        }
        let held_decisions = crate::decisions::holds_curate(task);
        if !held_decisions.is_empty() {
            for (_, data) in held_decisions {
                let first_line = data.text.lines().next().unwrap_or("");
                ctx.warnings.push(format!(
                    "{} pending: [{}] {first_line}",
                    task.id,
                    data.kind.as_str()
                ));
            }
            continue;
        }
        if let Some(proposal) = crate::proposal::pending(task) {
            ctx.warnings
                .push(format!("{} pending: {proposal}", task.id));
            continue;
        }
        pool.push(task);
    }
    // Scan order depends on the filesystem; a seed must not.
    pool.sort_by_key(|&task| (!flagged(task), &task.id));
    let flagged_count = pool.partition_point(|task| flagged(task));
    let pool_size = pool.len();
    if pool_size < limit {
        let window = if older_than == 0 {
            "any age".to_string()
        } else if flagged_count == 0 {
            format!("not updated in {older_than} days")
        } else {
            format!("not updated in {older_than} days or flagged needs-curation")
        };
        ctx.warnings.push(format!(
            "asked for {limit}; the pool holds {pool_size} (open, unclaimed, not pending, {window})"
        ));
    }

    let mut rng = match seed {
        Some(seed) => fastrand::Rng::with_seed(seed),
        None => fastrand::Rng::new(),
    };
    let take = limit.min(pool_size);
    let (priority, ordinary) = pool.split_at_mut(flagged_count);
    let priority_take = take.min(flagged_count);
    draw(priority, priority_take, &mut rng);
    draw(ordinary, take - priority_take, &mut rng);
    let drawn = &pool[..take];

    let deps = super::select::review_deps(&mut ctx, &all)?;
    let prefixes = ctx.scope.prefixes();
    let mut counts: std::collections::BTreeMap<_, _> = prefixes
        .iter()
        .map(|prefix| (prefix.clone(), SampleCounts::default()))
        .collect();
    for (index, task) in pool.iter().enumerate() {
        let prefix = ctx.registry.canonical_id(&task.id).prefix;
        let project = counts.entry(prefix).or_default();
        project.eligible += 1;
        if index < take {
            project.drawn += 1;
        }
    }
    let hierarchy = crate::hierarchy::view_of(&all, &prefixes, &ctx.registry);
    let colors = ctx.project_colors();
    let mut out = Output::List(ListOut {
        sample: Some(counts),
        tasks: drawn
            .iter()
            .map(|task| TaskSummary::of(task, &hierarchy, &deps, Some(&claims), &ctx.registry, now))
            .collect(),
        halts: vec![],
        warnings: ctx.warnings,
        date: DateColumn::Updated,
        sections: None,
    });
    let activity = crate::activity::ActivityIndex::of_scan(&all, &ctx.registry, now);
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}
