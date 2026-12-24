//! `tasks prime` command handler and elsewhere-claim resolution.

use super::ReadCtx;
use super::select::{
    force_hint, halt_rows, halt_snapshots, ready_tasks, recorded_review_deps, retain_allowed,
    retain_unheld, review_deps, vocabularies, warn_hidden,
};
use crate::error::Result;
use crate::filter::TaskFilter;
use crate::model::{Status, Task, TaskId};
use crate::needs::Without;
use crate::output::{
    Counts, DeferredSummary, Output, ParkedRow, PeriodicSummary, PrimeOut, TaskSummary,
};
use crate::query::{list_order, sort_ready};
use crate::repo::Project;
use crate::scope::Scope;
use time::OffsetDateTime;

/// A park this host recorded before its record closed, from another host or checkout:
/// the close came at or after the park, so no parked occurrence can be waiting. A recurring
/// record's next occurrence parked elsewhere still shows the previous, earlier completion.
fn closed_after_park(row: &ParkedRow) -> bool {
    let Some(park) = &row.park else {
        return false;
    };
    let closed = match row.status {
        Some(Status::Done) => row.completed.as_ref().or(row.updated.as_ref()),
        Some(Status::Dropped) => row.updated.as_ref(),
        _ => None,
    };
    match (
        closed.map(|at| crate::time::parse(at)),
        crate::time::parse(&park.at),
    ) {
        (Some(Ok(closed)), Ok(parked)) => closed >= parked,
        _ => false,
    }
}

/// The command that repeats a close, releasing whatever this host still records for it.
fn closing_hint(id: &str, status: Status) -> String {
    match status {
        Status::Dropped => format!("`tasks drop {id} \"<why>\"`"),
        _ => format!("`tasks done {id}`"),
    }
}

/// Distinct elsewhere checkouts with their scans, and each claimed task indexed into them.
type ClaimedElsewhere = (Vec<(Project, Vec<Task>)>, Vec<(usize, Task)>);

/// Live claims on tasks this scan does not hold: work started in a checkout whose branch
/// has not merged. Each is read from the claim's recorded worktree, with that checkout's
/// scan, as a store-only park is resolved (docs/ownership.md), so `doing` never drops a
/// live claim without a word. None is a `ready` or `next` candidate: `start` reads the
/// local file, so the warning names where to resume instead.
fn claimed_elsewhere(
    ctx: &mut ReadCtx,
    all: &[Task],
    claims: &crate::claims::ClaimSnapshot,
) -> ClaimedElsewhere {
    claimed_elsewhere_with(ctx, all, claims, super::parked::open_recorded)
}

fn claimed_elsewhere_with(
    ctx: &mut ReadCtx,
    all: &[Task],
    claims: &crate::claims::ClaimSnapshot,
    mut open_recorded: impl FnMut(
        &TaskId,
        &std::path::Path,
    ) -> Result<Option<(Project, Task, Vec<Task>)>>,
) -> ClaimedElsewhere {
    struct CachedCheckout {
        project: Project,
        scan: Vec<Task>,
        seen_worktrees: Vec<std::path::PathBuf>,
    }

    let mut scans: Vec<CachedCheckout> = Vec::new();
    let mut found: Vec<(usize, Task)> = Vec::new();
    for (key, (claim, liveness)) in claims.iter() {
        if liveness.is_stale() {
            continue;
        }
        let id = match TaskId::parse(key) {
            Ok(id) => ctx.registry.canonical_id(&id),
            Err(error) => {
                ctx.warnings.push(format!(
                    "claim entry {key:?} is not a task id ({error}); skipped"
                ));
                continue;
            }
        };
        if all.iter().any(|task| task.id == id) {
            continue;
        }
        let worktree = std::path::Path::new(&claim.worktree);
        if let Some(at) = scans.iter().position(|entry| {
            entry.project.prefix == id.prefix
                && entry.seen_worktrees.iter().any(|seen| seen == worktree)
        }) {
            if let Some(task) = scans[at].scan.iter().find(|task| task.id == id).cloned() {
                ctx.warnings.push(format!(
                    "{id} is claimed in {}; resume it from that checkout",
                    claim.worktree
                ));
                found.push((at, task));
            } else {
                ctx.warnings.push(format!(
                    "{id} is claimed in {}, which is unavailable",
                    claim.worktree
                ));
            }
            continue;
        }
        match open_recorded(&id, worktree) {
            Ok(Some((project, task, scan))) => {
                ctx.warnings.push(format!(
                    "{id} is claimed in {}; resume it from that checkout",
                    claim.worktree
                ));
                let record_seen = |seen: &mut Vec<std::path::PathBuf>| {
                    let wt = worktree.to_path_buf();
                    if !seen.contains(&wt) {
                        seen.push(wt);
                    }
                    if let Ok(canon) = worktree.canonicalize()
                        && !seen.contains(&canon)
                    {
                        seen.push(canon);
                    }
                };
                let at = match scans.iter().position(|existing| {
                    existing.project.prefix == project.prefix
                        && existing.project.records == project.records
                        && existing.project.resume_root() == project.resume_root()
                        && existing.project.root == project.root
                        && existing.scan.iter().any(|t| t.id == task.id)
                }) {
                    Some(existing) => {
                        record_seen(&mut scans[existing].seen_worktrees);
                        existing
                    }
                    None => {
                        let mut seen_worktrees = Vec::new();
                        record_seen(&mut seen_worktrees);
                        scans.push(CachedCheckout {
                            project,
                            scan,
                            seen_worktrees,
                        });
                        scans.len() - 1
                    }
                };
                found.push((at, task));
            }
            Ok(None) => ctx.warnings.push(format!(
                "{id} is claimed in {}, which is unavailable",
                claim.worktree
            )),
            Err(error) => ctx.warnings.push(format!(
                "{id} is claimed in {}, which is unavailable ({error})",
                claim.worktree
            )),
        }
    }
    (
        scans
            .into_iter()
            .map(|entry| (entry.project, entry.scan))
            .collect(),
        found,
    )
}

pub(crate) fn prime(
    mut ctx: ReadCtx,
    closed: bool,
    without: Vec<String>,
    full: Option<Vec<String>>,
    format: crate::output::Format,
    paint_tags: bool,
) -> Result<Output> {
    let cutoff = crate::complexity::cutoff(None)?;
    let without = Without::from_env(&without, &vocabularies(&ctx.scope))?;
    let (all, claims) = ctx.scan_with_claims()?;
    let now = crate::time::parse(&crate::time::now())?;
    let prefixes = ctx.scope.prefixes();
    let registry = ctx.registry.clone();
    let mut membership = (format == crate::output::Format::Pretty)
        .then(|| crate::membership::Membership::new(&registry, &prefixes, &all));
    let hierarchy = match &membership {
        Some(membership) => membership.hierarchy_view(&all, &prefixes),
        None => crate::hierarchy::view_of(&all, &prefixes, &registry),
    };
    let deps = review_deps(&mut ctx, &all)?;
    for task in &all {
        if task.status.is_open() && task.tags.iter().any(|tag| tag == "merge-hold") {
            ctx.warnings.push(format!(
                "merge-hold {}: {} (check before landing on main)",
                task.id, task.title
            ));
        }
    }
    let upcoming: Vec<OffsetDateTime> = all
        .iter()
        .filter_map(crate::periodic::due)
        .filter(|due| *due > now)
        .collect();
    let next = upcoming.iter().min().copied();
    let periodic = PeriodicSummary {
        scheduled: upcoming.len(),
        next_due: next.map(crate::time::format),
        in_days: next.map(|due| crate::periodic::days_until(due, now)),
    };
    let waiting: Vec<crate::defer::Defer> = all
        .iter()
        .filter(|task| task.status != Status::Shelved && crate::defer::is_deferred(task, now))
        .filter_map(|task| task.defer)
        .collect();
    let next = waiting.iter().min().copied();
    let deferred = DeferredSummary {
        waiting: waiting.len(),
        next: next.map(|defer| defer.to_string()),
        in_days: next.map(|defer| crate::defer::days_until(defer.date(), now)),
        due: all
            .iter()
            .filter(|task| task.status != Status::Shelved && crate::defer::is_due(task, now))
            .count(),
    };
    let counts = Counts::of(&all);
    let mut wait = crate::park_wait::WaitEvaluator::new();
    wait.seed_scan(&ctx.registry, ctx.scope.projects(), &all);
    let (left, parked): (Vec<ParkedRow>, Vec<ParkedRow>) =
        super::parked::rows(&mut ctx, &all, &hierarchy, &claims, now, &mut wait)?
            .into_iter()
            .partition(closed_after_park);
    for row in &left {
        let park = row.park.as_ref().expect("closed_after_park found a park");
        let status = row.status.expect("closed_after_park found a status");
        ctx.warnings.push(format!(
            "{} was {} after this host parked it from {}; {} clears the park",
            row.id,
            status.as_str(),
            park.worktree,
            closing_hint(&row.id, status)
        ));
    }
    let snapshots = halt_snapshots(&mut ctx, &all);
    let mut ready = ready_tasks(
        &mut ctx,
        &all,
        &hierarchy,
        &deps,
        &claims,
        &snapshots,
        &TaskFilter::default(),
        now,
        Some(&mut wait),
    )?
    .tasks;
    let halts = halt_rows(&snapshots, &all);
    let hidden = retain_allowed(&mut ready, &snapshots);
    warn_hidden(&mut ctx, hidden);
    if !without.is_empty() {
        let hidden = without.retain(&mut ready, &vocabularies(&ctx.scope));
        ctx.warnings.extend(without.warning(hidden));
    }
    let mut doing: Vec<(Option<usize>, Task)> = all
        .iter()
        .filter(|task| task.status == Status::Doing || claims.held(&task.id).is_some())
        .map(|task| (None, task.clone()))
        .collect();
    let (elsewhere_scans, elsewhere_rows) = claimed_elsewhere(&mut ctx, &all, &claims);
    doing.extend(
        elsewhere_rows
            .into_iter()
            .map(|(at, task)| (Some(at), task)),
    );
    // Each distinct checkout read from claims is judged once with its own scan and cache.
    let elsewhere_deps: Vec<_> = elsewhere_scans
        .iter()
        .map(|(project, scan)| recorded_review_deps(&mut ctx, project, scan))
        .collect::<Result<_>>()?;
    let elsewhere_activities: Vec<_> = elsewhere_scans
        .iter()
        .map(|(_, scan)| {
            let mut activity = crate::activity::ActivityIndex::default();
            activity.extend_scan(scan, &registry, now);
            activity
        })
        .collect();
    let mut elsewhere_memberships: Vec<Option<crate::membership::Membership<'_>>> = elsewhere_scans
        .iter()
        .map(|(project, scan)| {
            (format == crate::output::Format::Pretty).then(|| {
                crate::membership::Membership::new(
                    &registry,
                    std::slice::from_ref(&project.prefix),
                    scan,
                )
            })
        })
        .collect();
    let mut elsewhere_views = Vec::with_capacity(elsewhere_scans.len());
    for ((project, scan), membership) in elsewhere_scans.iter().zip(&elsewhere_memberships) {
        let opened = std::slice::from_ref(&project.prefix);
        let view = match membership {
            Some(membership) => membership.hierarchy_view(scan, opened),
            None => crate::hierarchy::view_of(scan, opened, &registry),
        };
        elsewhere_views.push(view);
    }
    doing.sort_by(|(_, a), (_, b)| list_order(a, b));
    let mut roadmap = crate::hierarchy::forest(
        &all,
        &hierarchy,
        &deps,
        None,
        false,
        crate::hierarchy::Shelved::Hidden,
        Some(&claims),
        &ctx.registry,
        now,
    );
    // JSON has no display membership cache. Create its closeout cache only
    // when a candidate survives the local screen. Pretty reuses its own.
    let mut json_closeout = None;
    let mut closeout = Vec::new();
    let mut held = Vec::new();
    for task in &all {
        let canonical = registry.canonical_id(&task.id);
        if !matches!(task.status, Status::Todo | Status::Doing | Status::Blocked)
            || (task.pieces.is_empty() && hierarchy.child_count(&canonical) == 0)
            || hierarchy.has_effective_open_descendant(&canonical)
        {
            continue;
        }
        let cache = membership.as_mut().unwrap_or_else(|| {
            json_closeout.get_or_insert_with(|| {
                crate::membership::Membership::new(&registry, &prefixes, &all)
            })
        });
        match cache.closeout(task) {
            Ok(evidence) => {
                if evidence.offer(&canonical, &mut held) {
                    closeout.push(task.clone());
                }
            }
            Err(error @ crate::error::Error::GoalMembershipCycle(..)) => {
                held.push(error.to_string())
            }
            Err(error) => return Err(error),
        }
    }
    sort_ready(&mut closeout);
    if let Some(cutoff) = cutoff {
        let mut hidden = crate::complexity::apply(&mut ready, cutoff, &claims);
        let from_closeout = crate::complexity::apply(&mut closeout, cutoff, &claims);
        hidden.above += from_closeout.above;
        hidden.unassessed += from_closeout.unassessed;
        ctx.warnings
            .extend(crate::complexity::warnings(cutoff, &hidden));
    }
    retain_unheld(&mut ctx, &mut ready, now)?;
    ctx.warnings.extend(held);
    // The same builder as `tasks lanes`, under this session's cutoff and `--without`.
    let mut lanes = super::lanes::rows(
        &mut ctx,
        &all,
        &hierarchy,
        &deps,
        &claims,
        &snapshots,
        cutoff,
        &without,
        now,
        Some(&mut wait),
    )?;
    wait.emit_metrics_if_enabled("prime");
    let wide = matches!(ctx.scope, Scope::All { .. });
    for project in ctx.scope.projects() {
        if let Some(files) = project.uncommitted_task_files()?
            && !files.is_empty()
        {
            let message = format!("uncommitted task files: {}", files.join(", "));
            ctx.warnings.push(if wide {
                format!("{}: {message}", project.prefix)
            } else {
                message
            });
        }
    }
    for task in &all {
        if let Some(claim) = claims.held(&task.id)
            && matches!(task.status, Status::Todo | Status::Idea)
        {
            ctx.warnings.push(format!(
                "{} is claimed as doing in {} but this checkout's copy says {}; the two copies will conflict on merge",
                task.id,
                claim.worktree,
                task.status.as_str()
            ));
        }
    }
    for (id, claim, why) in claims.stale() {
        // A closed record refuses `start` unless it recurs, so its closing command is what
        // releases the claim.
        let closed = all
            .iter()
            .find(|task| task.id.to_string() == *id)
            .filter(|task| {
                task.status == Status::Dropped
                    || (task.status == Status::Done && task.every.is_none())
            });
        ctx.warnings.push(match closed {
            Some(task) => format!(
                "{id} has a stale claim from session {} ({why}); {} to release it",
                claim.session,
                closing_hint(id, task.status)
            ),
            None => format!(
                "{id} has a stale claim from session {} ({why}); {} to take it over",
                claim.session,
                force_hint(id, &snapshots)
            ),
        });
    }
    let mut ready_rows: Vec<TaskSummary> = ready
        .iter()
        .map(|task| TaskSummary::of(task, &hierarchy, &deps, Some(&claims), &registry, now))
        .collect();
    let mut doing_rows: Vec<TaskSummary> = Vec::with_capacity(doing.len());
    for (source, task) in &doing {
        let (view, row_deps) = source.map_or((&hierarchy, &deps), |at| {
            (&elsewhere_views[at], &elsewhere_deps[at])
        });
        let mut row = TaskSummary::of(task, view, row_deps, Some(&claims), &registry, now);
        if let Some(at) = *source {
            row.activity = elsewhere_activities[at].get(&task.id);
            if let Some(em) = elsewhere_memberships[at].as_mut() {
                row.goal_work = crate::output::GoalWork::of(task, row.child_count, em)?;
            }
        } else if let Some(membership) = membership.as_mut() {
            row.goal_work = crate::output::GoalWork::of(task, row.child_count, membership)?;
        }
        doing_rows.push(row);
    }
    let mut closeout_rows: Vec<TaskSummary> = closeout
        .iter()
        .map(|task| TaskSummary::of(task, &hierarchy, &deps, Some(&claims), &registry, now))
        .collect();

    if let Some(membership) = membership.as_mut() {
        for (task, row) in ready.iter().zip(ready_rows.iter_mut()) {
            row.goal_work = crate::output::GoalWork::of(task, row.child_count, membership)?;
        }
        for lane_row in &mut lanes {
            let parsed = TaskId::parse(&lane_row.lane.id).expect("lane summary id is valid");
            let canonical = registry.canonical_id(&parsed);
            let lane_task = hierarchy
                .get(&canonical)
                .expect("lane came from captured hierarchy");
            lane_row.lane.goal_work =
                crate::output::GoalWork::of(lane_task, lane_row.lane.child_count, membership)?;
        }
        super::tree::populate_tree_goal_work(&mut roadmap, &hierarchy, &registry, membership)?;
        for (task, row) in closeout.iter().zip(closeout_rows.iter_mut()) {
            row.goal_work = crate::output::GoalWork::of(task, row.child_count, membership)?;
        }
        for warning in membership.take_warnings() {
            if !ctx.warnings.contains(&warning) {
                ctx.warnings.push(warning);
            }
        }
    }
    for em in elsewhere_memberships.iter_mut().flatten() {
        for warning in em.take_warnings() {
            if !ctx.warnings.contains(&warning) {
                ctx.warnings.push(warning);
            }
        }
    }

    let colors = ctx.project_colors();
    let mut out = Output::Prime(Box::new(PrimeOut {
        summary: None,
        prefix: match &ctx.scope {
            Scope::Local(project) => Some(project.prefix.clone()),
            Scope::All { .. } => None,
        },
        group: ctx.scope.group().map(str::to_string),
        projects: ctx.scope.prefixes(),
        project_colors: colors.clone(),
        counts,
        periodic,
        deferred,
        recent: crate::recent::prime_rows(&all, &hierarchy, &registry, now),
        closed,
        ready: ready_rows,
        parked,
        lanes,
        doing: doing_rows,
        roadmap,
        closeout: closeout_rows,
        halts,
        warnings: ctx.warnings,
    }));
    out.paint_projects(&colors);
    out.paint_activity(&crate::activity::ActivityIndex::of_scan(
        &all,
        &ctx.registry,
        now,
    ));
    if let Some(full) = full
        && let Output::Prime(prime) = &mut out
    {
        crate::prime_summary::bound(prime, full)?;
    }
    if paint_tags {
        let overrides = doing
            .iter()
            .filter_map(|(source, task)| {
                source.map(|at| (task.id.to_string(), &elsewhere_scans[at].0.tags))
            })
            .collect();
        super::tags::paint_rows(&mut out, ctx.scope.projects(), &ctx.registry, &overrides)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn claimed_elsewhere_separates_shared_roots_and_reuses_symlinked_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let shared_code = dir.path().join("shared-code");
        std::fs::create_dir_all(&shared_code).unwrap();
        let shared_code = shared_code.canonicalize().unwrap();

        let make_detached = |name: &str| -> crate::repo::Project {
            let rec = dir.path().join(name);
            let _ = crate::repo::Project::init(&rec, "aa", None).unwrap();
            std::fs::write(
                rec.join(crate::repo::CONFIG_REL),
                format!(
                    "prefix = \"aa\"\n\n[checkout]\npath = \"{}\"\nkind = \"detached\"\n",
                    shared_code.display()
                ),
            )
            .unwrap();
            crate::repo::Project::open(&rec).unwrap()
        };

        let main_proj = make_detached("main-rec");
        let det_1 = make_detached("det-rec-1");
        let det_2 = make_detached("det-rec-2");
        assert_eq!(det_1.root, det_2.root);
        assert_ne!(det_1.records, det_2.records);

        let mut registry = crate::registry::Registry::default();
        registry.register("aa", &shared_code).unwrap();

        let t1 = crate::commands::add::blank(&det_1, "Det 1 task A".into(), Status::Doing, None)
            .unwrap();
        let t2 = crate::commands::add::blank(&det_1, "Det 1 task B".into(), Status::Doing, None)
            .unwrap();
        let t3 = crate::commands::add::blank(&det_2, "Det 2 task C".into(), Status::Doing, None)
            .unwrap();
        det_1.write_task(&registry, &t1).unwrap();
        det_1.write_task(&registry, &t2).unwrap();
        det_2.write_task(&registry, &t3).unwrap();

        let symlink_wt_1 = dir.path().join("symlink-det-1");
        std::os::unix::fs::symlink(&det_1.records, &symlink_wt_1).unwrap();

        let make_claim = |wt: &std::path::Path| {
            (
                crate::claims::Claim {
                    owner: "worker".into(),
                    session: "s1".into(),
                    root_session: None,
                    pid: None,
                    pid_start: None,
                    boot_id: None,
                    pid_view: None,
                    host: "h".into(),
                    worktree: wt.display().to_string(),
                    started: "2026-11-17T00:00:00Z".into(),
                    seen: "2026-11-17T00:00:00Z".into(),
                    holds: vec![],
                },
                crate::claims::Liveness::Live,
            )
        };

        // 1. Two claims via symlink_wt_1 + one claim in det_2 (which shares project.root with det_1):
        let mut by_id = BTreeMap::new();
        by_id.insert(t1.id.to_string(), make_claim(&symlink_wt_1));
        by_id.insert(t2.id.to_string(), make_claim(&symlink_wt_1));
        by_id.insert(t3.id.to_string(), make_claim(&det_2.records));
        let claims =
            crate::claims::ClaimSnapshot::from_parts(by_id, BTreeMap::new(), BTreeMap::new());

        let mut ctx = ReadCtx {
            host: std::sync::Arc::new(crate::config::HostConfig::default()),
            scope: Scope::Local(Box::new(main_proj.clone())),
            registry,
            warnings: vec![],
            shorthand: crate::shorthand::Shorthand::new(dir.path().to_path_buf()),
        };

        let mut open_calls = 0usize;
        let (scans, found) = claimed_elsewhere_with(&mut ctx, &[], &claims, |id, wt| {
            open_calls += 1;
            crate::commands::parked::open_recorded(id, wt)
        });

        assert_eq!(
            open_calls, 2,
            "second claim in symlink_wt_1 must reuse cached scan without re-running open_recorded"
        );
        assert_eq!(
            scans.len(),
            2,
            "distinct Kind::Detached records checkouts sharing project.root must keep separate scans"
        );
        assert_eq!(found.len(), 3);
        for (at, task) in &found {
            assert!(
                scans[*at].1.iter().any(|s| s.id == task.id),
                "paired scan must contain task {}",
                task.id
            );
        }

        // 2. Two Kind::Detached code worktrees sharing both project.root and project.records
        //    while differing in project.worktree (resume_root()):
        let code_wt_a = dir.path().join("code-wt-a");
        let code_wt_b = dir.path().join("code-wt-b");
        std::fs::create_dir_all(&code_wt_a).unwrap();
        std::fs::create_dir_all(&code_wt_b).unwrap();
        let mut by_id_wt = BTreeMap::new();
        by_id_wt.insert(t1.id.to_string(), make_claim(&code_wt_a));
        by_id_wt.insert(t2.id.to_string(), make_claim(&code_wt_b));
        let claims_wt =
            crate::claims::ClaimSnapshot::from_parts(by_id_wt, BTreeMap::new(), BTreeMap::new());
        let scan_1 = det_1.scan().unwrap();
        let (wt_scans, wt_found) = claimed_elsewhere_with(&mut ctx, &[], &claims_wt, |id, wt| {
            let mut proj = det_1.clone();
            proj.worktree = Some(wt.canonicalize().unwrap());
            let task = scan_1.iter().find(|t| t.id == *id).cloned().unwrap();
            Ok(Some((proj, task, scan_1.clone())))
        });
        assert_eq!(
            wt_scans.len(),
            2,
            "distinct code worktrees with different resume_root() must stay distinct for Resolver"
        );
        assert_ne!(wt_scans[0].0.resume_root(), wt_scans[1].0.resume_root());
        assert_eq!(wt_found.len(), 2);

        // 3. Deterministic ID order (early_id < mid_id < late_id):
        //    - early_id claimed via symlink_wt_1 (det_1, whose resume_root() == shared_code!)
        //    - mid_id claimed via canonical det_1.records (reuses det_1 without rescan)
        //    - late_id claimed at shared_code (resolves via git/registry to det_2, NOT det_1!)
        let mut t_early =
            crate::commands::add::blank(&det_1, "Early det_1".into(), Status::Doing, None).unwrap();
        t_early.id = TaskId::parse("aa-000001").unwrap();
        let mut t_mid =
            crate::commands::add::blank(&det_1, "Mid det_1".into(), Status::Doing, None).unwrap();
        t_mid.id = TaskId::parse("aa-000002").unwrap();
        let mut t_late =
            crate::commands::add::blank(&det_2, "Late det_2".into(), Status::Doing, None).unwrap();
        t_late.id = TaskId::parse("aa-fffffe").unwrap();
        det_1.write_task(&ctx.registry, &t_early).unwrap();
        det_1.write_task(&ctx.registry, &t_mid).unwrap();
        det_2.write_task(&ctx.registry, &t_late).unwrap();

        let det_2_scan = det_2.scan().unwrap();
        let mut by_id_order = BTreeMap::new();
        by_id_order.insert(t_early.id.to_string(), make_claim(&symlink_wt_1));
        by_id_order.insert(t_mid.id.to_string(), make_claim(&det_1.records));
        by_id_order.insert(t_late.id.to_string(), make_claim(&shared_code));
        let claims_order =
            crate::claims::ClaimSnapshot::from_parts(by_id_order, BTreeMap::new(), BTreeMap::new());
        ctx.warnings.clear();
        let mut order_opens = 0usize;
        let (ord_scans, ord_found) =
            claimed_elsewhere_with(&mut ctx, &[], &claims_order, |id, wt| {
                order_opens += 1;
                if wt == shared_code {
                    let task = det_2_scan.iter().find(|t| t.id == *id).cloned().unwrap();
                    Ok(Some((det_2.clone(), task, det_2_scan.clone())))
                } else {
                    crate::commands::parked::open_recorded(id, wt)
                }
            });
        assert_eq!(
            order_opens, 2,
            "canonical det_1.records must reuse symlink_wt_1 scan while shared_code opens det_2"
        );
        assert_eq!(
            ord_scans.len(),
            2,
            "shared_code claim must not falsely match det_1's resume_root()"
        );
        assert_eq!(
            ord_found.len(),
            3,
            "late_id at shared_code must not be dropped as unavailable; warnings: {:?}",
            ctx.warnings
        );

        // 4. Post-open structural guard: if a second symlink opens the same checkout after a
        //    concurrent write added a new task absent from the first captured scan, it keeps a
        //    scan containing that task rather than pairing it with the stale scan.
        let symlink_wt_1b = dir.path().join("symlink-det-1b");
        std::os::unix::fs::symlink(&det_1.records, &symlink_wt_1b).unwrap();
        let mut t_added =
            crate::commands::add::blank(&det_1, "Concurrent task".into(), Status::Doing, None)
                .unwrap();
        t_added.id = TaskId::parse("aa-ffffff").unwrap();
        let stale_scan = det_1.scan().unwrap();
        let mut fresh_scan = stale_scan.clone();
        fresh_scan.push(t_added.clone());
        let mut by_id_race = BTreeMap::new();
        by_id_race.insert(t_early.id.to_string(), make_claim(&symlink_wt_1));
        by_id_race.insert(t_added.id.to_string(), make_claim(&symlink_wt_1b));
        let claims_race =
            crate::claims::ClaimSnapshot::from_parts(by_id_race, BTreeMap::new(), BTreeMap::new());
        let (race_scans, race_found) =
            claimed_elsewhere_with(&mut ctx, &[], &claims_race, |id, wt| {
                if wt == symlink_wt_1 {
                    Ok(Some((det_1.clone(), t_early.clone(), stale_scan.clone())))
                } else {
                    assert_eq!(*id, t_added.id);
                    Ok(Some((det_1.clone(), t_added.clone(), fresh_scan.clone())))
                }
            });
        assert_eq!(race_scans.len(), 2);
        for (at, task) in &race_found {
            assert!(race_scans[*at].1.iter().any(|s| s.id == task.id));
        }
    }
}
