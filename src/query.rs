mod graph_style;

use crate::activity::ActivityParts;
use crate::error::{Error, Result};
use crate::model::{Size, Status, Task, TaskId};
use crate::output::DateColumn;
use crate::palette::Rgb;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write as _;
use time::OffsetDateTime;

/// Depth-first search for a cycle reachable from `start`.
pub fn find_cycle(
    start: &TaskId,
    edges: &dyn Fn(&TaskId) -> Result<Option<Vec<TaskId>>>,
) -> Result<Option<Vec<TaskId>>> {
    fn visit(
        node: &TaskId,
        edges: &dyn Fn(&TaskId) -> Result<Option<Vec<TaskId>>>,
        path: &mut Vec<TaskId>,
        done: &mut HashSet<TaskId>,
    ) -> Result<Option<Vec<TaskId>>> {
        if let Some(position) = path.iter().position(|item| item == node) {
            let mut cycle = path[position..].to_vec();
            cycle.push(node.clone());
            return Ok(Some(cycle));
        }
        if done.contains(node) {
            return Ok(None);
        }
        let dependencies = edges(node)?.ok_or_else(|| Error::UnresolvableId(node.to_string()))?;
        path.push(node.clone());
        for dependency in &dependencies {
            if let Some(cycle) = visit(dependency, edges, path, done)? {
                return Ok(Some(cycle));
            }
        }
        path.pop();
        done.insert(node.clone());
        Ok(None)
    }

    visit(start, edges, &mut Vec::new(), &mut HashSet::new())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GraphFormat {
    Mermaid,
    Dot,
}

impl GraphFormat {
    pub const ALL: [GraphFormat; 2] = [GraphFormat::Mermaid, GraphFormat::Dot];

    pub fn parse(value: &str) -> Result<GraphFormat> {
        match value {
            "mermaid" => Ok(GraphFormat::Mermaid),
            "dot" => Ok(GraphFormat::Dot),
            other => Err(Error::Validation(format!(
                "unknown graph format {other:?}; use mermaid or dot"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            GraphFormat::Mermaid => "mermaid",
            GraphFormat::Dot => "dot",
        }
    }
}

fn node_label(task: &Task) -> String {
    let size = task.size.map(Size::as_str).unwrap_or("-");
    format!(
        "{} P{} {} {}: {}",
        task.id,
        task.priority,
        size,
        task.status.as_str(),
        task.title
    )
}

fn mermaid_escape(value: &str) -> String {
    value.replace('#', "#35;").replace('"', "#quot;")
}

fn dot_escape(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Activity inputs for styled graph exports: the project's base color (or `None`
/// for the neutral `#808080` fallback) and a per-task lookup for split activity bytes.
#[derive(Clone, Copy)]
pub(crate) struct GraphActivity<'a> {
    pub(crate) base: Option<Rgb>,
    pub(crate) parts: &'a dyn Fn(&TaskId) -> Option<ActivityParts>,
}

/// Renders dependencies in work-flow direction: dependency to dependent.
pub(crate) fn render_graph(
    tasks: &[Task],
    format: GraphFormat,
    activity: Option<GraphActivity<'_>>,
) -> Result<String> {
    let shown: HashSet<&TaskId> = tasks.iter().map(|task| &task.id).collect();
    let table = activity.as_ref().map(|a| graph_style::styles(a.base));
    let mut rendered = String::new();
    match format {
        GraphFormat::Mermaid => {
            rendered.push_str("graph TD\n");
            let mut used = [[false; 3]; 4];
            for task in tasks {
                let id = task.id.to_string().replace('-', "_");
                let label = mermaid_escape(&node_label(task));
                if let Some(act) = &activity {
                    let parts = (act.parts)(&task.id).ok_or_else(|| {
                        Error::Validation(format!(
                            "missing activity score for visible task {}",
                            task.id
                        ))
                    })?;
                    let (i, j) = graph_style::levels(parts);
                    used[i][j] = true;
                    let _ = writeln!(rendered, "  {id}[\"{label}\"]:::a{i}{j}");
                } else {
                    let _ = writeln!(rendered, "  {id}[\"{label}\"]");
                }
            }
            for task in tasks {
                for dependency in task.depends.iter().filter(|id| shown.contains(id)) {
                    let _ = writeln!(
                        rendered,
                        "  {} --> {}",
                        dependency.to_string().replace('-', "_"),
                        task.id.to_string().replace('-', "_")
                    );
                }
            }
            if let Some(table) = table {
                let stroke = graph_style::hex(graph_style::BORDER);
                for (i, row) in table.iter().enumerate() {
                    for (j, style) in row.iter().enumerate() {
                        if used[i][j] {
                            let weight = if style.bold { "bold" } else { "normal" };
                            let _ = writeln!(
                                rendered,
                                "  classDef a{i}{j} fill:{},color:{},stroke:{stroke},stroke-width:{}px,font-weight:{weight}",
                                graph_style::hex(style.fill),
                                graph_style::hex(style.ink),
                                style.width
                            );
                        }
                    }
                }
            }
        }
        GraphFormat::Dot => {
            rendered.push_str("digraph tasks {\n  rankdir=TB;\n");
            let stroke = graph_style::hex(graph_style::BORDER);
            for task in tasks {
                let label = dot_escape(&node_label(task));
                if let (Some(act), Some(table)) = (&activity, &table) {
                    let parts = (act.parts)(&task.id).ok_or_else(|| {
                        Error::Validation(format!(
                            "missing activity score for visible task {}",
                            task.id
                        ))
                    })?;
                    let (i, j) = graph_style::levels(parts);
                    let style = table[i][j];
                    let font = if style.bold {
                        "Helvetica-Bold"
                    } else {
                        "Helvetica"
                    };
                    let _ = writeln!(
                        rendered,
                        "  \"{}\" [label=\"{label}\",style=filled,fillcolor=\"{}\",fontcolor=\"{}\",fontname=\"{font}\",color=\"{stroke}\",penwidth={}];",
                        task.id,
                        graph_style::hex(style.fill),
                        graph_style::hex(style.ink),
                        style.width
                    );
                } else {
                    let _ = writeln!(rendered, "  \"{}\" [label=\"{label}\"];", task.id);
                }
            }
            for task in tasks {
                for dependency in task.depends.iter().filter(|id| shown.contains(id)) {
                    let _ = writeln!(rendered, "  \"{}\" -> \"{}\";", dependency, task.id);
                }
            }
            rendered.push_str("}\n");
        }
    }
    Ok(rendered)
}

/// An open `todo` or a recurrence that has come back around: the pool `ready` draws from
/// before the deferral gate (periodic).
pub fn is_candidate(task: &Task, now: OffsetDateTime) -> bool {
    task.status == Status::Todo || crate::periodic::is_due(task, now)
}

/// Eligible to be worked on now (defer): a candidate that no deferral is holding.
pub fn is_actionable(task: &Task, now: OffsetDateTime) -> bool {
    is_candidate(task, now) && !crate::defer::is_deferred(task, now)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness {
    Ready,
    Deferred,
    Not,
}

/// `lookup` returns Some(closed?) for a reachable dependency, None if unreachable.
/// A goal (a task with children, or a lane) is not work, and is never ready.
pub fn readiness(
    task: &Task,
    goal: bool,
    lookup: &dyn Fn(&TaskId) -> Option<bool>,
    now: OffsetDateTime,
) -> Readiness {
    if !is_candidate(task, now)
        || goal
        || crate::decisions::holds_execution(task).is_some()
        || !task.depends.iter().all(|d| lookup(d) == Some(true))
    {
        Readiness::Not
    } else if is_actionable(task, now) {
        Readiness::Ready
    } else {
        Readiness::Deferred
    }
}

/// What a picker found: the tasks it may hand out, the ones a deferral held back, and the
/// ones a paused lane kept out (docs/user-guide.md). `paused` holds only work that passed
/// the picker's own dependency, defer, claim, and park checks; the caller applies its
/// session gates to it before counting.
#[derive(Default)]
pub struct Picked {
    pub tasks: Vec<Task>,
    pub deferred: Vec<Task>,
    pub paused: Vec<Task>,
}

/// The one-line omission warning, or `None` when nothing was held back.
pub fn deferred_omission(deferred: &[Task]) -> Option<String> {
    let next = deferred.iter().filter_map(|task| task.defer).min()?;
    Some(format!(
        "{} deferred task{} omitted, next due {next}; `tasks list --deferred` shows them",
        deferred.len(),
        if deferred.len() == 1 { "" } else { "s" },
    ))
}

/// One warning per paused lane that kept work out, in lane id order.
pub fn paused_omissions(paused: &BTreeMap<TaskId, BTreeSet<TaskId>>) -> Vec<String> {
    paused
        .iter()
        .map(|(lane, hidden)| format!("{} task(s) hidden by paused lane {lane}", hidden.len()))
        .collect()
}

/// The order `list` prints in. `Priority` is the default (priority, updated desc, id);
/// the date keys put the most recent first, then id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Priority,
    Updated,
    Created,
}

impl SortKey {
    pub fn parse(value: &str) -> Result<SortKey> {
        match value {
            "priority" => Ok(SortKey::Priority),
            "updated" => Ok(SortKey::Updated),
            "created" => Ok(SortKey::Created),
            other => Err(Error::Validation(format!(
                "unknown sort key {other:?}; expected priority, updated, or created"
            ))),
        }
    }

    /// The date a row shows when listed in this order: the one being sorted on, or the
    /// last activity when the order is not a date.
    pub fn date_column(self) -> DateColumn {
        match self {
            SortKey::Created => DateColumn::Created,
            SortKey::Priority | SortKey::Updated => DateColumn::Updated,
        }
    }
}

pub fn list_order(a: &Task, b: &Task) -> std::cmp::Ordering {
    a.priority
        .cmp(&b.priority)
        .then_with(|| b.updated.cmp(&a.updated))
        .then_with(|| a.id.cmp(&b.id))
}

pub(crate) fn list_sort_order(a: &Task, b: &Task, key: SortKey) -> Ordering {
    match key {
        SortKey::Priority => list_order(a, b),
        SortKey::Updated => b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)),
        SortKey::Created => b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)),
    }
}

/// Inverse relation rows (`show`'s dependents and followers): ready order, one row per
/// canonical id, the first copy in scan order winning ties.
pub fn ready_unique<'a>(
    registry: &crate::registry::Registry,
    mut rows: Vec<&'a Task>,
) -> Vec<&'a Task> {
    rows.sort_by(|a, b| ready_order(a, b));
    let mut seen = BTreeSet::new();
    rows.retain(|task| seen.insert(registry.canonical_id(&task.id)));
    rows
}

pub fn ready_order(a: &Task, b: &Task) -> Ordering {
    ready_rank(a, b).then_with(|| a.id.cmp(&b.id))
}

pub(crate) fn ready_rank(a: &Task, b: &Task) -> Ordering {
    a.priority
        .cmp(&b.priority)
        .then_with(|| match (a.size, b.size) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        })
        .then_with(|| a.created.cmp(&b.created))
}

pub fn sort_ready(tasks: &mut [Task]) {
    tasks.sort_by(ready_order);
}

/// The order `list --periodic` prints in (docs/user-guide.md): unanchored due-now first,
/// then anchored records by due date ascending, then everything with no pending
/// recurrence. Id breaks ties inside each group.
pub(crate) fn periodic_order(a: &Task, b: &Task, now: OffsetDateTime) -> Ordering {
    fn key(task: &Task, now: OffsetDateTime) -> (u8, Option<OffsetDateTime>) {
        match (
            crate::periodic::due(task),
            crate::periodic::is_due(task, now),
        ) {
            (None, true) => (0, None),
            (Some(due), _) => (1, Some(due)),
            (None, false) => (2, None),
        }
    }
    key(a, now).cmp(&key(b, now)).then_with(|| a.id.cmp(&b.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn t(id: &str, status: Status, priority: u8, size: Option<Size>, deps: &[&str]) -> Task {
        Task {
            format: 1,
            open_decisions: Vec::new(),
            entries: Vec::new(),
            note_archives: Vec::new(),
            wake_on: Vec::new(),
            id: TaskId::parse(id).unwrap(),
            title: id.into(),
            long_title: None,
            tldr: None,
            status,
            priority,
            size,
            complexity: None,
            process: None,
            parallel: false,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs: vec![],
            every: None,
            defer: None,
            owner: None,
            created: format!("2026-08-29T00:00:0{}Z", priority),
            updated: "2026-08-29T00:00:00Z".into(),
            started: None,
            completed: None,
            last_done: None,
            depends: deps.iter().map(|d| TaskId::parse(d).unwrap()).collect(),
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec![],
            source: None,
            model: None,
            agent: None,
            origin: None,
            spec: None,
            plan: None,
            step: None,
            moved_to: None,
            moved_from: None,
            body: String::new(),
            refs: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn ready_requires_todo_and_closed_deps() {
        let a = t(
            "xx-000001",
            Status::Todo,
            2,
            None,
            &["xx-000002", "yy-000003"],
        );
        let now = crate::time::parse("2026-01-01T00:00:00Z").unwrap();
        let closed_all = |_: &TaskId| Some(true);
        let open_one = |id: &TaskId| Some(id.hex != "000002");
        let unreachable = |id: &TaskId| if id.prefix == "yy" { None } else { Some(true) };
        assert_eq!(readiness(&a, false, &closed_all, now), Readiness::Ready);
        assert_eq!(readiness(&a, false, &open_one, now), Readiness::Not);
        assert_eq!(readiness(&a, false, &unreachable, now), Readiness::Not);
        let idea = t("xx-000009", Status::Idea, 0, None, &[]);
        assert_eq!(readiness(&idea, false, &closed_all, now), Readiness::Not);
        let doing = t("xx-000008", Status::Doing, 0, None, &[]);
        assert_eq!(readiness(&doing, false, &closed_all, now), Readiness::Not);
        assert_eq!(
            readiness(&a, true, &closed_all, now),
            Readiness::Not,
            "parents are never ready"
        );
    }

    #[test]
    fn ready_sort_order() {
        let mut v = vec![
            t("xx-000001", Status::Todo, 2, None, &[]),
            t("xx-000002", Status::Todo, 1, Some(Size::L), &[]),
            t("xx-000003", Status::Todo, 1, Some(Size::Xs), &[]),
            t("xx-000004", Status::Todo, 1, None, &[]),
        ];
        sort_ready(&mut v);
        let ids: Vec<String> = v.iter().map(|t| t.id.hex.clone()).collect();
        assert_eq!(ids, ["000003", "000002", "000004", "000001"]);
    }

    #[test]
    fn date_sorts_put_the_most_recent_first_and_break_ties_on_id() {
        let mut older = t("xx-000002", Status::Todo, 3, None, &[]);
        older.updated = "2026-08-28T00:00:00Z".into();
        let mut tasks = [
            t("xx-000009", Status::Todo, 0, None, &[]),
            older,
            t("xx-000001", Status::Todo, 1, None, &[]),
        ];
        tasks.sort_by(|a, b| list_sort_order(a, b, SortKey::Updated));
        let ids: Vec<&str> = tasks.iter().map(|task| task.id.hex.as_str()).collect();
        assert_eq!(ids, ["000001", "000009", "000002"]);
        // created is priority-seconds in `t`, so higher priority is newer
        tasks.sort_by(|a, b| list_sort_order(a, b, SortKey::Created));
        let ids: Vec<&str> = tasks.iter().map(|task| task.id.hex.as_str()).collect();
        assert_eq!(ids, ["000002", "000001", "000009"]);
        assert!(SortKey::parse("size").is_err());
        assert_eq!(SortKey::Created.date_column(), DateColumn::Created);
        assert_eq!(SortKey::Updated.date_column(), DateColumn::Updated);
    }

    #[test]
    fn ready_order_uses_created_then_full_id_for_remaining_ties() {
        let mut newer = t("aaa-000001", Status::Todo, 1, Some(Size::S), &[]);
        newer.created = "2026-08-29T00:00:02Z".into();
        let mut tasks = vec![
            newer,
            t("sci-000001", Status::Todo, 1, Some(Size::S), &[]),
            t("fam-ffffff", Status::Todo, 1, Some(Size::S), &[]),
            t("fam-000001", Status::Todo, 1, Some(Size::S), &[]),
        ];
        sort_ready(&mut tasks);
        let ids: Vec<String> = tasks.iter().map(|task| task.id.to_string()).collect();
        assert_eq!(
            ids,
            ["fam-000001", "fam-ffffff", "sci-000001", "aaa-000001"]
        );
    }

    fn edges_from<'a>(
        map: &'a [(&'a str, &'a [&'a str])],
    ) -> impl Fn(&TaskId) -> crate::error::Result<Option<Vec<TaskId>>> + 'a {
        move |id: &TaskId| {
            Ok(map
                .iter()
                .find(|(key, _)| *key == id.to_string())
                .map(|(_, deps)| deps.iter().map(|dep| TaskId::parse(dep).unwrap()).collect()))
        }
    }

    #[test]
    fn finds_cycles_and_reports_unreachable() {
        let id = |s: &str| TaskId::parse(s).unwrap();
        let acyclic = [("xx-000001", &["xx-000002"][..]), ("xx-000002", &[][..])];
        assert_eq!(
            find_cycle(&id("xx-000001"), &edges_from(&acyclic)).unwrap(),
            None
        );
        let cyclic = [
            ("xx-000001", &["yy-000002"][..]),
            ("yy-000002", &["xx-000001"][..]),
        ];
        let cycle = find_cycle(&id("xx-000001"), &edges_from(&cyclic))
            .unwrap()
            .unwrap();
        assert_eq!(
            cycle
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>(),
            ["xx-000001", "yy-000002", "xx-000001"]
        );
        let dangling = [("xx-000001", &["zz-000009"][..])];
        assert!(matches!(
            find_cycle(&id("xx-000001"), &edges_from(&dangling)),
            Err(crate::error::Error::UnresolvableId(_))
        ));
    }

    #[test]
    fn renders_mermaid_and_dot() {
        let a = t("xx-000001", Status::Todo, 1, Some(Size::S), &["xx-000002"]);
        let b = t("xx-000002", Status::Doing, 2, None, &[]);
        let mermaid = render_graph(&[a.clone(), b.clone()], GraphFormat::Mermaid, None).unwrap();
        assert!(mermaid.starts_with("graph TD\n"));
        assert!(mermaid.contains("xx_000001[\"xx-000001 P1 s todo: xx-000001\"]"));
        assert!(mermaid.contains("xx_000002 --> xx_000001\n"), "{mermaid}");
        let dot = render_graph(&[a, b], GraphFormat::Dot, None).unwrap();
        assert!(dot.starts_with("digraph tasks {\n"));
        assert!(dot.contains("\"xx-000002\" -> \"xx-000001\";"), "{dot}");
    }

    #[test]
    fn escapes_hostile_titles() {
        let mut a = t("xx-000001", Status::Todo, 2, None, &[]);
        a.title = "say \"hi\" #1 \\ ] done".into();
        let mermaid = render_graph(std::slice::from_ref(&a), GraphFormat::Mermaid, None).unwrap();
        assert!(
            mermaid.contains("[\"xx-000001 P2 - todo: say #quot;hi#quot; #35;1 \\ ] done\"]"),
            "{mermaid}"
        );
        let dot = render_graph(std::slice::from_ref(&a), GraphFormat::Dot, None).unwrap();
        assert!(
            dot.contains("[label=\"xx-000001 P2 - todo: say \\\"hi\\\" #1 \\\\ ] done\"]"),
            "{dot}"
        );
    }

    #[test]
    fn graph_sources_preserve_nodes_and_edges() {
        use crate::activity::ActivityParts;
        use crate::palette::Rgb;
        use crate::style::Activity;
        use std::cell::RefCell;
        use std::collections::HashMap;

        let pair = |d: u8, n: u8| ActivityParts {
            direct: Activity(d),
            neighbor: Activity(n),
        };
        let base = Rgb::parse_hex("#aa8c0e");

        // Empty graphs match prior exact strings in plain and styled modes.
        let never = |_: &TaskId| -> Option<ActivityParts> {
            panic!("callback must not run for an empty graph");
        };
        for act in [
            None,
            Some(GraphActivity {
                base,
                parts: &never,
            }),
        ] {
            assert_eq!(
                render_graph(&[], GraphFormat::Mermaid, act).unwrap(),
                "graph TD\n"
            );
            assert_eq!(
                render_graph(&[], GraphFormat::Dot, act).unwrap(),
                "digraph tasks {\n  rankdir=TB;\n}\n"
            );
        }

        // Spec literal three-node example.
        let mut t1 = t("demo-000001", Status::Doing, 2, Some(Size::S), &[]);
        t1.title = "Write guide".into();
        let mut t2 = t(
            "demo-000002",
            Status::Todo,
            2,
            Some(Size::S),
            &["demo-000001"],
        );
        t2.title = "Edit guide".into();
        let mut t3 = t(
            "demo-000003",
            Status::Todo,
            2,
            Some(Size::S),
            &["demo-000002"],
        );
        t3.title = "Publish guide".into();
        let example = vec![t1.clone(), t2.clone(), t3.clone()];

        let expected_plain_mmd = "\
graph TD
  demo_000001[\"demo-000001 P2 s doing: Write guide\"]
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]
  demo_000001 --> demo_000002
  demo_000002 --> demo_000003
";
        let expected_styled_mmd = "\
graph TD
  demo_000001[\"demo-000001 P2 s doing: Write guide\"]:::a30
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]:::a01
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]:::a00
  demo_000001 --> demo_000002
  demo_000002 --> demo_000003
  classDef a00 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:1px,font-weight:normal
  classDef a01 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:3px,font-weight:normal
  classDef a30 fill:#dabb50,color:#000000,stroke:#626262,stroke-width:1px,font-weight:bold
";
        let expected_plain_dot = "\
digraph tasks {
  rankdir=TB;
  \"demo-000001\" [label=\"demo-000001 P2 s doing: Write guide\"];
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\"];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\"];
  \"demo-000001\" -> \"demo-000002\";
  \"demo-000002\" -> \"demo-000003\";
}
";
        let expected_styled_dot = "\
digraph tasks {
  rankdir=TB;
  \"demo-000001\" [label=\"demo-000001 P2 s doing: Write guide\",style=filled,fillcolor=\"#dabb50\",fontcolor=\"#000000\",fontname=\"Helvetica-Bold\",color=\"#626262\",penwidth=1];
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=3];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=1];
  \"demo-000001\" -> \"demo-000002\";
  \"demo-000002\" -> \"demo-000003\";
}
";

        assert_eq!(
            render_graph(&example, GraphFormat::Mermaid, None).unwrap(),
            expected_plain_mmd
        );
        assert_eq!(
            render_graph(&example, GraphFormat::Dot, None).unwrap(),
            expected_plain_dot
        );

        let map: HashMap<TaskId, ActivityParts> = [
            (t1.id.clone(), pair(255, 0)),
            (t2.id.clone(), pair(0, 140)),
            (t3.id.clone(), pair(0, 0)),
        ]
        .into_iter()
        .collect();

        for (format, expected) in [
            (GraphFormat::Mermaid, expected_styled_mmd),
            (GraphFormat::Dot, expected_styled_dot),
        ] {
            let calls: RefCell<HashMap<TaskId, usize>> = RefCell::new(HashMap::new());
            let lookup = |id: &TaskId| {
                *calls.borrow_mut().entry(id.clone()).or_insert(0) += 1;
                map.get(id).copied()
            };
            let got = render_graph(
                &example,
                format,
                Some(GraphActivity {
                    base,
                    parts: &lookup,
                }),
            )
            .unwrap();
            assert_eq!(got, expected);
            let counts = calls.borrow();
            assert_eq!(counts.len(), example.len());
            for task in &example {
                assert_eq!(counts.get(&task.id), Some(&1), "{}", task.id);
            }
        }

        // Escaping plus repeated and missing prerequisites are preserved identically.
        let mut h1 = t("demo-000001", Status::Todo, 2, None, &[]);
        h1.title = "say \"hi\" #1 \\ ] done".into();
        let h2 = t(
            "demo-000002",
            Status::Todo,
            2,
            None,
            &["demo-000001", "demo-000001", "demo-999999"],
        );
        let hostile = vec![h1, h2];
        let cold = |_: &TaskId| Some(pair(0, 0));
        let styled_mmd = render_graph(
            &hostile,
            GraphFormat::Mermaid,
            Some(GraphActivity { base, parts: &cold }),
        )
        .unwrap();
        assert!(
            styled_mmd.contains(
                "  demo_000001[\"demo-000001 P2 - todo: say #quot;hi#quot; #35;1 \\ ] done\"]:::a00\n"
            ),
            "{styled_mmd}"
        );
        assert_eq!(
            styled_mmd
                .matches("  demo_000001 --> demo_000002\n")
                .count(),
            2
        );
        assert!(!styled_mmd.contains("demo_999999"));
        let styled_dot = render_graph(
            &hostile,
            GraphFormat::Dot,
            Some(GraphActivity { base, parts: &cold }),
        )
        .unwrap();
        assert!(
            styled_dot.contains(
                "\"demo-000001\" [label=\"demo-000001 P2 - todo: say \\\"hi\\\" #1 \\\\ ] done\",style=filled,"
            ),
            "{styled_dot}"
        );
        assert_eq!(
            styled_dot
                .matches("  \"demo-000001\" -> \"demo-000002\";\n")
                .count(),
            2
        );
        assert!(!styled_dot.contains("demo-999999"));

        // Missing score for a visible node surfaces as Error::Validation naming its ID.
        let missing_second = |id: &TaskId| (id == &t1.id).then_some(pair(0, 0));
        for format in GraphFormat::ALL {
            let err = render_graph(
                &example,
                format,
                Some(GraphActivity {
                    base,
                    parts: &missing_second,
                }),
            )
            .unwrap_err();
            assert!(
                matches!(&err, Error::Validation(msg) if msg.contains("demo-000002")),
                "{format:?}: {err:?}"
            );
        }
    }

    #[test]
    fn graph_realistic_export() {
        use crate::activity::ActivityParts;
        use crate::palette::Rgb;
        use crate::style::Activity;
        use std::collections::{BTreeSet, HashMap};

        let mut tasks = Vec::with_capacity(419);
        let mut scores = HashMap::with_capacity(419);
        let direct_vals = [0u8, 18, 91, 255];
        let neighbor_vals = [0u8, 140, 191];
        for i in 1..=419usize {
            let id = format!("demo-{i:06x}");
            let dep_owned = (2..=104)
                .contains(&i)
                .then(|| format!("demo-{:06x}", i - 1));
            let deps: Vec<&str> = dep_owned.as_deref().into_iter().collect();
            let mut task = t(&id, Status::Todo, 2, Some(Size::S), &deps);
            task.title = format!("task {i:031}");
            let idx = (i - 1) % 12;
            let parts = ActivityParts {
                direct: Activity(direct_vals[idx / 3]),
                neighbor: Activity(neighbor_vals[idx % 3]),
            };
            scores.insert(task.id.clone(), parts);
            tasks.push(task);
        }

        let plain_mmd = render_graph(&tasks, GraphFormat::Mermaid, None).unwrap();
        let plain_dot = render_graph(&tasks, GraphFormat::Dot, None).unwrap();
        assert_eq!(plain_mmd.encode_utf16().count(), 35_362);

        let expected_mmd_edges: Vec<String> = (2..=104)
            .map(|i| format!("  demo_{:06x} --> demo_{:06x}", i - 1, i))
            .collect();
        let expected_dot_edges: Vec<String> = (2..=104)
            .map(|i| format!("  \"demo-{:06x}\" -> \"demo-{:06x}\";", i - 1, i))
            .collect();

        for base_hex in ["#aa8c0e", "#808080", "#2f63e1", "#d72633", "#774ee0"] {
            let base = Rgb::parse_hex(base_hex);
            let table = graph_style::styles(base);
            let lookup = |id: &TaskId| scores.get(id).copied();

            let styled_mmd = render_graph(
                &tasks,
                GraphFormat::Mermaid,
                Some(GraphActivity {
                    base,
                    parts: &lookup,
                }),
            )
            .unwrap();
            let styled_dot = render_graph(
                &tasks,
                GraphFormat::Dot,
                Some(GraphActivity {
                    base,
                    parts: &lookup,
                }),
            )
            .unwrap();

            // Strip only class suffixes and classDef lines from Mermaid -> exact plain bytes.
            let stripped: String = styled_mmd
                .lines()
                .filter(|line| !line.starts_with("  classDef "))
                .map(|line| {
                    if line.len() >= 6 && line.as_bytes()[line.len() - 6..].starts_with(b":::a") {
                        &line[..line.len() - 6]
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
                + "\n";
            assert_eq!(stripped, plain_mmd, "{base_hex}");

            let mmd_edges: Vec<&str> = styled_mmd
                .lines()
                .filter(|line| line.contains(" --> "))
                .collect();
            assert_eq!(mmd_edges, expected_mmd_edges, "{base_hex}");

            let dot_edges: Vec<&str> = styled_dot
                .lines()
                .filter(|line| line.contains(" -> "))
                .collect();
            assert_eq!(dot_edges, expected_dot_edges, "{base_hex}");

            let mut used = BTreeSet::new();
            for task in &tasks {
                let (di, nj) = graph_style::levels(scores[&task.id]);
                used.insert((di, nj));
                let class = format!(":::a{di}{nj}");
                let mmd_id = task.id.to_string().replace('-', "_");
                assert!(
                    styled_mmd.contains(&format!(
                        "  {mmd_id}[\"{} P2 s todo: {}\"]{class}\n",
                        task.id, task.title
                    )),
                    "{base_hex} {}",
                    task.id
                );
                let s = table[di][nj];
                let font = if s.bold {
                    "Helvetica-Bold"
                } else {
                    "Helvetica"
                };
                let dot_line = format!(
                    "  \"{}\" [label=\"{} P2 s todo: {}\",style=filled,fillcolor=\"{}\",fontcolor=\"{}\",fontname=\"{font}\",color=\"#626262\",penwidth={}];\n",
                    task.id,
                    task.id,
                    task.title,
                    graph_style::hex(s.fill),
                    graph_style::hex(s.ink),
                    s.width
                );
                assert!(styled_dot.contains(&dot_line), "{base_hex} {}", task.id);
            }
            let defs: Vec<&str> = styled_mmd
                .lines()
                .filter(|line| line.starts_with("  classDef "))
                .collect();
            let expected_defs: Vec<String> = used
                .iter()
                .map(|&(di, nj)| {
                    let s = table[di][nj];
                    let weight = if s.bold { "bold" } else { "normal" };
                    format!(
                        "  classDef a{di}{nj} fill:{},color:{},stroke:#626262,stroke-width:{}px,font-weight:{weight}",
                        graph_style::hex(s.fill),
                        graph_style::hex(s.ink),
                        s.width
                    )
                })
                .collect();
            assert_eq!(defs, expected_defs, "{base_hex}");

            if base_hex == "#aa8c0e" {
                assert_eq!(styled_mmd.encode_utf16().count(), 38_986);
                assert_eq!(styled_mmd.matches(":::a").count(), 419);
                assert_eq!(styled_mmd.matches(" --> ").count(), 103);
                assert_eq!(styled_mmd.matches("  classDef ").count(), 12);
                assert!(!styled_mmd.contains("\n  style "));
            }
            assert!(!plain_dot.is_empty());

            // Captured for implementation review via `just test-one graph_realistic_export -- --nocapture`.
            println!("===GRAPH_REVIEW:{base_hex}:mermaid===\n{styled_mmd}===END_GRAPH_REVIEW===");
            println!("===GRAPH_REVIEW:{base_hex}:dot===\n{styled_dot}===END_GRAPH_REVIEW===");
        }
    }
    #[test]
    fn a_due_recurrence_is_actionable_and_an_undue_one_is_not() {
        let now = crate::time::parse("2026-10-09T11:00:00Z").unwrap();
        let mut due = t("sci-000009", Status::Done, 2, None, &[]);
        due.every = Some(crate::periodic::Interval::parse("30d").unwrap());
        due.last_done = Some("2026-09-09T11:00:00Z".into());
        assert!(is_actionable(&due, now));
        assert_eq!(
            readiness(&due, false, &|_| Some(true), now),
            Readiness::Ready
        );

        let mut undue = due.clone();
        undue.last_done = Some("2026-10-08T11:00:00Z".into());
        assert!(!is_actionable(&undue, now));

        // Every other gate still applies to a due record.
        assert!(
            readiness(&due, true, &|_| Some(true), now) == Readiness::Not,
            "goals never ready"
        );
        let mut held = due.clone();
        held.depends = vec![TaskId::parse("sci-000010").unwrap()];
        assert!(
            readiness(&held, false, &|_| Some(false), now) == Readiness::Not,
            "an open dependency holds a due record too"
        );
    }

    #[test]
    fn a_deferred_todo_is_a_candidate_but_not_actionable() {
        let now = crate::time::parse("2026-09-15T12:00:00Z").unwrap();
        let mut held = t("sci-000001", Status::Todo, 2, None, &[]);
        held.defer = Some(crate::defer::Defer::parse("2026-11-10").unwrap());
        assert!(is_candidate(&held, now));
        assert!(!is_actionable(&held, now));
        assert_eq!(
            readiness(&held, false, &|_| Some(true), now),
            Readiness::Deferred
        );
        let mut due = held.clone();
        due.defer = Some(crate::defer::Defer::parse("2026-09-01").unwrap());
        assert!(is_actionable(&due, now));
        assert_eq!(
            readiness(&due, false, &|_| Some(true), now),
            Readiness::Ready
        );
        assert_eq!(readiness(&held, true, &|_| Some(true), now), Readiness::Not);
    }

    #[test]
    fn periodic_sort_groups_dates_and_breaks_ties_by_id() {
        let now = crate::time::parse("2026-09-09T00:00:00Z").unwrap();
        let mut rows = vec![];
        for (id, status, anchor) in [
            ("xx-000005", Status::Done, None),
            ("xx-000003", Status::Done, Some("2020-01-01T00:00:00Z")),
            ("xx-000002", Status::Done, Some("2020-01-01T00:00:00Z")),
            ("xx-000004", Status::Done, Some("2026-09-09T00:00:00Z")),
            ("xx-000001", Status::Todo, Some("2020-01-01T00:00:00Z")),
            ("xx-000000", Status::Dropped, Some("2020-01-01T00:00:00Z")),
        ] {
            let mut task = t(id, status, 2, None, &[]);
            task.every = Some(crate::periodic::Interval::parse("7d").unwrap());
            task.last_done = anchor.map(str::to_string);
            rows.push(task);
        }
        rows.sort_by(|a, b| periodic_order(a, b, now));
        let ids: Vec<_> = rows.iter().map(|task| task.id.hex.as_str()).collect();
        assert_eq!(
            ids,
            ["000005", "000002", "000003", "000004", "000000", "000001"]
        );
    }

    #[test]
    fn paused_omissions_name_each_lane_with_its_count() {
        let mut paused: std::collections::BTreeMap<TaskId, std::collections::BTreeSet<TaskId>> =
            std::collections::BTreeMap::new();
        paused
            .entry(TaskId::parse("sci-00000a").unwrap())
            .or_default()
            .extend([
                TaskId::parse("sci-000001").unwrap(),
                TaskId::parse("sci-000002").unwrap(),
            ]);
        assert_eq!(
            paused_omissions(&paused),
            ["2 task(s) hidden by paused lane sci-00000a"]
        );
        assert!(paused_omissions(&std::collections::BTreeMap::new()).is_empty());
    }
}
