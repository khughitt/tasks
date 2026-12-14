//! Which open tasks decay (§5 and §6 of the task lifetimes design): candidates past their
//! lifetime, less those an exemption keeps and those a hold keeps, computed to a fixed
//! point so a group that is stale together decays together.
//!
//! Everything a decision reads is captured once in a `Snapshot`: every registered,
//! unretired project's scan, the claim store read without repair, last attention, and
//! the inverse edges (dependents, children, wake targets) resolved through moves, as
//! each task's parent is. The retained clearance of a candidate is evaluated only when
//! the candidate reaches that test, and then once.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use time::{Duration, OffsetDateTime};

use super::lifetimes::{Lifetimes, class_of};
use crate::activity::attention::AttentionIndex;
use crate::activity::{NoteKind, classify_note};
use crate::claims::{ClaimSnapshot, Liveness};
use crate::decayed::Class;
use crate::error::{Error, Result};
use crate::model::{Status, Task, TaskId};
use crate::registry::Registry;
use crate::repo::Project;

/// Why a candidate past its lifetime stays open, in the order §5 checks them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exemption {
    Claim,
    Park,
    Decision,
    Deferred,
    Recurring,
    Retained,
    Keep,
    Halt,
    Lane,
    Priority,
}

impl Exemption {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Exemption::Claim => "claim",
            Exemption::Park => "park",
            Exemption::Decision => "decision",
            Exemption::Deferred => "deferred",
            Exemption::Recurring => "recurring",
            Exemption::Retained => "retained",
            Exemption::Keep => "keep",
            Exemption::Halt => "halt",
            Exemption::Lane => "lane",
            Exemption::Priority => "priority",
        }
    }
}

/// Why a candidate past its lifetime and not exempt stays open, in the order §6 checks
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    Dependent,
    Child,
    Parent,
    Piece,
    Closeout,
    Wake,
    Cycle,
}

impl Hold {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Hold::Dependent => "dependent",
            Hold::Child => "child",
            Hold::Parent => "parent",
            Hold::Piece => "piece",
            Hold::Closeout => "closeout",
            Hold::Wake => "wake",
            Hold::Cycle => "cycle",
        }
    }
}

/// A candidate past its lifetime: its class, its last attention and how far past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Due {
    pub(crate) class: Class,
    pub(crate) last_attention: OffsetDateTime,
    pub(crate) age_days: i64,
    pub(crate) lifetime_days: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Decision {
    NotCandidate,
    WithinLifetime,
    Exempt(Exemption),
    Held { by: Hold, holder: Option<TaskId> },
    Decay(Due),
}

impl Decision {
    /// The decision in words, for a skip's `detail`.
    pub(crate) fn describe(&self) -> String {
        match self {
            Decision::NotCandidate => "no longer a candidate".into(),
            Decision::WithinLifetime => "within its lifetime".into(),
            Decision::Exempt(reason) => format!("exempt: {}", reason.as_str()),
            Decision::Held {
                by,
                holder: Some(holder),
            } => format!("held by {} {holder}", by.as_str()),
            Decision::Held { by, holder: None } => format!("held by {}", by.as_str()),
            Decision::Decay(_) => "decays".into(),
        }
    }
}

/// The custody evaluation's answer for one candidate (Ruling 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Clearance {
    Clear,
    /// The diagnostic or error that kept it from clearing.
    NotClear(String),
}

/// A goal's closeout evaluation, which does not depend on the run's set.
#[derive(Debug, Clone)]
enum Closeout {
    Offered,
    NotOffered,
    /// The goal lies on a cycle of child and piece links.
    OnCycle,
    /// The evaluation failed; the text names why.
    Failed(String),
}

/// Where clearances come from: the live custody evaluation, or given answers in tests.
enum Custody {
    Live(RefCell<crate::retained::custody::ScanCache>),
    #[cfg(test)]
    Given(BTreeMap<TaskId, Clearance>),
}

/// Everything a decision reads (see the module documentation).
pub(crate) struct Snapshot {
    registry: Registry,
    now: OffsetDateTime,
    /// Every scanned task, all projects.
    all: Vec<Task>,
    /// Canonical id to index in `all`.
    by_id: HashMap<TaskId, usize>,
    /// The index a reference to `all[i]` means once moves are followed.
    target: Vec<Option<usize>>,
    /// Prefix of each scanned project to whether decay is enabled there.
    enabled: BTreeMap<String, bool>,
    /// Each scanned project, by prefix; empty in tests built from parts.
    opened: BTreeMap<String, Project>,
    unreachable: Vec<String>,
    claims: ClaimSnapshot,
    attention: AttentionIndex,
    dependents: Vec<Vec<usize>>,
    children: Vec<Vec<usize>>,
    wakers: Vec<Vec<usize>>,
    custody: Custody,
    clearances: RefCell<BTreeMap<TaskId, Clearance>>,
    closeouts: RefCell<HashMap<usize, Closeout>>,
    /// The order clearances were evaluated in, for tests that prove one never was.
    #[cfg(test)]
    evaluated: RefCell<Vec<TaskId>>,
}

impl Snapshot {
    /// Scans every registered, unretired, reachable project and reads the claim store
    /// without repairing it.
    pub(crate) fn capture(
        registry: &Registry,
        cwd: &Path,
        now: OffsetDateTime,
    ) -> Result<Snapshot> {
        let (scope, _) = crate::scope::Scope::open_all(registry, cwd)?;
        let unreachable = scope.unavailable_members();
        let mut scans = Vec::new();
        let mut opened = BTreeMap::new();
        for (project, tasks) in scope.scan_each()? {
            scans.push((project.prefix.clone(), project.decay_enabled, tasks));
            opened.insert(project.prefix.clone(), project.clone());
        }
        let prefixes: Vec<String> = opened.keys().cloned().collect();
        let claims = ClaimSnapshot::load_at(prefixes.iter().map(String::as_str), now)?;
        Ok(Snapshot::build(
            registry.clone(),
            scans,
            opened,
            claims,
            unreachable,
            Custody::Live(RefCell::default()),
            now,
        ))
    }

    /// Test construction: a snapshot over given scans (prefix, decay enabled, tasks)
    /// with given clearances; a candidate not named clears.
    #[cfg(test)]
    pub(crate) fn of_parts(
        registry: Registry,
        scans: Vec<(String, bool, Vec<Task>)>,
        claims: ClaimSnapshot,
        clearances: BTreeMap<TaskId, Clearance>,
        now: OffsetDateTime,
    ) -> Snapshot {
        Snapshot::build(
            registry,
            scans,
            BTreeMap::new(),
            claims,
            Vec::new(),
            Custody::Given(clearances),
            now,
        )
    }

    fn build(
        registry: Registry,
        scans: Vec<(String, bool, Vec<Task>)>,
        opened: BTreeMap<String, Project>,
        claims: ClaimSnapshot,
        unreachable: Vec<String>,
        custody: Custody,
        now: OffsetDateTime,
    ) -> Snapshot {
        let mut enabled = BTreeMap::new();
        let mut all = Vec::new();
        for (prefix, on, tasks) in scans {
            enabled.insert(prefix, on);
            all.extend(tasks);
        }
        let attention = AttentionIndex::of_scan(&[], &registry, now);
        let mut snapshot = Snapshot {
            registry,
            now,
            all,
            by_id: HashMap::new(),
            target: Vec::new(),
            enabled,
            opened,
            unreachable,
            claims,
            attention,
            dependents: Vec::new(),
            children: Vec::new(),
            wakers: Vec::new(),
            custody,
            clearances: RefCell::new(BTreeMap::new()),
            closeouts: RefCell::new(HashMap::new()),
            #[cfg(test)]
            evaluated: RefCell::new(Vec::new()),
        };
        snapshot.derive();
        snapshot
    }

    /// Recomputes what the scans determine (the id index, moves, inverse edges and last
    /// attention) and forgets every cached clearance and closeout.
    fn derive(&mut self) {
        let registry = &self.registry;
        let all = &self.all;
        let mut by_id = HashMap::with_capacity(all.len());
        for (i, task) in all.iter().enumerate() {
            by_id.insert(registry.canonical_id(&task.id), i);
        }
        let target = crate::activity::precompute_move_targets(all, registry, &by_id);
        let resolve = |id: &TaskId| {
            by_id
                .get(&registry.canonical_id(id))
                .and_then(|&i| target[i])
        };
        let mut dependents = vec![Vec::new(); all.len()];
        let mut children = vec![Vec::new(); all.len()];
        let mut wakers = vec![Vec::new(); all.len()];
        for (u, task) in all.iter().enumerate() {
            if task.status == Status::Moved {
                continue;
            }
            for d in task.depends.iter().filter_map(resolve) {
                if d != u {
                    dependents[d].push(u);
                }
            }
            if let Some(p) = task.parent.as_ref().and_then(resolve)
                && p != u
            {
                children[p].push(u);
            }
            if task.status == Status::Shelved {
                for w in task.wake_on.iter().filter_map(resolve) {
                    wakers[w].push(u);
                }
            }
        }
        self.attention = AttentionIndex::of_scan(all, registry, self.now);
        self.by_id = by_id;
        self.target = target;
        self.dependents = dependents;
        self.children = children;
        self.wakers = wakers;
        self.clearances.borrow_mut().clear();
        self.closeouts.borrow_mut().clear();
    }

    /// Scans `project` again (under the caller's lock) in place of its earlier scan.
    pub(crate) fn refresh_project(&mut self, project: &Project) -> Result<()> {
        let tasks = project.scan()?;
        self.all.retain(|task| task.id.prefix != project.prefix);
        self.all.extend(tasks);
        self.enabled
            .insert(project.prefix.clone(), project.decay_enabled);
        self.opened.insert(project.prefix.clone(), project.clone());
        self.derive();
        Ok(())
    }

    /// Reads each of `ids` again from its project, in place of its earlier copy.
    pub(crate) fn refresh_tasks(&mut self, ids: &BTreeSet<TaskId>) -> Result<()> {
        for id in ids {
            let i = self
                .by_id
                .get(id)
                .copied()
                .ok_or_else(|| Error::TaskNotFound(id.to_string()))?;
            let project = self
                .opened
                .get(&self.all[i].id.prefix)
                .ok_or_else(|| Error::Validation(format!("project {} is not open", id.prefix)))?;
            self.all[i] = project.read_task(&self.all[i].id)?;
        }
        self.derive();
        Ok(())
    }

    /// Records the copy of a task this run wrote. Its links are unchanged, so only the
    /// closeouts that may read its status are forgotten.
    pub(crate) fn record_written(&mut self, task: Task) {
        if let Some(&i) = self.by_id.get(&self.registry.canonical_id(&task.id)) {
            self.all[i] = task;
            self.closeouts.borrow_mut().clear();
        }
    }

    /// The members of goal `id`: its children and its pieces, moves followed.
    pub(crate) fn members(&self, id: &TaskId) -> Vec<TaskId> {
        let Some(i) = self.index(id) else {
            return Vec::new();
        };
        let pieces = self.all[i]
            .pieces
            .iter()
            .filter_map(|piece| self.index(piece));
        self.children[i]
            .iter()
            .copied()
            .chain(pieces)
            .map(|j| self.id_of(j))
            .collect()
    }

    /// The tasks that depend on `id`.
    pub(crate) fn dependents_of(&self, id: &TaskId) -> Vec<TaskId> {
        self.index(id)
            .map(|i| self.dependents[i].iter().map(|&j| self.id_of(j)).collect())
            .unwrap_or_default()
    }

    /// The tasks in other projects a decision on `id` reads: its dependents, children,
    /// pieces and wakers, and the parent and prerequisites its last attention reads.
    pub(crate) fn foreign_neighbours(&self, id: &TaskId) -> BTreeSet<TaskId> {
        let Some(i) = self.index(id) else {
            return BTreeSet::new();
        };
        let task = &self.all[i];
        let wakers = self.wakers[i].iter().map(|&j| self.id_of(j));
        let linked = task
            .parent
            .iter()
            .chain(&task.depends)
            .filter_map(|other| self.index(other))
            .map(|j| self.id_of(j));
        self.members(id)
            .into_iter()
            .chain(self.dependents_of(id))
            .chain(wakers)
            .chain(linked)
            .filter(|other| other.prefix != id.prefix)
            .collect()
    }

    pub(crate) fn now(&self) -> OffsetDateTime {
        self.now
    }

    pub(crate) fn unreachable(&self) -> &[String] {
        &self.unreachable
    }

    /// The scanned projects, by prefix, with whether decay is enabled in each.
    pub(crate) fn projects(&self) -> &BTreeMap<String, bool> {
        &self.enabled
    }

    /// Every scanned task.
    pub(crate) fn tasks(&self) -> &[Task] {
        &self.all
    }

    pub(crate) fn task(&self, id: &TaskId) -> Option<&Task> {
        self.index(id).map(|i| &self.all[i])
    }

    /// The record `id` means once moves are followed.
    fn index(&self, id: &TaskId) -> Option<usize> {
        self.by_id
            .get(&self.registry.canonical_id(id))
            .and_then(|&i| self.target[i])
    }

    fn id_of(&self, i: usize) -> TaskId {
        self.registry.canonical_id(&self.all[i].id)
    }

    /// The text that kept `id` from clearing, once its clearance was evaluated.
    pub(crate) fn clearance_text(&self, id: &TaskId) -> Option<String> {
        match self.clearances.borrow().get(id) {
            Some(Clearance::NotClear(text)) => Some(text.clone()),
            _ => None,
        }
    }

    fn clearance(&self, id: &TaskId) -> Clearance {
        if let Some(known) = self.clearances.borrow().get(id) {
            return known.clone();
        }
        #[cfg(test)]
        self.evaluated.borrow_mut().push(id.clone());
        let answer = match &self.custody {
            Custody::Live(cache) => self.evaluate(id, &mut cache.borrow_mut()),
            #[cfg(test)]
            Custody::Given(given) => given.get(id).cloned().unwrap_or(Clearance::Clear),
        };
        self.clearances
            .borrow_mut()
            .insert(id.clone(), answer.clone());
        answer
    }

    fn evaluate(&self, id: &TaskId, cache: &mut crate::retained::custody::ScanCache) -> Clearance {
        let Some(project) = self.opened.get(&id.prefix) else {
            return Clearance::NotClear(format!("project {} is not open", id.prefix));
        };
        let state =
            match crate::retained::custody::evaluate_decay(project, &self.registry, id, cache) {
                Ok((state, _)) => state,
                Err(error) => return Clearance::NotClear(error.to_string()),
            };
        let open = |owner: &TaskId| self.task(owner).is_some_and(|t| t.status.is_open());
        match crate::retained::custody::clears_drop(&state, id, open) {
            Ok(()) => Clearance::Clear,
            Err(why) => Clearance::NotClear(why),
        }
    }

    fn closeout(&self, i: usize) -> Closeout {
        if let Some(known) = self.closeouts.borrow().get(&i) {
            return known.clone();
        }
        let prefixes: Vec<String> = self.enabled.keys().cloned().collect();
        let mut membership =
            crate::membership::Membership::new(&self.registry, &prefixes, &self.all);
        let goal = &self.all[i];
        let id = self.id_of(i);
        let answer = match membership.closeout(goal) {
            Ok(evidence) => {
                if evidence.offer(&id, &mut Vec::new()) {
                    Closeout::Offered
                } else {
                    Closeout::NotOffered
                }
            }
            Err(Error::GoalMembershipCycle(_, cycle))
                if cycle.split(" -> ").any(|link| link == id.to_string()) =>
            {
                Closeout::OnCycle
            }
            Err(error) => Closeout::Failed(error.to_string()),
        };
        self.closeouts.borrow_mut().insert(i, answer.clone());
        answer
    }

    /// The closeout failure text for a goal held by `closeout`, if its evaluation failed.
    pub(crate) fn closeout_failure(&self, id: &TaskId) -> Option<String> {
        let i = self.index(id)?;
        match self.closeouts.borrow().get(&i) {
            Some(Closeout::Failed(text)) => Some(text.clone()),
            _ => None,
        }
    }

    /// Whether `id` is a candidate in a project whose decay is enabled.
    fn candidate(&self, i: usize) -> bool {
        let task = &self.all[i];
        matches!(task.status, Status::Idea | Status::Todo | Status::Blocked)
            && self.enabled.get(&task.id.prefix).copied().unwrap_or(false)
    }

    fn due(&self, i: usize, lifetimes: &Lifetimes) -> Option<Due> {
        let task = &self.all[i];
        let class = class_of(task);
        let lifetime_days = lifetimes.of(class).days();
        let last_attention = self.attention.last(&self.id_of(i))?;
        let age = self.now - last_attention;
        (age > Duration::days(lifetime_days)).then_some(Due {
            class,
            last_attention,
            age_days: age.whole_days(),
            lifetime_days,
        })
    }

    fn exemption(&self, i: usize) -> Option<Exemption> {
        let task = &self.all[i];
        let id = self.id_of(i);
        let claimed = self
            .claims
            .get(&id)
            .is_some_and(|(_, liveness)| !matches!(liveness, Liveness::Stale(_)));
        if claimed {
            return Some(Exemption::Claim);
        }
        if self.claims.park(&id).is_some() || parked_by_notes(task) {
            return Some(Exemption::Park);
        }
        if !crate::decisions::actionable_open_decisions(task).is_empty()
            || task.awaiting_user
            || crate::proposal::pending(task).is_some()
        {
            return Some(Exemption::Decision);
        }
        if crate::defer::is_deferred(task, self.now) {
            return Some(Exemption::Deferred);
        }
        if task.every.is_some() {
            return Some(Exemption::Recurring);
        }
        if let Clearance::NotClear(_) = self.clearance(&id) {
            return Some(Exemption::Retained);
        }
        let tagged = |tag: &str| task.tags.iter().any(|t| t == tag);
        if tagged("keep") {
            return Some(Exemption::Keep);
        }
        if tagged("halt") {
            return Some(Exemption::Halt);
        }
        if task.lane {
            return Some(Exemption::Lane);
        }
        if task.priority <= 1 {
            return Some(Exemption::Priority);
        }
        None
    }

    /// Whether the goal at `i` lies on a cycle of child and piece links.
    fn on_cycle(&self, i: usize) -> bool {
        let goal = !self.all[i].pieces.is_empty() || !self.children[i].is_empty();
        goal && matches!(self.closeout(i), Closeout::OnCycle)
    }

    /// Whether the task at `j` stays open on its own: not a candidate, within its
    /// lifetime, or exempt. Such a task is a better-named holder than one only held.
    fn stays_open(&self, j: usize, lifetimes: &Lifetimes) -> bool {
        !self.candidate(j) || self.due(j, lifetimes).is_none() || self.exemption(j).is_some()
    }

    fn hold(
        &self,
        i: usize,
        lifetimes: &Lifetimes,
        set: &BTreeSet<TaskId>,
    ) -> Option<(Hold, Option<TaskId>)> {
        // Candidates on a cycle with this one are held together as `cycle`, not by each
        // other.
        let cycled = self.on_cycle(i);
        let outside = |list: &[usize], live: &dyn Fn(&Task) -> bool| {
            list.iter()
                .filter(|&&j| !(cycled && self.candidate(j) && self.on_cycle(j)))
                .map(|&j| (self.id_of(j), j))
                .filter(|(id, j)| live(&self.all[*j]) && !set.contains(id))
                .map(|(id, _)| id)
                .min()
        };
        let live_dependent =
            |t: &Task| t.status.is_open() || (t.status == Status::Done && t.every.is_some());
        if let Some(holder) = outside(&self.dependents[i], &live_dependent) {
            return Some((Hold::Dependent, Some(holder)));
        }
        let open = |t: &Task| t.status.is_open();
        // A stale child the goal holds by `parent` is named only when no child stays open
        // on its own, so a goal and its child do not name each other.
        let standing: Vec<usize> = self.children[i]
            .iter()
            .copied()
            .filter(|&j| self.stays_open(j, lifetimes))
            .collect();
        if let Some(holder) =
            outside(&standing, &open).or_else(|| outside(&self.children[i], &open))
        {
            return Some((Hold::Child, Some(holder)));
        }
        // A lane organizes work rather than doing it, and it is always exempt, so it never
        // holds its children (the user's ruling on tasks-714f36).
        let parent: Vec<usize> = self.all[i]
            .parent
            .iter()
            .filter_map(|parent| self.index(parent))
            .filter(|&j| !self.all[j].lane)
            .collect();
        if let Some(holder) = outside(&parent, &open) {
            return Some((Hold::Parent, Some(holder)));
        }
        let pieces: Vec<usize> = self.all[i]
            .pieces
            .iter()
            .filter_map(|piece| self.index(piece))
            .collect();
        if let Some(holder) = outside(&pieces, &open) {
            return Some((Hold::Piece, Some(holder)));
        }
        let goal = !self.all[i].pieces.is_empty() || !self.children[i].is_empty();
        let closeout = goal.then(|| self.closeout(i));
        if matches!(closeout, Some(Closeout::Offered | Closeout::Failed(_))) {
            return Some((Hold::Closeout, None));
        }
        if let Some(holder) = self.wakers[i].iter().map(|&j| self.id_of(j)).min() {
            return Some((Hold::Wake, Some(holder)));
        }
        if matches!(closeout, Some(Closeout::OnCycle)) {
            return Some((Hold::Cycle, None));
        }
        None
    }

    /// One task's decision against `set`, the ids treated as decaying with it.
    pub(crate) fn decide(
        &self,
        id: &TaskId,
        lifetimes: &Lifetimes,
        set: &BTreeSet<TaskId>,
    ) -> Decision {
        let Some(i) = self.index(id) else {
            return Decision::NotCandidate;
        };
        if !self.candidate(i) {
            return Decision::NotCandidate;
        }
        let Some(due) = self.due(i, lifetimes) else {
            return Decision::WithinLifetime;
        };
        if let Some(exemption) = self.exemption(i) {
            return Decision::Exempt(exemption);
        }
        if let Some((by, holder)) = self.hold(i, lifetimes, set) {
            return Decision::Held { by, holder };
        }
        Decision::Decay(due)
    }
}

/// Whether the newest of the record's start, resume, park and release notes is a park,
/// which answers the same on every host.
fn parked_by_notes(task: &Task) -> bool {
    task.notes
        .iter()
        .rev()
        .find_map(|note| match classify_note(&note.text) {
            NoteKind::Lifecycle("started") => Some(false),
            NoteKind::Transition("resumed" | "released") => Some(false),
            NoteKind::Transition("parked") => Some(true),
            _ => None,
        })
        .unwrap_or(false)
}

pub(crate) struct Selection {
    pub(crate) set: BTreeMap<TaskId, Due>,
    pub(crate) held: Vec<(TaskId, Hold, Option<TaskId>)>,
    pub(crate) exempt: Vec<(TaskId, Exemption)>,
    pub(crate) warnings: Vec<String>,
}

/// Candidates in the `scope` prefixes past their lifetime, neither exempt nor held,
/// computed to a fixed point by repeated `decide`: start from every candidate and drop
/// the ones a decision against the current set keeps, until none is dropped.
pub(crate) fn select(snapshot: &Snapshot, scope: &[String], lifetimes: &Lifetimes) -> Selection {
    let candidates: Vec<TaskId> = snapshot
        .all
        .iter()
        .enumerate()
        .filter(|(i, task)| scope.contains(&task.id.prefix) && snapshot.candidate(*i))
        .map(|(i, _)| snapshot.id_of(i))
        .collect();
    let mut set: BTreeSet<TaskId> = candidates.iter().cloned().collect();
    loop {
        let next: BTreeSet<TaskId> = set
            .iter()
            .filter(|id| matches!(snapshot.decide(id, lifetimes, &set), Decision::Decay(_)))
            .cloned()
            .collect();
        if next.len() == set.len() {
            break;
        }
        set = next;
    }
    let mut selection = Selection {
        set: BTreeMap::new(),
        held: Vec::new(),
        exempt: Vec::new(),
        warnings: Vec::new(),
    };
    for id in candidates {
        match snapshot.decide(&id, lifetimes, &set) {
            Decision::Decay(due) => {
                selection.set.insert(id, due);
            }
            Decision::Held { by, holder } => {
                if by == Hold::Closeout
                    && let Some(text) = snapshot.closeout_failure(&id)
                {
                    selection.warnings.push(format!(
                        "{id} is held: its goal closeout could not be evaluated: {text}"
                    ));
                }
                selection.held.push((id, by, holder));
            }
            Decision::Exempt(reason) => {
                if reason == Exemption::Retained {
                    let text = snapshot.clearance_text(&id).unwrap_or_default();
                    selection.warnings.push(format!(
                        "{id} is exempt as retained: its custody is not cleared: {text}"
                    ));
                }
                selection.exempt.push((id, reason));
            }
            Decision::NotCandidate | Decision::WithinLifetime => {}
        }
    }
    selection
}

#[cfg(test)]
mod tests;
