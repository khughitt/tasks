//! Live-edge dependency-park reconciliation, open-edge cycle search, foreign decision-watch
//! evaluation, and authority-scoped lookup caching.

use crate::claims::{AwaitedDecision, Park, Reason, WaitingOn};
use crate::decisions::find_resolution;
use crate::dependency::{self, Verdict};
use crate::entries::{ResolutionOutcome, parse_uuidv4};
use crate::error::{Error, Result};
use crate::model::{Status, Task, TaskId};
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::{Origin, config_dir, open_registered};
use crate::shorthand::Shorthand;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitState {
    Cycle,
    Unknown,
    Open,
    Met,
    Unbound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemWaitState {
    Open,
    Met,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitTaskRow {
    pub id: TaskId,
    pub state: ItemWaitState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WaitDecision {
    pub task: TaskId,
    pub decision: String,
    pub state: ItemWaitState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disposition: Option<ResolutionOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum WaitDiagnostic {
    SourceUnreadable {
        task: String,
        worktree: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    DownstreamCycle {
        path: Vec<TaskId>,
    },
    DownstreamUnknown {
        task: TaskId,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ParkWait {
    pub state: WaitState,
    pub tasks: Vec<WaitTaskRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<WaitDecision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Vec<TaskId>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<WaitDiagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RecordAuthority {
    Registered,
    Checkout { prefix: String, records: PathBuf },
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct LookupStats {
    pub cache_hits: usize,
    pub scan_hits: usize,
    pub disk_reads: usize,
    pub project_opens: usize,
    pub decision_lookups: usize,
}

#[derive(Debug, Clone)]
enum CachedTask {
    Found { task: Box<Task>, from_scan: bool },
    Missing(String),
    Unreadable(String),
}

#[derive(Debug, Clone)]
enum ResolvedTarget {
    Found {
        id: TaskId,
        authority: RecordAuthority,
        task: Box<Task>,
    },
    Unknown {
        id: TaskId,
        detail: String,
    },
}

fn canonical_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn edge_authority(current: &RecordAuthority, canonical_prefix: &str) -> RecordAuthority {
    match current {
        RecordAuthority::Checkout { prefix, records } if prefix == canonical_prefix => {
            RecordAuthority::Checkout {
                prefix: prefix.clone(),
                records: records.clone(),
            }
        }
        _ => RecordAuthority::Registered,
    }
}

#[derive(Debug, Default)]
pub struct WaitEvaluator {
    projects: HashMap<(RecordAuthority, String), std::result::Result<Project, String>>,
    tasks: HashMap<(RecordAuthority, TaskId), CachedTask>,
    decisions: HashMap<(RecordAuthority, TaskId, String), WaitDecision>,
    stats: LookupStats,
}

impl WaitEvaluator {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn stats(&self) -> &LookupStats {
        &self.stats
    }

    pub fn emit_metrics_if_enabled(&self, command: &str) {
        if std::env::var_os("TASKS_PARK_WAIT_METRICS").is_some_and(|v| v == "1") {
            let line = serde_json::json!({
                "park_wait_metrics": {
                    "command": command,
                    "cache_hits": self.stats.cache_hits,
                    "scan_hits": self.stats.scan_hits,
                    "disk_reads": self.stats.disk_reads,
                    "project_opens": self.stats.project_opens,
                    "decision_lookups": self.stats.decision_lookups,
                }
            });
            eprintln!("{line}");
        }
    }

    /// Classify the record authority for `prefix` among the already-opened `projects`.
    /// Canonicalizes `scope::config_dir` before comparing against `project.records` so
    /// symlinked registered paths match `RecordAuthority::Registered`; unmatched prefixes
    /// fall back to `RecordAuthority::Registered`.
    pub fn authority_for(
        registry: &Registry,
        projects: &[Project],
        prefix: &str,
    ) -> RecordAuthority {
        let canonical = registry.canonical_prefix(prefix);
        let Some(project) = projects
            .iter()
            .find(|project| registry.canonical_prefix(&project.prefix) == canonical)
        else {
            return RecordAuthority::Registered;
        };
        Self::classify_project_authority(registry, project)
    }

    fn classify_project_authority(registry: &Registry, project: &Project) -> RecordAuthority {
        let canonical = registry.canonical_prefix(&project.prefix);
        let proj_records = canonical_path(&project.records);
        match config_dir(registry, canonical) {
            Some(reg_dir) if canonical_path(&reg_dir) == proj_records => {
                RecordAuthority::Registered
            }
            _ => RecordAuthority::Checkout {
                prefix: canonical.to_string(),
                records: proj_records,
            },
        }
    }

    pub fn seed_scan(&mut self, registry: &Registry, projects: &[Project], tasks: &[Task]) {
        for task in tasks {
            let canonical_id = registry.canonical_id(&task.id);
            let authority = Self::authority_for(registry, projects, &canonical_id.prefix);
            self.tasks.insert(
                (authority, canonical_id),
                CachedTask::Found {
                    task: Box::new(task.clone()),
                    from_scan: true,
                },
            );
        }
    }

    pub fn seed_checkout(
        &mut self,
        registry: &Registry,
        project: &Project,
        tasks: &[Task],
    ) -> RecordAuthority {
        let authority = Self::classify_project_authority(registry, project);
        for task in tasks {
            let canonical_id = registry.canonical_id(&task.id);
            let task_auth = edge_authority(&authority, &canonical_id.prefix);
            self.tasks.insert(
                (task_auth, canonical_id),
                CachedTask::Found {
                    task: Box::new(task.clone()),
                    from_scan: true,
                },
            );
        }
        authority
    }

    fn load_hop(
        &mut self,
        registry: &Registry,
        authority: &RecordAuthority,
        canonical_id: &TaskId,
    ) -> CachedTask {
        let eff_auth = edge_authority(authority, &canonical_id.prefix);
        let key = (eff_auth.clone(), canonical_id.clone());
        if let Some(cached) = self.tasks.get(&key) {
            match cached {
                CachedTask::Found {
                    from_scan: true, ..
                } => {
                    self.stats.scan_hits += 1;
                    self.stats.cache_hits += 1;
                }
                _ => {
                    self.stats.cache_hits += 1;
                }
            }
            return cached.clone();
        }

        let proj_key = (eff_auth.clone(), canonical_id.prefix.clone());
        let project_res = match self.projects.get(&proj_key) {
            Some(res) => res.clone(),
            None => {
                self.stats.project_opens += 1;
                let opened = match &eff_auth {
                    RecordAuthority::Checkout { records, .. } => {
                        Project::open(records).map_err(|error| error.to_string())
                    }
                    RecordAuthority::Registered => {
                        open_registered(registry, &canonical_id.prefix, Origin::Prefix)
                            .map_err(|error| error.to_string())
                    }
                };
                self.projects.insert(proj_key, opened.clone());
                opened
            }
        };

        let result = match project_res {
            Ok(project) => {
                self.stats.disk_reads += 1;
                match project.read_task(canonical_id) {
                    Ok(task) => CachedTask::Found {
                        task: Box::new(task),
                        from_scan: false,
                    },
                    Err(crate::error::Error::TaskNotFound(detail)) => CachedTask::Missing(detail),
                    Err(error) => CachedTask::Unreadable(error.to_string()),
                }
            }
            Err(detail) => CachedTask::Unreadable(detail),
        };
        self.tasks.insert(key, result.clone());
        result
    }

    fn resolve_target(
        &mut self,
        registry: &Registry,
        authority: &RecordAuthority,
        raw_id: &TaskId,
    ) -> ResolvedTarget {
        let requested = registry.canonical_id(raw_id);
        let mut current_id = requested.clone();
        let mut current_auth = edge_authority(authority, &current_id.prefix);
        let mut visited = HashSet::new();
        visited.insert(current_id.clone());

        loop {
            match self.load_hop(registry, &current_auth, &current_id) {
                CachedTask::Found { task, .. } => {
                    if task.status == Status::Moved {
                        let Some(next) = task.moved_to.as_ref() else {
                            return ResolvedTarget::Unknown {
                                id: requested,
                                detail: format!(
                                    "moved tombstone {current_id} has no moved_to target"
                                ),
                            };
                        };
                        let next_canonical = registry.canonical_id(next);
                        if !visited.insert(next_canonical.clone()) {
                            return ResolvedTarget::Unknown {
                                id: requested,
                                detail: format!("move cycle through {next_canonical}"),
                            };
                        }
                        current_auth = edge_authority(&current_auth, &next_canonical.prefix);
                        current_id = next_canonical;
                        continue;
                    }
                    return ResolvedTarget::Found {
                        id: current_id,
                        authority: current_auth,
                        task,
                    };
                }
                CachedTask::Missing(detail) => {
                    return ResolvedTarget::Unknown {
                        id: requested,
                        detail: format!("task not found: {detail}"),
                    };
                }
                CachedTask::Unreadable(detail) => {
                    return ResolvedTarget::Unknown {
                        id: requested,
                        detail,
                    };
                }
            }
        }
    }

    pub fn evaluate_decision(
        &mut self,
        registry: &Registry,
        authority: &RecordAuthority,
        watched: &AwaitedDecision,
    ) -> WaitDecision {
        self.stats.decision_lookups += 1;
        let parsed = match TaskId::parse(&watched.task) {
            Ok(id) => id,
            Err(error) => {
                // Load-time validation rejects malformed task ids; keep defensive fallback explicit.
                let fallback = TaskId {
                    prefix: "invalid".into(),
                    hex: "000000".into(),
                };
                return WaitDecision {
                    task: fallback,
                    decision: watched.decision.clone(),
                    state: ItemWaitState::Unknown,
                    disposition: None,
                    diagnostic: Some(format!("invalid owner task id {:?}: {error}", watched.task)),
                };
            }
        };
        let requested = registry.canonical_id(&parsed);
        let eff_auth = edge_authority(authority, &requested.prefix);
        let cache_key = (
            eff_auth.clone(),
            requested.clone(),
            watched.decision.clone(),
        );
        if let Some(cached) = self.decisions.get(&cache_key) {
            self.stats.cache_hits += 1;
            return cached.clone();
        }

        let computed = match self.resolve_target(registry, &eff_auth, &requested) {
            ResolvedTarget::Unknown { id, detail } => WaitDecision {
                task: id,
                decision: watched.decision.clone(),
                state: ItemWaitState::Unknown,
                disposition: None,
                diagnostic: Some(detail),
            },
            ResolvedTarget::Found { id, task, .. } => {
                if let Some((_, resolution)) = find_resolution(&task, &watched.decision) {
                    WaitDecision {
                        task: id,
                        decision: watched.decision.clone(),
                        state: ItemWaitState::Met,
                        disposition: Some(resolution.outcome),
                        diagnostic: None,
                    }
                } else {
                    let has_entry = task
                        .entries
                        .iter()
                        .any(|entry| entry.id == watched.decision && entry.as_decision().is_some());
                    if has_entry
                        && task.status.is_open()
                        && task.open_decisions.iter().any(|d| d == &watched.decision)
                    {
                        WaitDecision {
                            task: id,
                            decision: watched.decision.clone(),
                            state: ItemWaitState::Open,
                            disposition: None,
                            diagnostic: None,
                        }
                    } else if has_entry && !task.status.is_open() {
                        let detail = format!(
                            "owner task {id} closed ({}) without resolving decision {}",
                            task.status.as_str(),
                            watched.decision
                        );
                        WaitDecision {
                            task: id,
                            decision: watched.decision.clone(),
                            state: ItemWaitState::Unknown,
                            disposition: None,
                            diagnostic: Some(detail),
                        }
                    } else if has_entry {
                        let detail = format!(
                            "decision {} on {id} is neither open nor resolved",
                            watched.decision
                        );
                        WaitDecision {
                            task: id,
                            decision: watched.decision.clone(),
                            state: ItemWaitState::Unknown,
                            disposition: None,
                            diagnostic: Some(detail),
                        }
                    } else {
                        let detail = format!("decision {} not found on {id}", watched.decision);
                        WaitDecision {
                            task: id,
                            decision: watched.decision.clone(),
                            state: ItemWaitState::Unknown,
                            disposition: None,
                            diagnostic: Some(detail),
                        }
                    }
                }
            }
        };

        self.decisions.insert(cache_key, computed.clone());
        computed
    }

    /// Returns the evaluated `WaitDecision` when an agent park's watched decision holds
    /// automatic pickup (`Open` or `Unknown`). User parks and met/absent watches return `None`.
    pub fn decision_watch_holds(
        &mut self,
        registry: &Registry,
        authority: &RecordAuthority,
        park: &Park,
    ) -> Option<WaitDecision> {
        if park.waiting_on != WaitingOn::Agent {
            return None;
        }
        let watched = park.awaited_decision.as_ref()?;
        let evaluated = self.evaluate_decision(registry, authority, watched);
        matches!(
            evaluated.state,
            ItemWaitState::Open | ItemWaitState::Unknown
        )
        .then_some(evaluated)
    }

    /// Shortest deterministic simple open-edge cycle returning to `start_id`, or `None`.
    /// Follows an edge only when its resolved target is open (`Verdict::Open`), stops at
    /// closed or unreadable targets, short-circuits on closed `start_task`, and matches
    /// return hops directly against `start_task`'s known open state (covering worktree-only
    /// tasks absent from registered authority).
    pub fn cycle_through(
        &mut self,
        registry: &Registry,
        start_authority: &RecordAuthority,
        start_id: &TaskId,
        start_task: &Task,
    ) -> Option<Vec<TaskId>> {
        if dependency::verdict(Some(start_task)) != Verdict::Open {
            return None;
        }
        let mut queue: VecDeque<(TaskId, RecordAuthority, Task)> = VecDeque::new();
        let mut parent: HashMap<TaskId, TaskId> = HashMap::new();
        let mut visited: HashSet<TaskId> = HashSet::new();
        visited.insert(start_id.clone());

        queue.push_back((
            start_id.clone(),
            start_authority.clone(),
            start_task.clone(),
        ));

        while let Some((curr_id, curr_auth, curr_task)) = queue.pop_front() {
            let mut seen_edges = HashSet::new();
            for raw_dep in &curr_task.depends {
                let req_canonical = registry.canonical_id(raw_dep);
                if req_canonical == *start_id {
                    return Some(reconstruct_cycle(start_id, &curr_id, &parent));
                }
                if !seen_edges.insert(req_canonical.clone()) {
                    continue;
                }
                match self.resolve_target(registry, &curr_auth, raw_dep) {
                    ResolvedTarget::Found {
                        id: target_id,
                        authority: target_auth,
                        task: target_task,
                    } => {
                        if target_id == *start_id {
                            return Some(reconstruct_cycle(start_id, &curr_id, &parent));
                        }
                        if dependency::verdict(Some(&target_task)) != Verdict::Open {
                            continue;
                        }
                        if visited.insert(target_id.clone()) {
                            parent.insert(target_id.clone(), curr_id.clone());
                            queue.push_back((target_id, target_auth, *target_task));
                        }
                    }
                    ResolvedTarget::Unknown { .. } => {}
                }
            }
        }
        None
    }

    fn downstream_diagnostics(
        &mut self,
        registry: &Registry,
        start_id: &TaskId,
        open_direct: &[(TaskId, RecordAuthority, Task)],
    ) -> Vec<WaitDiagnostic> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Color {
            Visiting,
            Done,
        }

        struct DfsState {
            colors: HashMap<TaskId, Color>,
            stack: Vec<TaskId>,
            cycle: Option<Vec<TaskId>>,
            unknown: Option<(TaskId, String)>,
        }

        fn dfs(
            eval: &mut WaitEvaluator,
            registry: &Registry,
            start_id: &TaskId,
            curr_id: &TaskId,
            curr_auth: &RecordAuthority,
            curr_task: &Task,
            state: &mut DfsState,
        ) {
            if state.cycle.is_some() && state.unknown.is_some() {
                return;
            }
            state.colors.insert(curr_id.clone(), Color::Visiting);
            state.stack.push(curr_id.clone());

            let mut seen = HashSet::new();
            for raw_dep in &curr_task.depends {
                if state.cycle.is_some() && state.unknown.is_some() {
                    break;
                }
                let req_canonical = registry.canonical_id(raw_dep);
                if req_canonical == *start_id || !seen.insert(req_canonical.clone()) {
                    continue;
                }
                match eval.resolve_target(registry, curr_auth, raw_dep) {
                    ResolvedTarget::Found {
                        id: next_id,
                        authority: next_auth,
                        task: next_task,
                    } => {
                        if next_id == *start_id {
                            continue;
                        }
                        if dependency::verdict(Some(&next_task)) != Verdict::Open {
                            continue;
                        }
                        match state.colors.get(&next_id).copied() {
                            Some(Color::Visiting) => {
                                if state.cycle.is_none()
                                    && let Some(pos) =
                                        state.stack.iter().position(|id| id == &next_id)
                                {
                                    let mut path = state.stack[pos..].to_vec();
                                    path.push(next_id);
                                    state.cycle = Some(path);
                                }
                            }
                            Some(Color::Done) => {}
                            None => {
                                dfs(
                                    eval, registry, start_id, &next_id, &next_auth, &next_task,
                                    state,
                                );
                            }
                        }
                    }
                    ResolvedTarget::Unknown { id, detail } => {
                        if state.unknown.is_none() {
                            state.unknown = Some((id, detail));
                        }
                    }
                }
            }

            state.stack.pop();
            state.colors.insert(curr_id.clone(), Color::Done);
        }

        let mut dfs_state = DfsState {
            colors: HashMap::new(),
            stack: Vec::new(),
            cycle: None,
            unknown: None,
        };
        for (dep_id, dep_auth, dep_task) in open_direct {
            if dfs_state.cycle.is_some() && dfs_state.unknown.is_some() {
                break;
            }
            if !dfs_state.colors.contains_key(dep_id) {
                dfs(
                    self,
                    registry,
                    start_id,
                    dep_id,
                    dep_auth,
                    dep_task,
                    &mut dfs_state,
                );
            }
        }

        let mut out = Vec::new();
        if let Some(path) = dfs_state.cycle {
            out.push(WaitDiagnostic::DownstreamCycle { path });
        }
        if let Some((task, detail)) = dfs_state.unknown {
            out.push(WaitDiagnostic::DownstreamUnknown { task, detail });
        }
        out
    }

    pub fn evaluate_park(
        &mut self,
        registry: &Registry,
        authority: &RecordAuthority,
        task: &Task,
        park: &Park,
    ) -> Option<ParkWait> {
        let start_id = registry.canonical_id(&task.id);
        let cycle = self.cycle_through(registry, authority, &start_id, task);
        if park.reason != Some(Reason::Dependency) && cycle.is_none() {
            return None;
        }

        let mut rows = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut open_direct: Vec<(TaskId, RecordAuthority, Task)> = Vec::new();

        for raw_dep in &task.depends {
            let resolved = self.resolve_target(registry, authority, raw_dep);
            match resolved {
                ResolvedTarget::Found {
                    id,
                    authority: dep_auth,
                    task: dep_task,
                } => {
                    if !seen_ids.insert(id.clone()) {
                        continue;
                    }
                    let state = match dependency::verdict(Some(&dep_task)) {
                        Verdict::Open => {
                            open_direct.push((id.clone(), dep_auth, *dep_task));
                            ItemWaitState::Open
                        }
                        Verdict::Satisfied => ItemWaitState::Met,
                        Verdict::Unresolved => ItemWaitState::Unknown,
                    };
                    rows.push(WaitTaskRow {
                        id,
                        state,
                        diagnostic: None,
                    });
                }
                ResolvedTarget::Unknown { id, detail } => {
                    if !seen_ids.insert(id.clone()) {
                        continue;
                    }
                    rows.push(WaitTaskRow {
                        id,
                        state: ItemWaitState::Unknown,
                        diagnostic: Some(detail),
                    });
                }
            }
        }

        let decision = park
            .awaited_decision
            .as_ref()
            .map(|watched| self.evaluate_decision(registry, authority, watched));
        let diagnostics = self.downstream_diagnostics(registry, &start_id, &open_direct);

        let state = if cycle.is_some() {
            WaitState::Cycle
        } else if rows.iter().any(|row| row.state == ItemWaitState::Unknown)
            || decision
                .as_ref()
                .is_some_and(|d| d.state == ItemWaitState::Unknown)
        {
            WaitState::Unknown
        } else if rows.iter().any(|row| row.state == ItemWaitState::Open)
            || decision
                .as_ref()
                .is_some_and(|d| d.state == ItemWaitState::Open)
        {
            WaitState::Open
        } else if !rows.is_empty() || decision.is_some() {
            WaitState::Met
        } else {
            WaitState::Unbound
        };

        Some(ParkWait {
            state,
            tasks: rows,
            decision,
            cycle,
            diagnostics,
        })
    }

    pub fn evaluate_unresolved_park(
        &mut self,
        registry: &Registry,
        task_label: &str,
        park: &Park,
        detail: Option<String>,
    ) -> Option<ParkWait> {
        if park.reason != Some(Reason::Dependency) {
            return None;
        }
        let decision = park
            .awaited_decision
            .as_ref()
            .map(|watched| self.evaluate_decision(registry, &RecordAuthority::Registered, watched));
        Some(ParkWait {
            state: WaitState::Unknown,
            tasks: Vec::new(),
            decision,
            cycle: None,
            diagnostics: vec![WaitDiagnostic::SourceUnreadable {
                task: task_label.to_string(),
                worktree: park.worktree.clone(),
                detail,
            }],
        })
    }
}

pub fn decision_watch_unknown_warning(id: &TaskId, wd: &WaitDecision) -> String {
    let detail = wd.diagnostic.as_deref().unwrap_or("unknown");
    format!(
        "{id}: watched decision {}:{} is unavailable ({detail})",
        wd.task, wd.decision
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyParkValidation {
    pub open_direct: Vec<TaskId>,
    pub awaited_decision: Option<AwaitedDecision>,
}

/// Parse `<task-id>:<decision-uuid>` for `park --on-decision`.
pub fn parse_on_decision(
    raw: &str,
    registry: &Registry,
    shorthand: &Shorthand,
) -> Result<(TaskId, String)> {
    let Some((task_part, uuid_part)) = raw.split_once(':') else {
        return Err(Error::Validation(format!(
            "--on-decision must be formatted as `<task-id>:<decision-uuid>`, got {raw:?}"
        )));
    };
    if task_part.is_empty() || uuid_part.is_empty() || uuid_part.contains(':') {
        return Err(Error::Validation(format!(
            "--on-decision must be formatted as `<task-id>:<decision-uuid>`, got {raw:?}"
        )));
    }
    let owner = shorthand
        .parse(registry, task_part)
        .map(|id| registry.canonical_id(&id))
        .map_err(|error| {
            Error::Validation(format!(
                "--on-decision has invalid task id {task_part:?}: {error}"
            ))
        })?;
    let uuid = parse_uuidv4(uuid_part).map_err(|error| {
        Error::Validation(format!(
            "--on-decision has invalid decision UUID {uuid_part:?}: {error}"
        ))
    })?;
    Ok((owner, uuid))
}

/// Validate `park --reason dependency` and optional `--on-decision <task>:<uuid>` before any
/// record, related-link, or claim-store mutation occurs.
pub fn validate_dependency_park(
    project: &Project,
    registry: &Registry,
    shorthand: &Shorthand,
    task: &Task,
    waiting_on: WaitingOn,
    reason: Option<Reason>,
    on_decision: Option<&str>,
) -> Result<Option<DependencyParkValidation>> {
    if on_decision.is_some()
        && (waiting_on != WaitingOn::Agent || reason != Some(Reason::Dependency))
    {
        return Err(Error::Validation(
            "--on-decision on park is only valid with --waiting-on agent --reason dependency"
                .into(),
        ));
    }
    if reason != Some(Reason::Dependency) {
        return Ok(None);
    }

    let canonical_self = registry.canonical_id(&task.id);
    let authority =
        WaitEvaluator::authority_for(registry, std::slice::from_ref(project), &task.id.prefix);

    let awaited_decision = match on_decision {
        Some(raw) => {
            let (owner_id, uuid) = parse_on_decision(raw, registry, shorthand)?;
            if owner_id == canonical_self {
                return Err(Error::Validation(
                    "--on-decision must target a foreign task; use --decision to link this task's own decision".into(),
                ));
            }
            let owner_task = if owner_id.prefix == registry.canonical_prefix(&project.prefix) {
                project.read_task(&owner_id)?
            } else {
                open_registered(registry, &owner_id.prefix, Origin::Prefix)?.read_task(&owner_id)?
            };
            crate::tombstone::refuse_reference(&owner_task, "--on-decision target")?;
            if !owner_task.status.is_open() {
                return Err(Error::Validation(format!(
                    "--on-decision target {} is closed ({})",
                    owner_task.id,
                    owner_task.status.as_str()
                )));
            }
            let Some(entry) = owner_task.entries.iter().find(|entry| entry.id == uuid) else {
                return Err(Error::DecisionNotFound(format!(
                    "decision {uuid} not found on {}",
                    owner_task.id
                )));
            };
            if entry.as_decision().is_none() {
                return Err(Error::DecisionConflict(format!(
                    "entry {uuid} on {} is not a decision",
                    owner_task.id
                )));
            }
            if !owner_task.open_decisions.iter().any(|id| id == &uuid)
                || find_resolution(&owner_task, &uuid).is_some()
            {
                return Err(Error::DecisionConflict(format!(
                    "decision {uuid} on {} is already resolved and cannot be watched",
                    owner_task.id
                )));
            }
            Some(AwaitedDecision {
                task: registry.canonical_id(&owner_task.id).to_string(),
                decision: uuid,
            })
        }
        None => None,
    };

    let mut eval = WaitEvaluator::new();
    eval.seed_scan(
        registry,
        std::slice::from_ref(project),
        std::slice::from_ref(task),
    );

    let mut open_direct = Vec::new();
    let mut seen_open = HashSet::new();
    for raw_dep in &task.depends {
        match eval.resolve_target(registry, &authority, raw_dep) {
            ResolvedTarget::Unknown { id, detail } => {
                return Err(Error::UnresolvableId(format!(
                    "direct dependency {id} could not be resolved ({detail})"
                )));
            }
            ResolvedTarget::Found {
                id, task: dep_task, ..
            } => {
                if dependency::verdict(Some(&dep_task)) == Verdict::Open
                    && seen_open.insert(id.clone())
                {
                    open_direct.push(id);
                }
            }
        }
    }

    if open_direct.is_empty() && awaited_decision.is_none() {
        return Err(Error::Validation(
            "parking with --reason dependency requires at least one open direct dependency or a valid --on-decision watch; record a prerequisite with `tasks dep <id> --on <prereq>`, watch a foreign decision with `--on-decision <task>:<uuid>`, or use a non-dependency reason such as `--reason environment` or `--reason session`".into(),
        ));
    }

    if let Some(cycle) = eval.cycle_through(registry, &authority, &canonical_self, task) {
        let joined: Vec<String> = cycle.iter().map(ToString::to_string).collect();
        return Err(Error::Cycle(joined.join(" -> ")));
    }

    Ok(Some(DependencyParkValidation {
        open_direct,
        awaited_decision,
    }))
}

fn reconstruct_cycle(
    start_id: &TaskId,
    end_id: &TaskId,
    parent: &HashMap<TaskId, TaskId>,
) -> Vec<TaskId> {
    let mut path = Vec::new();
    let mut cursor = end_id.clone();
    while cursor != *start_id {
        path.push(cursor.clone());
        let Some(prev) = parent.get(&cursor) else {
            break;
        };
        cursor = prev.clone();
    }
    path.push(start_id.clone());
    path.reverse();
    path.push(start_id.clone());
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claims::WaitingOn;
    use crate::model::Status;
    use std::collections::BTreeMap;

    fn make_task(id: &str, status: Status, depends: &[&str], extra: &str) -> Task {
        let deps = if depends.is_empty() {
            "[]".to_string()
        } else {
            format!("[{}]", depends.join(", "))
        };
        let text = format!(
            "---\nid: {id}\ntitle: T\nstatus: {}\npriority: 2\ncreated: 2026-10-01T00:00:00Z\nupdated: 2026-10-01T00:00:00Z\ndepends: {deps}\ntags: []\n{extra}---\n",
            status.as_str()
        );
        crate::history::fixture(&text, &format!("tasks/{id}.md")).unwrap()
    }

    fn make_task_with_entries(id: &str, status: Status, open: &[&str], entries_body: &str) -> Task {
        let open_yaml = if open.is_empty() {
            "[]".to_string()
        } else {
            format!("[{}]", open.join(", "))
        };
        let text = format!(
            "---\nformat: 2\nid: {id}\ntitle: T\nstatus: {}\npriority: 2\ncreated: 2026-10-01T00:00:00Z\nupdated: 2026-10-01T00:00:00Z\ndepends: []\ntags: []\nopen_decisions: {open_yaml}\n---\n\n## Entries\n\n{entries_body}\n",
            status.as_str()
        );
        crate::history::fixture(&text, &format!("tasks/{id}.md")).unwrap()
    }

    fn dep_park(awaited: Option<AwaitedDecision>) -> Park {
        Park {
            owner: "o".into(),
            session: "s:1".into(),
            host: "h".into(),
            worktree: "/wt/a".into(),
            at: "2026-12-07T00:00:00Z".into(),
            next_step: "continue".into(),
            waiting_on: WaitingOn::Agent,
            reason: Some(Reason::Dependency),
            needs: None,
            conditions: None,
            pins: Vec::new(),
            minutes: None,
            decision_id: None,
            awaited_decision: awaited,
            title: "T".into(),
        }
    }

    fn decision_entry_line(uuid: &str, kind: &str) -> String {
        let subject = match kind {
            "approval" => {
                r#"{"repo":"records","path":"tasks/docs/plans/p.md","commit":"0123456789abcdef0123456789abcdef01234567"}"#
            }
            "question" => r#"{"scope":null}"#,
            _ => r#"{"task":true}"#,
        };
        format!(
            r#"{uuid} {{"type":"decision","at":"2026-12-07T00:00:00Z","by":"agent","subject":{subject},"data":{{"kind":"{kind}","origin":"workflow","text":"ok?"}}}}"#
        )
    }

    fn resolution_entry_line(res_uuid: &str, dec_uuid: &str, outcome: &str) -> String {
        format!(
            r#"{res_uuid} {{"type":"resolution","at":"2026-12-07T01:00:00Z","by":"user","subject":{{"entry":"{dec_uuid}"}},"data":{{"outcome":"{outcome}","text":"done","source":"test"}}}}"#
        )
    }

    fn init_project(dir: &Path, prefix: &str) -> Project {
        std::fs::create_dir_all(dir.join("tasks")).unwrap();
        std::fs::write(
            dir.join("tasks/.config.toml"),
            format!("prefix = \"{prefix}\"\n"),
        )
        .unwrap();
        Project::open(dir).unwrap()
    }

    fn write_task_file(dir: &Path, id: &str, status: Status, depends: &[&str], extra: &str) {
        let deps = if depends.is_empty() {
            "[]".to_string()
        } else {
            format!("[{}]", depends.join(", "))
        };
        let text = format!(
            "---\nid: {id}\ntitle: T\nstatus: {}\npriority: 2\ncreated: 2026-10-01T00:00:00Z\nupdated: 2026-10-01T00:00:00Z\ndepends: {deps}\ntags: []\n{extra}---\n",
            status.as_str()
        );
        std::fs::write(dir.join("tasks").join(format!("{id}.md")), text).unwrap();
    }

    #[test]
    fn precedence_and_empty_vs_all_closed() {
        let mut registry = Registry::default();
        registry.aliases.insert("old".into(), "aa".into());

        let b_done = make_task("aa-000002", Status::Done, &[], "");
        let c_dropped = make_task("aa-000003", Status::Dropped, &[], "");
        let moved = make_task("bb-000004", Status::Moved, &[], "moved_to: aa-000002\n");
        let e_open = make_task("aa-000005", Status::Todo, &[], "");

        // Empty depends -> unbound
        let a_empty = make_task("aa-000001", Status::Doing, &[], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(
            &registry,
            &[],
            &[
                a_empty.clone(),
                b_done.clone(),
                c_dropped.clone(),
                moved.clone(),
                e_open.clone(),
            ],
        );
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_empty,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Unbound);
        assert!(w.tasks.is_empty());

        // All closed + alias + moved duplicate -> met, deduplicated in first-occurrence order
        let a_closed = make_task(
            "aa-000001",
            Status::Doing,
            &["old-000002", "aa-000003", "bb-000004", "aa-000002"],
            "",
        );
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_closed,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Met);
        let ids: Vec<String> = w.tasks.iter().map(|t| t.id.to_string()).collect();
        assert_eq!(ids, vec!["aa-000002", "aa-000003"]);
        assert!(w.tasks.iter().all(|t| t.state == ItemWaitState::Met));

        // Add open edge -> open
        let a_open = make_task("aa-000001", Status::Doing, &["aa-000002", "aa-000005"], "");
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_open,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Open);

        // Unknown outranks open
        let a_unknown = make_task("aa-000001", Status::Doing, &["aa-000005", "zz-999999"], "");
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_unknown,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Unknown);

        // Cycle outranks unknown (including synthetic self-edge)
        let mut a_cycle = make_task("aa-000001", Status::Doing, &["zz-999999"], "");
        a_cycle.depends.push(TaskId::parse("aa-000001").unwrap());
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_cycle,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Cycle);
        assert_eq!(
            w.cycle
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["aa-000001", "aa-000001"]
        );
    }

    #[test]
    fn unreadable_source_with_resolved_watch_stays_unknown() {
        let registry = Registry::default();
        let dec = "11111111-1111-4111-8111-111111111111";
        let res = "22222222-2222-4222-8222-222222222222";
        let owner = make_task_with_entries(
            "bb-000001",
            Status::Doing,
            &[],
            &format!(
                "{}\n{}",
                decision_entry_line(dec, "approval"),
                resolution_entry_line(res, dec, "accept")
            ),
        );
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[owner]);
        let park = dep_park(Some(AwaitedDecision {
            task: "bb-000001".into(),
            decision: dec.into(),
        }));
        let wait = eval
            .evaluate_unresolved_park(
                &registry,
                "aa-000001",
                &park,
                Some("checkout missing".into()),
            )
            .unwrap();
        assert_eq!(wait.state, WaitState::Unknown);
        assert!(wait.tasks.is_empty());
        let d = wait.decision.unwrap();
        assert_eq!(d.state, ItemWaitState::Met);
        assert_eq!(d.disposition, Some(ResolutionOutcome::Accept));
        assert_eq!(
            wait.diagnostics,
            vec![WaitDiagnostic::SourceUnreadable {
                task: "aa-000001".into(),
                worktree: "/wt/a".into(),
                detail: Some("checkout missing".into()),
            }]
        );
    }

    #[test]
    fn open_edge_traversal_stops_at_closed_and_finds_cycle_past_downstream_defects() {
        let registry = Registry::default();

        // A -> B -> C -> A with B open and C done (and dropped): no cycle
        for closed_status in [Status::Done, Status::Dropped] {
            let a = make_task("aa-000001", Status::Doing, &["bb-000001"], "");
            let b = make_task("bb-000001", Status::Todo, &["cc-000001"], "");
            let c = make_task("cc-000001", closed_status, &["aa-000001"], "");
            let mut eval = WaitEvaluator::new();
            eval.seed_scan(&registry, &[], &[a.clone(), b, c]);
            let w = eval
                .evaluate_park(&registry, &RecordAuthority::Registered, &a, &dep_park(None))
                .unwrap();
            assert_eq!(w.state, WaitState::Open);
            assert!(w.cycle.is_none());
            assert!(w.diagnostics.is_empty());
        }

        // Reopen C -> cycle A -> B -> C -> A
        let a = make_task("aa-000001", Status::Doing, &["bb-000001"], "");
        let b = make_task("bb-000001", Status::Todo, &["cc-000001"], "");
        let c = make_task("cc-000001", Status::Todo, &["aa-000001"], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a.clone(), b, c]);
        let w = eval
            .evaluate_park(&registry, &RecordAuthority::Registered, &a, &dep_park(None))
            .unwrap();
        assert_eq!(w.state, WaitState::Cycle);
        assert_eq!(
            w.cycle
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["aa-000001", "bb-000001", "cc-000001", "aa-000001"]
        );

        // Stale park on closed A with A -> B -> A short-circuits cycle_through
        let a_done = make_task("aa-000001", Status::Done, &["bb-000001"], "");
        let b_back = make_task("bb-000001", Status::Todo, &["aa-000001"], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a_done.clone(), b_back.clone()]);
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_done,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Open);
        assert!(w.cycle.is_none());

        // Worktree-only open A with A -> foreign B -> A (A absent from Registered)
        let a_wt = make_task("aa-000001", Status::Doing, &["bb-000001"], "");
        let mut eval = WaitEvaluator::new();
        let wt_auth = RecordAuthority::Checkout {
            prefix: "aa".into(),
            records: PathBuf::from("/wt/only"),
        };
        eval.seed_scan(&registry, &[], &[b_back]);
        let w = eval
            .evaluate_park(&registry, &wt_auth, &a_wt, &dep_park(None))
            .unwrap();
        assert_eq!(w.state, WaitState::Cycle);
        assert_eq!(
            w.cycle
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["aa-000001", "bb-000001", "aa-000001"]
        );

        // A -> B -> C -> B (downstream cycle on A, member cycle on B)
        let a_ds = make_task("aa-000001", Status::Doing, &["bb-000001"], "");
        let b_ds = make_task("bb-000001", Status::Todo, &["cc-000001"], "");
        let c_ds = make_task("cc-000001", Status::Todo, &["bb-000001"], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a_ds.clone(), b_ds.clone(), c_ds]);
        let wa = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_ds,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(wa.state, WaitState::Open);
        assert!(wa.cycle.is_none());
        assert_eq!(
            wa.diagnostics,
            vec![WaitDiagnostic::DownstreamCycle {
                path: vec![
                    TaskId::parse("bb-000001").unwrap(),
                    TaskId::parse("cc-000001").unwrap(),
                    TaskId::parse("bb-000001").unwrap(),
                ]
            }]
        );
        let wb = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &b_ds,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(wb.state, WaitState::Cycle);
        assert_eq!(
            wb.cycle
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["bb-000001", "cc-000001", "bb-000001"]
        );

        // A -> B -> missing C (downstream_unknown)
        let a_du = make_task("aa-000001", Status::Doing, &["bb-000001"], "");
        let b_du = make_task("bb-000001", Status::Todo, &["cc-999999"], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a_du.clone(), b_du.clone()]);
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_du,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Open);
        assert!(matches!(
            w.diagnostics.as_slice(),
            [WaitDiagnostic::DownstreamUnknown { task, .. }] if task.to_string() == "cc-999999"
        ));

        // A -> B -> missing C AND A -> E -> A still finds cycle A -> E -> A
        let a_both = make_task("aa-000001", Status::Doing, &["bb-000001", "ee-000001"], "");
        let e_back = make_task("ee-000001", Status::Todo, &["aa-000001"], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a_both.clone(), b_du, e_back]);
        let w = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_both,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w.state, WaitState::Cycle);
        assert_eq!(
            w.cycle
                .unwrap()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            vec!["aa-000001", "ee-000001", "aa-000001"]
        );

        // Non-dependency park: None without cycle, Some(Cycle) when in cycle
        let session_park = Park {
            reason: Some(Reason::Session),
            ..dep_park(None)
        };
        let a_ok = make_task("aa-000001", Status::Doing, &["bb-000002"], "");
        let b_ok = make_task("bb-000002", Status::Todo, &[], "");
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[a_ok.clone(), b_ok]);
        assert!(
            eval.evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_ok,
                &session_park
            )
            .is_none()
        );
        let mut eval2 = WaitEvaluator::new();
        eval2.seed_scan(
            &registry,
            &[],
            &[
                a_both.clone(),
                make_task("ee-000001", Status::Todo, &["aa-000001"], ""),
            ],
        );
        let w_sess = eval2
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &a_both,
                &session_park,
            )
            .unwrap();
        assert_eq!(w_sess.state, WaitState::Cycle);
    }

    #[test]
    fn decision_watch_states_and_dispositions() {
        let registry = Registry::default();
        let d1 = "11111111-1111-4111-8111-111111111111";
        let d2 = "22222222-2222-4222-8222-222222222222";
        let r1 = "33333333-3333-4333-8333-333333333333";

        // Open
        let open_owner = make_task_with_entries(
            "bb-000001",
            Status::Doing,
            &[d1],
            &decision_entry_line(d1, "question"),
        );
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[open_owner]);
        let wd = eval.evaluate_decision(
            &registry,
            &RecordAuthority::Registered,
            &AwaitedDecision {
                task: "bb-000001".into(),
                decision: d1.into(),
            },
        );
        assert_eq!(wd.state, ItemWaitState::Open);
        assert_eq!(wd.disposition, None);

        // All four resolution outcomes, including after owner closes
        for (kind, raw_out, expected) in [
            ("approval", "accept", ResolutionOutcome::Accept),
            ("approval", "decline", ResolutionOutcome::Decline),
            ("question", "reply", ResolutionOutcome::Reply),
            ("question", "withdraw", ResolutionOutcome::Withdraw),
        ] {
            let owner = make_task_with_entries(
                "bb-000002",
                Status::Done,
                &[],
                &format!(
                    "{}\n{}",
                    decision_entry_line(d1, kind),
                    resolution_entry_line(r1, d1, raw_out)
                ),
            );
            let mut eval = WaitEvaluator::new();
            eval.seed_scan(&registry, &[], &[owner]);
            let wd = eval.evaluate_decision(
                &registry,
                &RecordAuthority::Registered,
                &AwaitedDecision {
                    task: "bb-000002".into(),
                    decision: d1.into(),
                },
            );
            assert_eq!(wd.state, ItemWaitState::Met);
            assert_eq!(wd.disposition, Some(expected));
        }

        // Closed owner without resolution -> unknown (overtaken)
        let closed_unresolved = make_task_with_entries(
            "bb-000003",
            Status::Done,
            &[d1],
            &decision_entry_line(d1, "question"),
        );
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[closed_unresolved]);
        let wd = eval.evaluate_decision(
            &registry,
            &RecordAuthority::Registered,
            &AwaitedDecision {
                task: "bb-000003".into(),
                decision: d1.into(),
            },
        );
        assert_eq!(wd.state, ItemWaitState::Unknown);

        // Newer UUID resolved on owner does not satisfy watched old UUID
        let newer_only = make_task_with_entries(
            "bb-000004",
            Status::Doing,
            &[],
            &format!(
                "{}\n{}",
                decision_entry_line(d2, "approval"),
                resolution_entry_line(r1, d2, "accept")
            ),
        );
        let mut eval = WaitEvaluator::new();
        eval.seed_scan(&registry, &[], &[newer_only]);
        let wd = eval.evaluate_decision(
            &registry,
            &RecordAuthority::Registered,
            &AwaitedDecision {
                task: "bb-000004".into(),
                decision: d1.into(),
            },
        );
        assert_eq!(wd.state, ItemWaitState::Unknown);
    }

    #[test]
    fn cache_isolates_recorded_checkout_from_registered_authority() {
        let dir = tempfile::tempdir().unwrap();
        let reg_aa = dir.path().join("reg-aa");
        let wt_aa = dir.path().join("wt-aa");
        let reg_bb = dir.path().join("reg-bb");
        let _p_reg_aa = init_project(&reg_aa, "aa");
        let p_wt_aa = init_project(&wt_aa, "aa");
        let _p_reg_bb = init_project(&reg_bb, "bb");

        write_task_file(&reg_aa, "aa-000002", Status::Done, &[], "");
        write_task_file(&wt_aa, "aa-000002", Status::Todo, &[], "");
        write_task_file(&reg_bb, "bb-000001", Status::Todo, &[], "");

        // Register aa through a symlink to verify canonicalized config_dir classification.
        let link_aa = dir.path().join("link-aa");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&reg_aa, &link_aa).unwrap();
        #[cfg(not(unix))]
        let link_aa = reg_aa.clone();

        let mut projects = BTreeMap::new();
        projects.insert("aa".into(), link_aa.clone());
        projects.insert("bb".into(), reg_bb.clone());
        let registry = Registry {
            projects,
            ..Registry::default()
        };

        let p_reg_aa_opened = Project::open(&reg_aa).unwrap();
        assert_eq!(
            WaitEvaluator::authority_for(&registry, std::slice::from_ref(&p_reg_aa_opened), "aa"),
            RecordAuthority::Registered
        );
        assert_eq!(
            WaitEvaluator::authority_for(&registry, std::slice::from_ref(&p_wt_aa), "aa"),
            RecordAuthority::Checkout {
                prefix: "aa".into(),
                records: canonical_path(&wt_aa),
            }
        );

        let a_local = make_task("aa-000001", Status::Doing, &["aa-000002", "bb-000001"], "");
        let b_foreign = make_task("bb-000002", Status::Doing, &["aa-000002", "bb-000001"], "");

        let mut eval = WaitEvaluator::new();
        let wt_auth = eval.seed_checkout(
            &registry,
            &p_wt_aa,
            &[
                a_local.clone(),
                make_task("aa-000002", Status::Todo, &[], ""),
            ],
        );
        eval.seed_scan(&registry, &[], std::slice::from_ref(&b_foreign));

        let w_local = eval
            .evaluate_park(&registry, &wt_auth, &a_local, &dep_park(None))
            .unwrap();
        assert_eq!(w_local.tasks[0].id.to_string(), "aa-000002");
        assert_eq!(w_local.tasks[0].state, ItemWaitState::Open);
        assert_eq!(w_local.tasks[1].id.to_string(), "bb-000001");
        assert_eq!(w_local.tasks[1].state, ItemWaitState::Open);
        let reads_after_first = eval.stats().disk_reads;

        let w_foreign = eval
            .evaluate_park(
                &registry,
                &RecordAuthority::Registered,
                &b_foreign,
                &dep_park(None),
            )
            .unwrap();
        assert_eq!(w_foreign.tasks[0].id.to_string(), "aa-000002");
        assert_eq!(w_foreign.tasks[0].state, ItemWaitState::Met);
        assert_eq!(w_foreign.tasks[1].id.to_string(), "bb-000001");
        assert_eq!(w_foreign.tasks[1].state, ItemWaitState::Open);
        // bb-000001 was reused from Registered cache; only reg-aa/aa-000002 needed a disk read.
        assert_eq!(eval.stats().disk_reads, reads_after_first + 1);
        assert!(eval.stats().cache_hits >= 1);
    }
}
