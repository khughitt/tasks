//! Capture reachable open records, keeping every relationship for reverse attribution.

use crate::dependency::{self, Verdict};
use crate::error::Result;
use crate::membership::Membership;
use crate::model::{Status, Task, TaskId};
use crate::output::{ActionEvidence, FrontierEdge, FrontierEdgeKind as Kind};
use crate::registry::Registry;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Graph {
    pub tasks: Vec<Task>,
    pub edges: Vec<FrontierEdge>,
    pub gaps: Vec<(TaskId, ActionEvidence)>,
    pub closed: BTreeSet<TaskId>,
}

enum Visit {
    Enter(Box<Task>),
    Leave(TaskId),
}

pub(super) fn resolve(
    registry: &Registry,
    projects: &mut Membership<'_>,
    id: &TaskId,
) -> Result<Option<Task>> {
    dependency::resolve_canonical(registry, id, |hop| projects.lookup_scanned_canonical(hop))
}

pub(super) fn capture(
    registry: &Registry,
    projects: &mut Membership<'_>,
    root: Task,
) -> Result<Graph> {
    let mut graph = Graph::default();
    if !root.status.is_open() {
        return Ok(graph);
    }
    let mut edges = BTreeMap::<(TaskId, TaskId), BTreeSet<Kind>>::new();
    let mut expanded = BTreeSet::new();
    let mut parents = BTreeSet::new();
    let mut finished = Vec::new();
    let mut connectors = BTreeSet::new();
    let mut visits = vec![Visit::Enter(Box::new(root))];

    while let Some(visit) = visits.pop() {
        let task = match visit {
            Visit::Leave(id) => {
                finished.push(id);
                continue;
            }
            Visit::Enter(task) => task,
        };
        let id = registry.canonical_id(&task.id);
        if !expanded.insert(id.clone()) {
            continue;
        }
        // A decayed prerequisite is a closed connector: its waiter explains it, and
        // nothing below it is on this frontier until it is revived.
        if crate::decayed::is_decayed(&task) {
            graph.closed.insert(id.clone());
            connectors.insert(id);
            continue;
        }

        visits.push(Visit::Leave(id.clone()));
        for child in projects.children_scanned_canonical(&id)? {
            if child.status.is_open() || child.status == Status::Done {
                let target = registry.canonical_id(&child.id);
                edges
                    .entry((id.clone(), target))
                    .or_default()
                    .insert(Kind::Child);
                visits.push(Visit::Enter(Box::new(child)));
            }
        }

        let dependencies = if task.status.is_open() {
            task.depends.as_slice()
        } else {
            &[]
        };
        for (kind, targets) in [
            (Kind::Piece, task.pieces.as_slice()),
            (Kind::Dependency, dependencies),
        ] {
            for stored in targets {
                let canonical = registry.canonical_id(stored);
                let found = resolve(registry, projects, &canonical)?;
                match dependency::verdict(found.as_ref()) {
                    Verdict::Satisfied => {
                        if kind == Kind::Piece
                            && let Some(done) = found.filter(|task| task.status == Status::Done)
                        {
                            let target = registry.canonical_id(&done.id);
                            edges
                                .entry((id.clone(), target))
                                .or_default()
                                .insert(Kind::Piece);
                            visits.push(Visit::Enter(Box::new(done)));
                        }
                    }
                    Verdict::Unresolved => {
                        edges
                            .entry((id.clone(), canonical.clone()))
                            .or_default()
                            .insert(kind);
                        let code = if kind == Kind::Piece {
                            "member_unknown"
                        } else {
                            "dependency_unknown"
                        };
                        graph.gaps.push((
                            id.clone(),
                            ActionEvidence {
                                code,
                                evidence: json!({"task": canonical}),
                            },
                        ));
                    }
                    Verdict::Open => {
                        let record = found.expect("open verdict has a record");
                        let target = registry.canonical_id(&record.id);
                        edges
                            .entry((id.clone(), target.clone()))
                            .or_default()
                            .insert(kind);
                        if kind == Kind::Dependency
                            && let Some(stored_parent) = &record.parent
                            && parents.insert(target.clone())
                        {
                            let parent = registry.canonical_id(stored_parent);
                            match resolve(registry, projects, &parent)? {
                                Some(parent) => {
                                    let parent = registry.canonical_id(&parent.id);
                                    edges
                                        .entry((parent, target))
                                        .or_default()
                                        .insert(Kind::ParentContext);
                                }
                                None => graph.gaps.push((
                                    target,
                                    ActionEvidence {
                                        code: "parent_unknown",
                                        evidence: json!({"task": parent}),
                                    },
                                )),
                            }
                        }
                        visits.push(Visit::Enter(Box::new(record)));
                    }
                }
            }
        }
        if task.status.is_open() {
            graph.tasks.push(*task);
        } else {
            graph.closed.insert(id);
        }
    }

    graph.edges = edges
        .into_iter()
        .map(|((from, to), kinds)| FrontierEdge { from, to, kinds })
        .collect();
    graph.finish(&finished, connectors, registry);
    Ok(graph)
}

impl Graph {
    /// `connectors` are closed nodes kept whatever lies below them (a decayed
    /// prerequisite, whose waiter names it).
    fn finish(&mut self, finished: &[TaskId], connectors: BTreeSet<TaskId>, registry: &Registry) {
        let paths = Paths::new(&self.edges, BTreeSet::new(), &self.closed);
        self.gaps.extend(paths.cycles(finished));

        // Effective membership crosses done subgoals. Keep those connectors
        // only along paths to open work or a structural gap.
        let mut required: BTreeSet<_> = self
            .gaps
            .iter()
            .map(|(id, _)| id)
            .filter(|id| self.closed.contains(*id))
            .cloned()
            .chain(connectors.iter().cloned())
            .collect();
        let mut pending: Vec<_> = self
            .tasks
            .iter()
            .map(|task| registry.canonical_id(&task.id))
            .chain(self.gaps.iter().map(|(id, _)| id.clone()))
            .chain(connectors)
            .collect();
        while let Some(id) = pending.pop() {
            for edge in paths.incoming.get(&id).into_iter().flatten() {
                if self.closed.contains(&edge.from) && required.insert(edge.from.clone()) {
                    pending.push(edge.from.clone());
                }
            }
        }
        let irrelevant = |id: &TaskId| self.closed.contains(id) && !required.contains(id);
        self.edges.retain_mut(|edge| {
            if irrelevant(&edge.from) || irrelevant(&edge.to) {
                edge.kinds.retain(|kind| *kind == Kind::ParentContext);
            }
            !edge.kinds.is_empty()
        });
        self.closed.retain(|id| required.contains(id));
    }
}

pub(super) type Impact = (Vec<TaskId>, Vec<TaskId>);

pub(super) struct Paths<'a> {
    incoming: BTreeMap<&'a TaskId, Vec<&'a FrontierEdge>>,
    parents: BTreeMap<&'a TaskId, &'a TaskId>,
    goals: BTreeSet<TaskId>,
    closed: &'a BTreeSet<TaskId>,
}

impl<'a> Paths<'a> {
    pub fn new(
        edges: &'a [FrontierEdge],
        goals: BTreeSet<TaskId>,
        closed: &'a BTreeSet<TaskId>,
    ) -> Self {
        let mut incoming = BTreeMap::<_, Vec<_>>::new();
        let mut parents = BTreeMap::new();
        for edge in edges {
            let context = edge.kinds.contains(&Kind::ParentContext);
            if context {
                parents.insert(&edge.to, &edge.from);
            }
            if edge.kinds.len() > usize::from(context) {
                incoming.entry(&edge.to).or_default().push(edge);
            }
        }
        Self {
            incoming,
            parents,
            goals,
            closed,
        }
    }

    /// Visit the reversed graph in decreasing DFS finish order to identify every
    /// member of each cycle, including paths that rejoined an already visited node.
    fn cycles(&self, finished: &[TaskId]) -> Vec<(TaskId, ActionEvidence)> {
        let mut assigned = BTreeSet::new();
        let mut gaps = Vec::new();
        for id in finished.iter().rev() {
            if !assigned.insert(id) {
                continue;
            }
            let mut component = BTreeSet::from([id]);
            let mut pending = vec![id];
            let mut self_loop = false;
            while let Some(target) = pending.pop() {
                for edge in self.incoming.get(target).into_iter().flatten() {
                    self_loop |= edge.from == edge.to;
                    if assigned.insert(&edge.from) {
                        component.insert(&edge.from);
                        pending.push(&edge.from);
                    }
                }
            }
            if self_loop || component.len() > 1 {
                let subject = *component.first().expect("the component contains its seed");
                gaps.push((
                    subject.clone(),
                    ActionEvidence {
                        code: "cycle",
                        evidence: json!({"tasks": component}),
                    },
                ));
            }
        }
        gaps
    }

    pub fn impact(&self, subject: &TaskId) -> Impact {
        let mut seen = BTreeSet::from([subject]);
        let mut goals = BTreeSet::new();
        let mut affected = BTreeSet::new();
        let mut pending = vec![subject];
        while let Some(target) = pending.pop() {
            for edge in self.incoming.get(target).into_iter().flatten() {
                if edge.kinds.contains(&Kind::Dependency)
                    && let Some(&parent) = self.parents.get(target)
                    && parent != subject
                {
                    goals.insert(parent);
                }
                if seen.insert(&edge.from) {
                    if self.goals.contains(&edge.from) {
                        goals.insert(&edge.from);
                    } else if !self.closed.contains(&edge.from) {
                        affected.insert(&edge.from);
                    }
                    pending.push(&edge.from);
                }
            }
        }
        (
            affected.into_iter().cloned().collect(),
            goals.into_iter().cloned().collect(),
        )
    }
}
