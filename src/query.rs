use crate::error::{Error, Result};
use crate::model::{Size, Status, Task, TaskId};
use crate::output::DateColumn;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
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

/// Renders dependencies in work-flow direction: dependency to dependent.
pub fn render_graph(tasks: &[Task], format: GraphFormat) -> String {
    let shown: HashSet<&TaskId> = tasks.iter().map(|task| &task.id).collect();
    let mut rendered = String::new();
    match format {
        GraphFormat::Mermaid => {
            rendered.push_str("graph TD\n");
            for task in tasks {
                rendered.push_str(&format!(
                    "  {}[\"{}\"]\n",
                    task.id.to_string().replace('-', "_"),
                    mermaid_escape(&node_label(task))
                ));
            }
            for task in tasks {
                for dependency in task.depends.iter().filter(|id| shown.contains(id)) {
                    rendered.push_str(&format!(
                        "  {} --> {}\n",
                        dependency.to_string().replace('-', "_"),
                        task.id.to_string().replace('-', "_")
                    ));
                }
            }
        }
        GraphFormat::Dot => {
            rendered.push_str("digraph tasks {\n  rankdir=TB;\n");
            for task in tasks {
                rendered.push_str(&format!(
                    "  \"{}\" [label=\"{}\"];\n",
                    task.id,
                    dot_escape(&node_label(task))
                ));
            }
            for task in tasks {
                for dependency in task.depends.iter().filter(|id| shown.contains(id)) {
                    rendered.push_str(&format!("  \"{}\" -> \"{}\";\n", dependency, task.id));
                }
            }
            rendered.push_str("}\n");
        }
    }
    rendered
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
        let mermaid = render_graph(&[a.clone(), b.clone()], GraphFormat::Mermaid);
        assert!(mermaid.starts_with("graph TD\n"));
        assert!(mermaid.contains("xx_000001[\"xx-000001 P1 s todo: xx-000001\"]"));
        assert!(mermaid.contains("xx_000002 --> xx_000001\n"), "{mermaid}");
        let dot = render_graph(&[a, b], GraphFormat::Dot);
        assert!(dot.starts_with("digraph tasks {\n"));
        assert!(dot.contains("\"xx-000002\" -> \"xx-000001\";"), "{dot}");
    }

    #[test]
    fn escapes_hostile_titles() {
        let mut a = t("xx-000001", Status::Todo, 2, None, &[]);
        a.title = "say \"hi\" #1 \\ ] done".into();
        let mermaid = render_graph(std::slice::from_ref(&a), GraphFormat::Mermaid);
        assert!(
            mermaid.contains("[\"xx-000001 P2 - todo: say #quot;hi#quot; #35;1 \\ ] done\"]"),
            "{mermaid}"
        );
        let dot = render_graph(std::slice::from_ref(&a), GraphFormat::Dot);
        assert!(
            dot.contains("[label=\"xx-000001 P2 - todo: say \\\"hi\\\" #1 \\\\ ] done\"]"),
            "{dot}"
        );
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
