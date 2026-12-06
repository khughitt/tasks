use super::ReadCtx;
use super::actions::{Actions, Observation};
use crate::error::{Error, Result};
use crate::membership::Membership;
use crate::model::{Task, TaskId};
use crate::output::{
    ActionExplanation, DependencyTreeNode, DependencyTreeOut, DependencyTreeState, Format,
    GoalWork, Output, TreeEdge, TreeNode, TreeOut,
};
use crate::palette::Rgb;
use crate::registry::Registry;
use std::collections::{HashMap, HashSet};

pub(super) fn prerequisites(
    mut ctx: ReadCtx,
    id: &str,
    all: bool,
    format: Format,
) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, id)?;
    let [project] = ctx.scope.projects() else {
        unreachable!("a tree rooted at an id has one project in scope");
    };
    let prefix = ctx.registry.canonical_prefix(&project.prefix).to_owned();
    if id.prefix != prefix {
        return Err(Error::TaskNotFound(id.to_string()));
    }
    let color = project.color;
    let mut tasks = ctx.scan_mixed()?;
    let mut tree = PrerequisiteTree {
        projects: Membership::new(&ctx.registry, std::slice::from_ref(&prefix), &tasks),
        registry: &ctx.registry,
        prefix,
        color,
        all,
        expanded: HashSet::new(),
    };
    let task = tree
        .resolve(&id)?
        .ok_or_else(|| Error::TaskNotFound(id.to_string()))?;
    let mut root = tree.visit(task, None)?;
    for warning in tree.projects.take_warnings() {
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    if format == Format::Pretty
        && let Some(root) = &mut root
    {
        let mut projects = ctx.scope.projects().to_vec();
        for (project, mut foreign) in tree.projects.into_foreign_scans() {
            projects.push(project);
            tasks.append(&mut foreign);
        }
        let prefixes: Vec<_> = projects
            .iter()
            .map(|project| project.prefix.clone())
            .collect();
        let now = crate::time::parse(&crate::time::now())?;
        let mut claims = crate::claims::ClaimSnapshot::load_at(prefixes.iter(), now)?;
        claims.observe_resolved_parks(&tasks);
        claims.evaluate_park_validities(&ctx.registry, &crate::claims::hostname());
        let hierarchy = crate::hierarchy::view_of(&tasks, &prefixes, &ctx.registry);
        let mut actions = Actions::new(
            Observation {
                registry: &ctx.registry,
                host: &ctx.host,
                projects: &projects,
                scan: &tasks,
                claims: &claims,
                now,
            },
            &hierarchy,
        );
        explain_rows(root, &hierarchy, &mut actions, &mut HashMap::new());
    }
    Ok(Output::DependencyTree(DependencyTreeOut {
        root,
        warnings: ctx.warnings,
    }))
}

fn explain_rows(
    node: &mut DependencyTreeNode,
    hierarchy: &crate::hierarchy::HierarchyView<'_>,
    actions: &mut Actions<'_>,
    seen: &mut HashMap<TaskId, Vec<ActionExplanation>>,
) {
    if matches!(node.state, DependencyTreeState::Unresolved) {
        return;
    }
    node.execution = seen
        .entry(node.id.clone())
        .or_insert_with(|| {
            let task = hierarchy
                .get(&node.id)
                .expect("resolved row came from captured scan");
            actions.explain_execution(task)
        })
        .clone();
    if let DependencyTreeState::Expanded { children, .. } = &mut node.state {
        for child in children {
            explain_rows(child, hierarchy, actions, seen);
        }
    }
}

struct PrerequisiteTree<'a> {
    projects: Membership<'a>,
    registry: &'a Registry,
    prefix: String,
    color: Option<Rgb>,
    all: bool,
    expanded: HashSet<TaskId>,
}

impl PrerequisiteTree<'_> {
    fn resolve(&mut self, canonical: &TaskId) -> Result<Option<Task>> {
        crate::dependency::resolve_canonical(self.registry, canonical, |id| {
            self.projects.lookup_scanned_canonical(id)
        })
    }

    fn color(&self, prefix: &str) -> Option<Rgb> {
        if prefix == self.prefix {
            self.color
        } else {
            self.projects.scanned_color(prefix)
        }
    }

    fn visit(&mut self, task: Task, edge: Option<TreeEdge>) -> Result<Option<DependencyTreeNode>> {
        if !self.all && !task.status.is_open() {
            return Ok(None);
        }
        let id = self.registry.canonical_id(&task.id);
        let project_color = self.color(&id.prefix);
        let state = if self.expanded.insert(id.clone()) {
            let mut children = Vec::new();
            let mut local_children = self.projects.children_scanned_canonical(&id)?;
            local_children.sort_by(crate::query::ready_order);
            for child in local_children {
                children.extend(self.visit(child, Some(TreeEdge::Child))?);
            }
            for dependency in &task.depends {
                let target = self.registry.canonical_id(dependency);
                if let Some(record) = self.resolve(&target)? {
                    children.extend(self.visit(record, Some(TreeEdge::Dependency))?);
                } else {
                    children.push(DependencyTreeNode {
                        project_color: self.color(&target.prefix),
                        id: target,
                        edge: Some(TreeEdge::Dependency),
                        state: DependencyTreeState::Unresolved,
                        execution: Vec::new(),
                    });
                }
            }
            DependencyTreeState::Expanded {
                title: task.title,
                status: task.status,
                children,
            }
        } else {
            DependencyTreeState::Reference {
                title: task.title,
                status: task.status,
            }
        };
        Ok(Some(DependencyTreeNode {
            id,
            edge,
            state,
            project_color,
            execution: Vec::new(),
        }))
    }
}

pub(super) fn populate_tree_goal_work(
    nodes: &mut [TreeNode],
    hierarchy: &crate::hierarchy::HierarchyView<'_>,
    registry: &Registry,
    membership: &mut Membership<'_>,
) -> Result<()> {
    for node in nodes {
        let parsed = TaskId::parse(&node.summary.id).expect("summary id is valid");
        let canonical = registry.canonical_id(&parsed);
        let task = hierarchy
            .get(&canonical)
            .expect("tree node came from captured hierarchy");
        node.summary.goal_work = GoalWork::of(task, node.summary.child_count, membership)?;
        populate_tree_goal_work(&mut node.children, hierarchy, registry, membership)?;
    }
    Ok(())
}

/// One forest per project in scope, concatenated in scope order. The forest builder
/// sorts every root globally, so a single run over the union would interleave projects
/// (docs/task-model.md). With an id the scope is a single project -- the one its prefix names,
/// resolved by `open_id_read_ctx`, since `--all-projects` and an id are a clap conflict --
/// so that project's scan is checked for it.
pub fn run(mut ctx: ReadCtx, id: Option<String>, all: bool, format: Format) -> Result<Output> {
    let root = id
        .as_deref()
        .map(|id| super::parse_id(&ctx.registry, &ctx.shorthand, id))
        .transpose()?;
    let now = crate::time::parse(&crate::time::now())?;
    let mut nodes = Vec::new();
    let mut captured = Vec::new();
    let mut opened = Vec::new();
    let mut projects = Vec::new();
    let (per_project, unsupported) = ctx.scope.scan_each_mixed()?;
    for future in unsupported {
        let warning = future.warning();
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    for (project, tasks) in per_project {
        let start = captured.len();
        opened.push(project.prefix.clone());
        captured.extend(tasks);
        projects.push((project.prefix.clone(), start..captured.len()));
    }
    let registry = ctx.registry.clone();
    let mut membership =
        (format == Format::Pretty).then(|| Membership::new(&registry, &opened, &captured));
    let hierarchy = match &membership {
        Some(membership) => membership.hierarchy_view(&captured, &opened),
        None => crate::hierarchy::view_of(&captured, &opened, &registry),
    };
    // Activity sees cross-project edges, while each forest keeps its project ordering.
    let activity = crate::activity::ActivityIndex::of_scan(&captured, &registry, now);
    for (prefix, range) in projects {
        let tasks = &captured[range];
        if let Some(root) = &root {
            let canonical_root = registry.canonical_id(root);
            let canonical_prefix = registry.canonical_prefix(&prefix);
            if canonical_root.prefix != canonical_prefix || hierarchy.get(&canonical_root).is_none()
            {
                return Err(Error::TaskNotFound(root.to_string()));
            }
        }
        let deps = super::list::review_deps(&mut ctx, tasks)?;
        nodes.extend(crate::hierarchy::forest(
            tasks,
            &hierarchy,
            &deps,
            root.as_ref(),
            all,
            crate::hierarchy::Shelved::UnderShownParent,
            None,
            &registry,
            now,
        ));
    }
    if let Some(membership) = &mut membership {
        populate_tree_goal_work(&mut nodes, &hierarchy, &registry, membership)?;
        for warning in membership.take_warnings() {
            if !ctx.warnings.contains(&warning) {
                ctx.warnings.push(warning);
            }
        }
    }
    let colors = ctx.project_colors();
    let mut out = Output::Tree(TreeOut {
        nodes,
        warnings: ctx.warnings,
    });
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}
