use super::ReadCtx;
use super::actions::{Actions, Observation};
use super::select::{SelectionFields, SelectionOrder, projected_tree_order, select_tasks};
use crate::claims::ClaimSnapshot;
use crate::cli::FilterArgs;
use crate::error::{Error, Result};
use crate::filter::TaskFilter;
use crate::forest::{exact_forest, parent_keys};
use crate::hierarchy::HierarchyView;
use crate::membership::Membership;
use crate::model::{Task, TaskId};
use crate::output::{
    ActionExplanation, DependencyTreeNode, DependencyTreeOut, DependencyTreeState, Format,
    GoalWork, Output, TaskSummary, TreeEdge, TreeLayout, TreeNode, TreeOut,
};
use crate::palette::Rgb;
use crate::registry::Registry;
use crate::review::Deps;
use crate::when::TimeMode;
use std::collections::{BTreeMap, HashMap, HashSet};
use time::OffsetDateTime;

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
        // A decayed prerequisite still holds its waiter, so it stays with what lies
        // below it; a decayed child is closed like any other.
        let holds = matches!(edge, Some(TreeEdge::Dependency)) && crate::decayed::is_decayed(&task);
        if !self.all && !task.status.is_open() && !holds {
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
pub fn run(
    ctx: ReadCtx,
    id: Option<String>,
    all: bool,
    format: Format,
    args: FilterArgs,
    statuses: &[String],
) -> Result<Output> {
    tree_at(
        ctx,
        id,
        all,
        format,
        args,
        statuses,
        OffsetDateTime::now_utc(),
    )
}

pub(super) fn tree_at(
    mut ctx: ReadCtx,
    id: Option<String>,
    all: bool,
    format: Format,
    args: FilterArgs,
    statuses: &[String],
    now: OffsetDateTime,
) -> Result<Output> {
    let filter = TaskFilter::parse(&args, statuses, &ctx.registry, &ctx.shorthand, now)?;
    let pool = filter.validate_time_mode(TimeMode::List)?;
    let filtered = !filter.is_empty();
    let root = id
        .as_deref()
        .map(|id| super::parse_id(&ctx.registry, &ctx.shorthand, id))
        .transpose()?;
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
    if filtered {
        let subtree = root
            .as_ref()
            .map(|root| {
                if hierarchy.get(root).is_none() {
                    return Err(Error::TaskNotFound(root.to_string()));
                }
                let mut ids: HashSet<_> = hierarchy
                    .descendants(root)
                    .into_iter()
                    .map(|task| registry.canonical_id(&task.id))
                    .collect();
                ids.insert(root.clone());
                Ok(ids)
            })
            .transpose()?;
        let evidence = projects
            .iter()
            .map(|(_, range)| super::select::review_deps(&mut ctx, &captured[range.clone()]))
            .collect::<Result<Vec<_>>>()?;
        let claims = ClaimSnapshot::default();
        let mut selected: BTreeMap<String, Vec<SelectedRow<'_>>> = BTreeMap::new();
        for ((_, range), deps) in projects.into_iter().zip(&evidence) {
            let candidates = captured[range].iter().filter(|task| {
                (all || pool.includes(task.status, !statuses.is_empty() || task.status.is_open()))
                    && subtree
                        .as_ref()
                        .is_none_or(|ids| ids.contains(&registry.canonical_id(&task.id)))
            });
            let fields = SelectionFields {
                hierarchy: &hierarchy,
                deps,
                claims: &claims,
                registry: &registry,
                now,
            };
            let mut supplied = BTreeMap::<_, Vec<_>>::new();
            for task in select_tasks(
                &fields,
                candidates,
                &filter,
                None,
                SelectionOrder::Ready,
                None,
                |_| Ok(()),
            )? {
                supplied
                    .entry(registry.canonical_id(&task.id).prefix)
                    .or_default()
                    .push((task, deps));
            }
            for (prefix, rows) in supplied {
                let section = selected.entry(prefix).or_default();
                if section.is_empty() {
                    *section = rows;
                } else {
                    *section = merge_selected(std::mem::take(section), rows, &registry);
                }
            }
        }
        for rows in selected.into_values() {
            nodes.extend(filtered_nodes(
                &rows,
                &hierarchy,
                &registry,
                now,
                membership.as_mut(),
            )?);
        }
    } else {
        for (prefix, range) in projects {
            let tasks = &captured[range];
            if let Some(root) = &root {
                let canonical_root = registry.canonical_id(root);
                let canonical_prefix = registry.canonical_prefix(&prefix);
                if canonical_root.prefix != canonical_prefix
                    || hierarchy.get(&canonical_root).is_none()
                {
                    return Err(Error::TaskNotFound(root.to_string()));
                }
            }
            let deps = super::select::review_deps(&mut ctx, tasks)?;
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
    }
    if let Some(membership) = &mut membership {
        if !filtered {
            populate_tree_goal_work(&mut nodes, &hierarchy, &registry, membership)?;
        }
        for warning in membership.take_warnings() {
            if !ctx.warnings.contains(&warning) {
                ctx.warnings.push(warning);
            }
        }
    }
    let colors = ctx.project_colors();
    let mut out = Output::Tree(TreeOut {
        layout: if filtered {
            TreeLayout::Filtered
        } else {
            TreeLayout::Ordinary
        },
        nodes,
        warnings: ctx.warnings,
    });
    out.paint_projects(&colors);
    out.paint_activity(&activity);
    Ok(out)
}

type SelectedRow<'a> = (&'a Task, &'a Deps);

/// A displaced ID can join a canonical partition from a different supplying checkout.
fn merge_selected<'a>(
    a: Vec<SelectedRow<'a>>,
    b: Vec<SelectedRow<'a>>,
    registry: &Registry,
) -> Vec<SelectedRow<'a>> {
    let mut merged = Vec::with_capacity(a.len() + b.len());
    let mut a = a.into_iter().peekable();
    let mut b = b.into_iter().peekable();
    while let (Some(left), Some(right)) = (a.peek(), b.peek()) {
        let next = if projected_tree_order(left.0, right.0, registry).is_gt() {
            b.next()
        } else {
            a.next()
        };
        merged.extend(next);
    }
    merged.extend(a);
    merged.extend(b);
    merged
}

fn filtered_nodes(
    rows: &[SelectedRow<'_>],
    hierarchy: &HierarchyView<'_>,
    registry: &Registry,
    now: OffsetDateTime,
    mut membership: Option<&mut Membership<'_>>,
) -> Result<Vec<TreeNode>> {
    let keys = parent_keys(rows.iter().map(|&(task, _)| task), registry)?;
    let forest = exact_forest(&keys);
    let mut summarize = |rank: usize| -> Result<TaskSummary> {
        let (task, deps) = rows[rank];
        let mut summary = TaskSummary::of(task, hierarchy, deps, None, registry, now);
        if let Some(membership) = &mut membership {
            summary.goal_work = GoalWork::of(task, summary.child_count, membership)?;
        }
        Ok(summary)
    };

    fn build(
        rank: usize,
        children: &[Vec<usize>],
        summarize: &mut impl FnMut(usize) -> Result<TaskSummary>,
    ) -> Result<TreeNode> {
        Ok(TreeNode {
            summary: summarize(rank)?,
            children: children[rank]
                .iter()
                .map(|&rank| build(rank, children, summarize))
                .collect::<Result<_>>()?,
        })
    }

    forest
        .roots
        .iter()
        .map(|&rank| build(rank, &forest.children, &mut summarize))
        .collect()
}
