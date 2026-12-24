//! `tasks sample`: draw flagged tasks first, then draw from the rest of the curable pool.
//!
//! The pool admits unclaimed ideas, todos and blocked tasks outside the age window.
//! A curation flag bypasses the age window. Deferrals, claims and pending decisions
//! still exclude a task. Each group is sampled without replacement, weighted by whole
//! days since `updated` with a floor of 1 day so tasks at the window edge or
//! future-dated under `--older-than 0d` keep a nonzero chance.

use super::ReadCtx;
use crate::error::Result;
use crate::model::{Status, Task};
use crate::output::{DateColumn, ListOut, Output, SampleCounts, TaskSummary};

pub(super) const DEFAULT_AGE_DAYS: i64 = 7;

const FLOOR_WEIGHT: u64 = 1;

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

/// Whole days since `updated`, clamped to `FLOOR_WEIGHT` so window-edge,
/// same-day and future-dated records keep a nonzero draw weight.
fn weight(updated: &str, now: time::OffsetDateTime) -> Result<u64> {
    let updated = crate::time::parse(updated)?;
    let days = (now - updated).whole_days();
    Ok(u64::try_from(days).unwrap_or(0).max(FLOOR_WEIGHT))
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Weighted partial Fisher–Yates without replacement.
///
/// Each item's weight must be at least 1. Scaling a group's weights by their GCD keeps
/// every draw probability identical while making the seeded sequence scale-invariant
/// (equal-weight pools use the exact same `rng.u64` bounds on every calendar day).
fn draw<T>(pool: &mut [(T, u64)], take: usize, rng: &mut fastrand::Rng) {
    assert!(take <= pool.len(), "cannot draw more items than pool holds");
    if take == 0 {
        return;
    }
    assert!(
        pool.iter().all(|&(_, w)| w >= FLOOR_WEIGHT),
        "sample weights must be positive"
    );
    let divisor = pool.iter().fold(0u64, |acc, &(_, w)| gcd(acc, w));
    for (_, w) in pool.iter_mut() {
        *w /= divisor;
    }
    let mut remaining = pool
        .iter()
        .try_fold(0u64, |acc, &(_, w)| acc.checked_add(w))
        .expect("total sample weight fits in u64");
    // The u64 generator keeps seeds portable across word sizes.
    for i in 0..take {
        let mut roll = rng.u64(0..remaining);
        let offset = pool[i..]
            .iter()
            .position(|&(_, w)| {
                if roll < w {
                    true
                } else {
                    roll -= w;
                    false
                }
            })
            .expect("roll < remaining");
        let chosen = i + offset;
        remaining -= pool[chosen].1;
        pool.swap(i, chosen);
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

    let mut pool: Vec<(&Task, u64)> = Vec::new();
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
        pool.push((task, weight(&task.updated, now)?));
    }
    // Scan order depends on the filesystem; a seed must not.
    pool.sort_by_key(|&(task, _)| (!flagged(task), &task.id));
    let flagged_count = pool.partition_point(|&(task, _)| flagged(task));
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
    for (index, &(task, _)) in pool.iter().enumerate() {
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
        top_projects: None,
        focus: None,
        sample: Some(counts),
        tasks: drawn
            .iter()
            .map(|&(task, _)| {
                TaskSummary::of(task, &hierarchy, &deps, Some(&claims), &ctx.registry, now)
            })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weight_uses_whole_days_since_updated_with_floor_one() {
        let now = crate::time::parse("2026-12-19T12:00:00Z").unwrap();
        assert_eq!(weight("2999-01-01T00:00:00Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-20T12:00:00Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-19T12:00:00Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-18T12:00:01Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-18T12:00:00Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-17T12:00:01Z", now).unwrap(), 1);
        assert_eq!(weight("2026-12-17T12:00:00Z", now).unwrap(), 2);
        assert_eq!(weight("2026-12-12T12:00:00Z", now).unwrap(), 7);
        assert_eq!(weight("2026-11-14T12:00:00Z", now).unwrap(), 35);
        assert!(weight("0001-01-01T00:00:00Z", now).unwrap() > 700_000);
        assert!(weight("not-a-timestamp", now).is_err());
    }

    #[test]
    fn draw_is_weighted_without_replacement_prefix_stable_and_scale_invariant() {
        let base = vec![("a", 1u64), ("b", 2), ("c", 5), ("d", 20)];
        let scaled: Vec<_> = base.iter().map(|&(k, w)| (k, w * 352)).collect();

        let mut p3 = base.clone();
        draw(&mut p3, 3, &mut fastrand::Rng::with_seed(7));
        let mut p1 = base.clone();
        draw(&mut p1, 1, &mut fastrand::Rng::with_seed(7));
        let mut s3 = scaled.clone();
        draw(&mut s3, 3, &mut fastrand::Rng::with_seed(7));

        let ids_p3: Vec<_> = p3[..3].iter().map(|&(k, _)| k).collect();
        let ids_s3: Vec<_> = s3[..3].iter().map(|&(k, _)| k).collect();
        assert_eq!(p1[0].0, ids_p3[0], "smaller take must be a prefix");
        assert_eq!(
            ids_p3, ids_s3,
            "scaling all weights must preserve seeded draw"
        );
        let mut unique = ids_p3.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 3, "draws must be without replacement");

        // Empirical frequency check: weights [1, 9] over 1000 seeds -> heavy drawn ~900 times.
        let mut heavy = 0usize;
        for seed in 1..=1000u64 {
            let mut items = vec![("light", 1u64), ("heavy", 9)];
            draw(&mut items, 1, &mut fastrand::Rng::with_seed(seed));
            if items[0].0 == "heavy" {
                heavy += 1;
            }
        }
        assert!(
            (850..=950).contains(&heavy),
            "expected ~900/1000 draws for 9:1 weight ratio, got {heavy}"
        );
    }

    #[test]
    fn draw_handles_empty_zero_and_full_pool_bounds() {
        let mut empty: Vec<(&str, u64)> = vec![];
        draw(&mut empty, 0, &mut fastrand::Rng::with_seed(1));
        assert!(empty.is_empty());

        let mut items = vec![("a", 10u64), ("b", 20)];
        draw(&mut items, 0, &mut fastrand::Rng::with_seed(1));
        assert_eq!(items, vec![("a", 10), ("b", 20)]);

        let mut single = vec![("only", 42u64)];
        draw(&mut single, 1, &mut fastrand::Rng::with_seed(1));
        assert_eq!(single[0].0, "only");

        let mut all = vec![("a", 1u64), ("b", 5), ("c", 25)];
        draw(&mut all, 3, &mut fastrand::Rng::with_seed(9));
        let mut got: Vec<_> = all.iter().map(|&(k, _)| k).collect();
        got.sort_unstable();
        assert_eq!(got, vec!["a", "b", "c"]);
    }

    #[test]
    #[should_panic(expected = "sample weights must be positive")]
    fn draw_rejects_zero_weight() {
        let mut items = vec![("a", 0u64), ("b", 5)];
        draw(&mut items, 1, &mut fastrand::Rng::with_seed(1));
    }

    #[test]
    #[should_panic(expected = "cannot draw more items than pool holds")]
    fn draw_rejects_take_exceeding_pool() {
        let mut items = vec![("a", 5u64)];
        draw(&mut items, 2, &mut fastrand::Rng::with_seed(1));
    }
}
