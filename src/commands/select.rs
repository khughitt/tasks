//! Shared read-command selection, dependency, halt, hold, and park-validity helpers.

use super::ReadCtx;
use crate::activity::{Scan, focus};
use crate::claims::{ClaimSnapshot, Liveness, WaitingOn};
use crate::dependency::Verdict;
use crate::error::Result;
use crate::filter::{Fields, TaskFilter, TextQuery};
use crate::halt::{self, HaltSnapshot};
use crate::membership::Membership;
use crate::model::{Status, Task, TaskId};
use crate::needs::{Vocabularies, Without};
use crate::output::{HaltRow, RankEvidence, TaskSummary};
use crate::pin::{ParkValidity, ValidityStatus};
use crate::query::{
    Picked, Readiness, SortKey, is_candidate, list_sort_order, paused_omissions, periodic_order,
    readiness, ready_rank, sort_ready,
};
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::Scope;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use time::OffsetDateTime;

/// The captured scan answers first, then the read scope.
pub(super) fn scan_lookup(ctx: &ReadCtx, all: &[Task], id: &TaskId) -> Result<Option<Task>> {
    match all.iter().find(|task| task.id == *id) {
        Some(task) => Ok(Some(task.clone())),
        None => match ctx.resolve_task(id) {
            Ok(task) => Ok(task),
            Err(crate::error::Error::UnsupportedRecordVersion { .. }) => Ok(None),
            Err(error) => Err(error),
        },
    }
}

pub(super) fn resolve_dependency(ctx: &ReadCtx, all: &[Task], id: &TaskId) -> Result<Option<Task>> {
    crate::dependency::resolve(&ctx.registry, id, |id| scan_lookup(ctx, all, id))
}

/// `Some(true)` satisfied, `Some(false)` open, `None` unresolved: the known-closed map the
/// pickers consult.
pub(super) fn known_closed(ctx: &ReadCtx, all: &[Task], id: &TaskId) -> Result<Option<bool>> {
    Ok(
        match crate::dependency::verdict(resolve_dependency(ctx, all, id)?.as_ref()) {
            Verdict::Satisfied => Some(true),
            Verdict::Open => Some(false),
            Verdict::Unresolved => None,
        },
    )
}

/// Whether the dependency positively satisfies; open and unresolved both hold.
pub(super) fn satisfied(ctx: &ReadCtx, all: &[Task], id: &TaskId) -> Result<bool> {
    Ok(
        crate::dependency::verdict(resolve_dependency(ctx, all, id)?.as_ref())
            == Verdict::Satisfied,
    )
}

/// The dependency view for rows of `scan` (docs/user-guide.md): one per scan, never
/// shared, so each row is judged against the copies its own checkout holds.
pub(super) fn review_deps(ctx: &mut ReadCtx, scan: &[Task]) -> Result<crate::review::Deps> {
    let deps = crate::review::Deps::of_scan(scan, |id| resolve_dependency(ctx, scan, id))?;
    for warning in deps.warnings(scan) {
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    Ok(deps)
}

/// The supplying checkout owns missing local IDs, just as it owns records in its scan.
pub(super) fn recorded_review_deps(
    ctx: &mut ReadCtx,
    project: &Project,
    scan: &[Task],
) -> Result<crate::review::Deps> {
    let resolver = crate::resolve::Resolver::new(project, &ctx.registry, &ctx.host);
    let deps = crate::review::Deps::of_scan(scan, |id| {
        crate::dependency::resolve(&ctx.registry, id, |id| {
            match scan.iter().find(|task| task.id == *id) {
                Some(task) => Ok(Some(task.clone())),
                None => match resolver.resolve_canonical_task(id) {
                    Ok(task) => Ok(task),
                    Err(crate::error::Error::UnsupportedRecordVersion { .. }) => Ok(None),
                    Err(error) => Err(error),
                },
            }
        })
    })?;
    for warning in deps.warnings(scan) {
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    Ok(deps)
}

pub(super) enum SelectionOrder<'a, 'r> {
    List(SortKey),
    Periodic,
    Deferred,
    Tree,
    Focus(&'a mut Membership<'r>),
}

pub(super) struct SelectedRow<'a> {
    pub(super) task: &'a Task,
    pub(super) deps: &'a crate::review::Deps,
    pub(super) evidence: Option<RankEvidence>,
}

impl SelectedRow<'_> {
    /// The row as listed, with its score. The caller adds what only it knows: actions,
    /// goal work and colours.
    pub(super) fn summary(
        &self,
        hierarchy: &crate::hierarchy::HierarchyView<'_>,
        claims: Option<&ClaimSnapshot>,
        registry: &Registry,
        now: OffsetDateTime,
    ) -> TaskSummary {
        let mut summary = TaskSummary::of(self.task, hierarchy, self.deps, claims, registry, now);
        summary.evidence = self.evidence.clone();
        summary
    }
}

/// The exact `--plan` and `--ref` tests, read from the record's own links.
pub(super) struct LinkFilter {
    pub(super) plan: Option<String>,
    pub(super) reference: Option<String>,
}

impl LinkFilter {
    pub(super) fn matches(&self, task: &Task) -> bool {
        self.plan
            .as_deref()
            .is_none_or(|plan| task.plan.as_deref() == Some(plan))
            && self
                .reference
                .as_deref()
                .is_none_or(|wanted| task.refs.iter().any(|entry| entry.reference == wanted))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.plan.is_none() && self.reference.is_none()
    }
}

pub(super) struct SelectionFields<'s, 'records> {
    pub(super) hierarchy: &'s crate::hierarchy::HierarchyView<'records>,
    pub(super) deps: &'s crate::review::Deps,
    pub(super) claims: &'s ClaimSnapshot,
    pub(super) registry: &'s Registry,
    pub(super) now: OffsetDateTime,
}

impl SelectionFields<'_, '_> {
    pub(super) fn matches(&self, task: &Task, filter: &TaskFilter) -> bool {
        filter.matches(&Fields::of_task(
            task,
            self.hierarchy,
            self.deps,
            self.claims,
            self.registry,
            self.now,
        ))
    }

    /// `matches`, narrowed by a literal phrase when there is one.
    pub(super) fn matches_text(
        &self,
        task: &Task,
        filter: &TaskFilter,
        text: Option<&TextQuery>,
    ) -> bool {
        self.matches(task, filter) && text.is_none_or(|query| query.matches(task))
    }
}

pub(super) fn select_tasks<'a>(
    scan: &SelectionFields<'a, '_>,
    pool: impl IntoIterator<Item = &'a Task>,
    filter: &TaskFilter,
    text: Option<&TextQuery>,
    mut on_match: impl FnMut(&Task) -> Result<()>,
) -> Result<Vec<SelectedRow<'a>>> {
    let mut selected = Vec::new();
    for task in pool {
        if scan.matches_text(task, filter, text) {
            on_match(task)?;
            selected.push(SelectedRow {
                task,
                deps: scan.deps,
                evidence: None,
            });
        }
    }
    Ok(selected)
}

/// Rank the complete matching pool before any project sections or parent links.
pub(super) fn rank_and_limit(
    rows: &mut Vec<SelectedRow<'_>>,
    order: SelectionOrder<'_, '_>,
    reverse: bool,
    limit: Option<usize>,
    activity: &Scan<'_>,
    registry: &Registry,
    now: OffsetDateTime,
) -> Result<Option<focus::Report>> {
    let matches = rows.len();
    let focused = matches!(order, SelectionOrder::Focus(_));
    match order {
        SelectionOrder::Focus(membership) => {
            let index = focus::Index::new(activity);
            let mut scored = Vec::with_capacity(rows.len());
            for row in rows.drain(..) {
                scored.push((index.score(row.task, membership)?, row));
            }
            scored.sort_by(|(a_score, a), (b_score, b)| {
                b_score
                    .score
                    .total_cmp(&a_score.score)
                    .then_with(|| a.task.priority.cmp(&b.task.priority))
                    .then_with(|| {
                        registry
                            .canonical_id(&a.task.id)
                            .cmp(&registry.canonical_id(&b.task.id))
                    })
            });
            rows.extend(scored.into_iter().map(|(score, row)| SelectedRow {
                evidence: Some(RankEvidence::Focus(score)),
                ..row
            }));
        }
        SelectionOrder::Tree => rows.sort_by(|a, b| projected_tree_order(a.task, b.task, registry)),
        SelectionOrder::List(key) => rows.sort_by(|a, b| list_sort_order(a.task, b.task, key)),
        SelectionOrder::Periodic => rows.sort_by(|a, b| periodic_order(a.task, b.task, now)),
        SelectionOrder::Deferred => rows.sort_by(|a, b| {
            a.task
                .defer
                .cmp(&b.task.defer)
                .then_with(|| a.task.id.cmp(&b.task.id))
        }),
    }
    if reverse {
        rows.reverse();
    }
    if let Some(limit) = limit {
        rows.truncate(limit);
    }
    Ok(focused.then(|| focus::Report::new(matches - rows.len())))
}

pub(super) fn projected_tree_order(a: &Task, b: &Task, registry: &Registry) -> std::cmp::Ordering {
    ready_rank(a, b).then_with(|| {
        registry
            .canonical_id(&a.id)
            .cmp(&registry.canonical_id(&b.id))
    })
}

/// Why a live claim keeps a task out of a read command's rows. `ready` appends the
/// takeover hint; `sample` does not, since a curator never starts a task.
pub(super) fn claim_omission(id: &TaskId, claim: &crate::claims::Claim) -> String {
    format!(
        "{id} omitted: claimed by session {} in {}",
        claim.session, claim.worktree
    )
}

pub(super) fn force_hint(id: &str, snapshots: &HashMap<String, HaltSnapshot>) -> String {
    let reason = if TaskId::parse(id)
        .ok()
        .and_then(|task| snapshots.get(&task.prefix))
        .is_some_and(|snapshot| !snapshot.halts().is_empty())
    {
        " --reason \"...\""
    } else {
        ""
    };
    format!("`tasks start --force {id}{reason}`")
}

pub(super) fn resumable_lifecycle(task: &Task) -> bool {
    task.status.is_open() && !matches!(task.status, Status::Blocked | Status::Shelved)
}

/// The pin check of `id`'s park when a pin no longer holds: a picker leaves such a task
/// out, as `start` refuses it. A pin that cannot be checked is not a reason to.
pub(super) fn invalidated_park<'a>(
    claims: &'a ClaimSnapshot,
    id: &TaskId,
) -> Option<&'a ParkValidity> {
    claims
        .park_validity(id)
        .filter(|validity| validity.status == ValidityStatus::Invalidated)
}

/// Names a task a picker left out for its park's pins, once however many pickers ask.
pub(super) fn warn_invalidated(ctx: &mut ReadCtx, id: &TaskId, validity: &ParkValidity) {
    let warning = format!(
        "{id} omitted: park pin no longer holds ({}); see `tasks show {id}`",
        validity.describe_with(ValidityStatus::Invalidated)
    );
    if !ctx.warnings.contains(&warning) {
        ctx.warnings.push(warning);
    }
}

/// Ready tasks in ready order; pushes a warning per unreachable dependency. `deps` is
/// `all`'s dependency view (docs/user-guide.md).
#[allow(clippy::too_many_arguments)]
pub(crate) fn ready_tasks(
    ctx: &mut ReadCtx,
    all: &[Task],
    hierarchy: &crate::hierarchy::HierarchyView<'_>,
    deps: &crate::review::Deps,
    claims: &crate::claims::ClaimSnapshot,
    snapshots: &HashMap<String, HaltSnapshot>,
    filter: &TaskFilter,
    now: OffsetDateTime,
    mut wait: Option<&mut crate::park_wait::WaitEvaluator>,
) -> Result<Picked> {
    let mut local_wait: Option<crate::park_wait::WaitEvaluator> = None;
    let mut warnings = Vec::new();
    let mut closed: HashMap<TaskId, Option<bool>> = HashMap::new();
    let fields = SelectionFields {
        hierarchy,
        deps,
        claims,
        registry: &ctx.registry,
        now,
    };
    let selected: Vec<&Task> = all
        .iter()
        .filter(|task| is_candidate(task, now) && fields.matches(task, filter))
        .collect();
    for task in &selected {
        for dependency in &task.depends {
            if closed.contains_key(dependency) {
                continue;
            }
            closed.insert(dependency.clone(), known_closed(ctx, all, dependency)?);
        }
    }
    let lookup = |id: &TaskId| -> Option<bool> { closed.get(id).copied().flatten() };
    let mut ready = Vec::new();
    let mut deferred = Vec::new();
    for task in selected {
        for dependency in &task.depends {
            if lookup(dependency).is_none() {
                warnings.push(format!(
                    "{}: dependency {dependency} is unreachable",
                    task.id
                ));
            }
        }
        // A lane is a goal even before its first child exists.
        let canonical = ctx.registry.canonical_id(&task.id);
        let goal = crate::hierarchy::is_goal(task, hierarchy.child_count(&canonical) > 0);
        let readiness_state = readiness(task, goal, &lookup, now);
        if readiness_state == Readiness::Not {
            continue;
        }
        if let Some(park) = claims.park(&task.id)
            && park.waiting_on == WaitingOn::Agent
            && park.awaited_decision.is_some()
        {
            let eval: &mut crate::park_wait::WaitEvaluator = match wait.as_deref_mut() {
                Some(eval) => eval,
                None => local_wait.get_or_insert_with(|| {
                    let mut w = crate::park_wait::WaitEvaluator::new();
                    w.seed_scan(&ctx.registry, ctx.scope.projects(), all);
                    w
                }),
            };
            let authority = crate::park_wait::WaitEvaluator::authority_for(
                &ctx.registry,
                ctx.scope.projects(),
                &task.id.prefix,
            );
            if let Some(wd) = eval.decision_watch_holds(&ctx.registry, &authority, park) {
                if wd.state == crate::park_wait::ItemWaitState::Unknown {
                    let warning = crate::park_wait::decision_watch_unknown_warning(&task.id, &wd);
                    if !ctx.warnings.contains(&warning) && !warnings.contains(&warning) {
                        warnings.push(warning);
                    }
                }
                continue;
            }
        }
        match readiness_state {
            Readiness::Ready => ready.push(task.clone()),
            Readiness::Deferred => deferred.push(task.clone()),
            Readiness::Not => {}
        }
    }
    sort_ready(&mut ready);
    // Current contract (docs/user-guide.md): a paused lane keeps its subtree out of every picker. Its work
    // leaves here, before the claim and park checks that warn about what they drop, and
    // passes those same checks silently, so the paused count holds only work that would
    // otherwise be offered. A deferred task in a paused lane is in neither count.
    let (mut paused, mut ready): (Vec<Task>, Vec<Task>) = ready.into_iter().partition(|task| {
        hierarchy
            .paused_lane(&ctx.registry.canonical_id(&task.id))
            .is_some()
    });
    paused.retain(|task| {
        claims.held(&task.id).is_none()
            && !claims
                .park(&task.id)
                .is_some_and(|park| park.waiting_on == WaitingOn::User)
    });
    deferred.retain(|task| {
        hierarchy
            .paused_lane(&ctx.registry.canonical_id(&task.id))
            .is_none()
    });
    let mut me = None;
    ready.retain(|task| match claims.get(&task.id) {
        Some((claim, live)) if !live.is_stale() => {
            let release = match live {
                Liveness::Unverifiable(_) => {
                    let me = me.get_or_insert_with(|| {
                        crate::claims::resolve_identity(&ctx.host, &mut Vec::new())
                    });
                    super::release::hint_if_foreign(&task.id.to_string(), claim, me, &ctx.host)
                }
                _ => String::new(),
            };
            warnings.push(format!(
                "{} — {} to take it over{release}",
                claim_omission(&task.id, claim),
                force_hint(&task.id.to_string(), snapshots)
            ));
            false
        }
        _ => true,
    });
    ready.retain(|task| match claims.park(&task.id) {
        Some(park) if park.waiting_on == WaitingOn::User => {
            warnings.push(format!(
                "{} omitted: parked waiting on the user: {}",
                task.id, park.next_step
            ));
            false
        }
        _ => true,
    });
    ready.retain(|task| match invalidated_park(claims, &task.id) {
        Some(validity) => {
            warn_invalidated(ctx, &task.id, validity);
            false
        }
        None => true,
    });
    deferred.retain(|task| {
        claims.held(&task.id).is_none()
            && !claims
                .park(&task.id)
                .is_some_and(|park| park.waiting_on == WaitingOn::User)
    });
    ctx.warnings.extend(warnings);
    Ok(Picked {
        tasks: ready,
        deferred,
        paused,
    })
}

pub(super) fn halt_snapshots(ctx: &mut ReadCtx, all: &[Task]) -> HashMap<String, HaltSnapshot> {
    let mut snapshots = HashMap::new();
    for project in ctx.scope.projects() {
        let local: Vec<Task> = all
            .iter()
            .filter(|task| task.id.prefix == project.prefix)
            .cloned()
            .collect();
        match halt::snapshot(project, &ctx.registry, &local) {
            Ok(snapshot) => {
                snapshots.insert(project.prefix.clone(), snapshot);
            }
            Err(error) => ctx.warnings.push(format!(
                "{}: halt state unknown ({error}); start will check again",
                project.prefix
            )),
        }
    }
    // Only what the scope asked for: under --group a non-member's checkout is no gap.
    if let Scope::All { members, .. } = &ctx.scope {
        let scoped = ctx.scope.prefixes();
        for prefix in members {
            if !scoped.contains(prefix) {
                ctx.warnings.push(format!(
                    "{prefix}: halt state unknown (registered checkout unreachable)"
                ));
            }
        }
    }
    snapshots
}

pub(super) fn halt_rows(snapshots: &HashMap<String, HaltSnapshot>, all: &[Task]) -> Vec<HaltRow> {
    let mut rows: Vec<HaltRow> = snapshots
        .values()
        .flat_map(|snapshot| {
            snapshot.halts().iter().map(|halt| HaltRow {
                id: halt.id.to_string(),
                title: halt.title.clone(),
                owner: halt.owner.clone(),
                priority: halt.priority,
                present_locally: all.iter().any(|task| task.id == halt.id),
            })
        })
        .collect();
    rows.sort_by(|a, b| (a.priority, &a.id).cmp(&(b.priority, &b.id)));
    rows
}

pub(super) fn retain_allowed(
    tasks: &mut Vec<Task>,
    snapshots: &HashMap<String, HaltSnapshot>,
) -> usize {
    let before = tasks.len();
    tasks.retain(|task| {
        snapshots
            .get(&task.id.prefix)
            .is_none_or(|halt| halt.allows(task))
    });
    before - tasks.len()
}

pub(super) fn warn_hidden(ctx: &mut ReadCtx, hidden: usize) {
    if hidden > 0 {
        ctx.warnings
            .push(format!("{hidden} ready task(s) hidden by halt"));
    }
}

/// Current contract (docs/user-guide.md): one `<n> task(s) hidden by paused lane <id>` warning per lane,
/// counted before exclusive holds. The pickers already applied the dependency, defer,
/// claim, and park checks to `paused`; this applies the halt, `--without`, and cutoff
/// gates the caller applies to its own list, without their warnings, then counts each
/// task once under its lane.
pub(crate) fn warn_paused(
    ctx: &mut ReadCtx,
    hierarchy: &crate::hierarchy::HierarchyView<'_>,
    mut paused: Vec<Task>,
    snapshots: &HashMap<String, HaltSnapshot>,
    without: &Without,
    cutoff: Option<crate::model::Complexity>,
    claims: &crate::claims::ClaimSnapshot,
) {
    let _ = retain_allowed(&mut paused, snapshots);
    // Each task is hidden only where its own project declares the need.
    let _ = without.retain(&mut paused, &vocabularies(&ctx.scope));
    if let Some(cutoff) = cutoff {
        let _ = crate::complexity::apply(&mut paused, cutoff, claims);
    }
    let mut by_lane: BTreeMap<TaskId, BTreeSet<TaskId>> = BTreeMap::new();
    for task in &paused {
        let canonical = ctx.registry.canonical_id(&task.id);
        if let Some(lane) = hierarchy.paused_lane(&canonical) {
            by_lane
                .entry(lane.id.clone())
                .or_default()
                .insert(task.id.clone());
        }
    }
    ctx.warnings.extend(paused_omissions(&by_lane));
}

/// Current contract (docs/user-guide.md): drop tasks held back by another session's exclusive hold,
/// with one warning per need and holder; order is unchanged. Whether a hold is this
/// session's is the read views' rule, `read_holds`: with a resolved identity, as
/// `occupants` decides a claim (the identity, or else the claim's process proof); with
/// none, every hold counts as another session's, and a warning names the resolution error.
/// Callers run it after every other gate, the complexity cutoff included, so a task those
/// hide is never counted as waiting. A scope whose projects declare no exclusive need
/// reads no claim store and resolves no identity, so its output is exactly what it was
/// before holds existed.
pub(super) fn retain_unheld(
    ctx: &mut ReadCtx,
    tasks: &mut Vec<Task>,
    now: OffsetDateTime,
) -> Result<()> {
    let mut vocabularies = vocabularies(&ctx.scope);
    vocabularies.retain(|_, vocabulary| vocabulary.values().any(|need| need.exclusive));
    if vocabularies.is_empty() {
        return Ok(());
    }
    let (snapshot, warnings) = crate::holds::HoldSnapshot::load(&ctx.registry, now);
    ctx.warnings.extend(warnings);
    if snapshot.is_empty() {
        return Ok(());
    }
    let mine = view_holds(&snapshot, &mut ctx.warnings, &ctx.host)?;
    let mut held = crate::holds::HeldWarnings::default();
    tasks.retain(|task| {
        let Some(vocabulary) = vocabularies.get(task.id.prefix.as_str()) else {
            return true;
        };
        match crate::holds::held_back(&snapshot, vocabulary, task, &mine) {
            Some((need, holder)) => {
                held.add(&need, &holder);
                false
            }
            None => true,
        }
    });
    ctx.warnings.extend(held.into_warnings());
    Ok(())
}

/// The caller's own holds in `snapshot`, by the read views' rule (`read_holds`): the
/// session's identity is resolved here, and when that fails every hold counts as another
/// session's, with a warning naming the error.
pub(super) fn view_holds(
    snapshot: &crate::holds::HoldSnapshot,
    warnings: &mut Vec<String>,
    host: &crate::config::HostConfig,
) -> Result<crate::holds::Mine> {
    let me = crate::claims::resolve_identity(host, warnings);
    if let crate::claims::Resolution::Failed(error) = &me {
        warnings.push(format!(
            "session identity unresolved ({error}); every hold counts as another session's"
        ));
    }
    super::read_holds(snapshot, &me, host)
}

/// Every in-scope project's vocabulary, by prefix: the names `--without` may use, and
/// the vocabulary each task's needs are judged by (docs/task-model.md). It borrows the scope
/// alone, so a caller may hold it while pushing to `ctx.warnings`.
pub(super) fn vocabularies(scope: &Scope) -> Vocabularies<'_> {
    scope
        .projects()
        .iter()
        .map(|project| (project.prefix.as_str(), &project.needs))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_resolution_prefers_the_captured_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let project = crate::repo::Project::init(dir.path(), "sci", None).unwrap();
        let dependency =
            crate::commands::add::blank(&project, "Dependency".into(), Status::Todo, None).unwrap();
        std::fs::write(project.root.join(crate::repo::CONFIG_REL), "not toml = [").unwrap();
        let mut registry = crate::registry::Registry::default();
        registry.register("sci", &project.root).unwrap();
        registry.aliases.insert("old".into(), "sci".into());
        let ctx = ReadCtx {
            host: std::sync::Arc::new(crate::config::HostConfig::default()),
            scope: Scope::All {
                projects: vec![],
                members: vec![],
                group: None,
            },
            registry,
            warnings: vec![],
            shorthand: crate::shorthand::Shorthand::new(dir.path().to_path_buf()),
        };

        assert_eq!(
            resolve_dependency(&ctx, std::slice::from_ref(&dependency), &dependency.id).unwrap(),
            Some(dependency.clone())
        );
        // An alias spelling canonicalizes before the scan is consulted, and the shared
        // verdict judges the captured copy without opening the broken root.
        let alias = TaskId {
            prefix: "old".into(),
            hex: dependency.id.hex.clone(),
        };
        let mut done = dependency.clone();
        done.status = Status::Done;
        assert_eq!(
            known_closed(&ctx, std::slice::from_ref(&dependency), &alias).unwrap(),
            Some(false)
        );
        assert!(satisfied(&ctx, std::slice::from_ref(&done), &alias).unwrap());
    }
}
