//! Goal membership across projects for one command (docs/task-model.md): every record
//! reachable from a goal by repeatedly following its `parent` children (same project) and
//! its declared pieces (resolved through moves), excluding the goal itself.

pub(crate) mod closeout;

use crate::error::Result;
use crate::hierarchy::{HierarchyIndex, HierarchyView, project_records};
use crate::model::{Task, TaskId};
use crate::palette::Rgb;
use crate::registry::Registry;
use crate::repo::Project;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

struct ProjectScan {
    tasks: Vec<Task>,
    index: Arc<HierarchyIndex>,
    project: Option<Project>,
}

impl ProjectScan {
    fn new(tasks: Vec<Task>, registry: &Registry, project: Option<Project>) -> Self {
        let refs: Vec<&Task> = tasks.iter().collect();
        let index = Arc::new(HierarchyIndex::new(&refs, registry));
        ProjectScan {
            tasks,
            index,
            project,
        }
    }
}

#[derive(Clone, Copy)]
enum Walk {
    Display,
    Completion,
    Projected,
}

struct MemoEntry {
    members: Vec<Task>,
    unresolved_pieces: BTreeSet<TaskId>,
}

/// Goal membership across projects for one command: "every record reachable from the goal
/// by repeatedly following two edges, excluding the goal itself: 1. `parent` children
/// (same project), and 2. declared pieces, each resolved through moves" (spec §6.1).
pub struct Membership<'r> {
    registry: &'r Registry,
    /// Canonical prefix → that project's records and hierarchy index; `None` when unreachable.
    projects: BTreeMap<String, Option<ProjectScan>>,
    memo: HashMap<TaskId, MemoEntry>,
    reached: BTreeSet<String>,
    warnings: Vec<String>,
}

impl<'r> Membership<'r> {
    /// Seeds the cache with every opened in-scope prefix (an empty project still gets an
    /// entry, and the caller's own unregistered local project is never treated as foreign),
    /// then fills those entries from `scanned`, grouped by canonical prefix.
    pub fn new(registry: &'r Registry, opened: &[String], scanned: &[Task]) -> Self {
        let mut grouped: BTreeMap<String, Vec<Task>> = opened
            .iter()
            .map(|prefix| (registry.canonical_prefix(prefix).to_string(), Vec::new()))
            .collect();
        for task in scanned {
            let prefix = registry.canonical_id(&task.id).prefix;
            grouped.entry(prefix).or_default().push(task.clone());
        }
        let projects = grouped
            .into_iter()
            .map(|(prefix, tasks)| (prefix, Some(ProjectScan::new(tasks, registry, None))))
            .collect();
        Membership {
            registry,
            projects,
            memo: HashMap::new(),
            reached: BTreeSet::new(),
            warnings: Vec::new(),
        }
    }

    /// Pair the caller's capture with its seeded indexes, including empty projects.
    pub(crate) fn hierarchy_view<'a>(
        &self,
        captured: &'a [Task],
        opened: &[String],
    ) -> HierarchyView<'a> {
        let records = project_records(captured, opened, self.registry);
        let indexes = records
            .keys()
            .map(|prefix| {
                let scan = self
                    .projects
                    .get(prefix)
                    .and_then(Option::as_ref)
                    .unwrap_or_else(|| {
                        panic!("Membership is missing the captured scan for {prefix}")
                    });
                (prefix.clone(), Arc::clone(&scan.index))
            })
            .collect();
        HierarchyView::new(records, indexes, self.registry)
    }

    /// Ordered local children followed by resolved declared pieces. Missing pieces
    /// retain the declaring record's target spelling after prefix normalization.
    fn neighbors(&mut self, record: &Task, walk: Walk) -> Result<(Vec<Task>, Vec<TaskId>)> {
        let registry = self.registry;
        let id = registry.canonical_id(&record.id);
        self.walk_project(&id.prefix, walk)?;
        let mut reached: Vec<Task> = self.projects[&id.prefix]
            .as_ref()
            .map(|scan| {
                scan.index
                    .children_of_id(&id)
                    .iter()
                    .map(|&slot| scan.tasks[slot].clone())
                    .collect()
            })
            .unwrap_or_default();
        let mut missing = Vec::new();
        for piece in &record.pieces {
            let key = registry.canonical_id(piece);
            self.walk_project(&key.prefix, walk)?;
            let target = crate::dependency::resolve_canonical(registry, &key, |hop| {
                if !matches!(walk, Walk::Display) {
                    self.walk_project(&hop.prefix, walk)?;
                }
                self.lookup(hop)
            })?;
            match target {
                Some(t)
                    if !matches!(walk, Walk::Display)
                        && t.status == crate::model::Status::Moved =>
                {
                    missing.push(key)
                }
                Some(found) => reached.push(found),
                None => missing.push(key),
            }
        }
        Ok((reached, missing))
    }

    /// A projection uses its own membership cache. A failed reached-project scan
    /// leaves that frontier unresolved while the walk keeps the other branches.
    fn walk_project(&mut self, prefix: &str, walk: Walk) -> Result<()> {
        match self.project(prefix) {
            Ok(_) => Ok(()),
            Err(_) if matches!(walk, Walk::Projected) => {
                self.projects
                    .insert(self.registry.canonical_prefix(prefix).to_string(), None);
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn walk_if_needed(&mut self, goal: &Task) -> Result<&MemoEntry> {
        let root = self.registry.canonical_id(&goal.id);
        if !self.memo.contains_key(&root) {
            let mut visited = BTreeSet::from([root.clone()]);
            let mut queue = std::collections::VecDeque::from([goal.clone()]);
            let mut members = Vec::new();
            let mut unresolved_pieces = BTreeSet::new();
            while let Some(record) = queue.pop_front() {
                let (reached, missing) = self.neighbors(&record, Walk::Display)?;
                unresolved_pieces.extend(missing);
                for task in reached {
                    if visited.insert(self.registry.canonical_id(&task.id)) {
                        members.push(task.clone());
                        queue.push_back(task);
                    }
                }
            }
            for member in &members {
                self.reached
                    .insert(self.registry.canonical_id(&member.id).prefix);
            }
            self.memo.insert(
                root.clone(),
                MemoEntry {
                    members,
                    unresolved_pieces,
                },
            );
        }
        Ok(&self.memo[&root])
    }

    /// Deduplicated by canonical id, with a visited set; memoized per goal.
    pub fn members(&mut self, goal: &Task) -> Result<Vec<Task>> {
        Ok(self.walk_if_needed(goal)?.members.clone())
    }

    /// Distinct canonical unresolved declared-piece targets encountered during [`Self::members`].
    pub fn unresolved_pieces(&mut self, goal: &Task) -> Result<usize> {
        Ok(self.walk_if_needed(goal)?.unresolved_pieces.len())
    }

    /// One record by canonical id: the cached scan when its project is loaded, else a
    /// single registered read (never a whole-project scan).
    pub fn lookup(&mut self, id: &TaskId) -> Result<Option<Task>> {
        let id = self.registry.canonical_id(id);
        match self.projects.get(&id.prefix) {
            Some(Some(entry)) => Ok(entry
                .index
                .position(&id)
                .map(|slot| entry.tasks[slot].clone())),
            Some(None) => Ok(None),
            None => match crate::resolve::resolve_registered_canonical(self.registry, &id) {
                Ok(task) => Ok(task),
                Err(crate::error::Error::UnsupportedRecordVersion { .. }) => Ok(None),
                Err(error) => Err(error),
            },
        }
    }

    fn scan(&mut self, prefix: &str) -> Result<Option<&ProjectScan>> {
        let prefix = self.registry.canonical_prefix(prefix).to_string();
        if !self.projects.contains_key(&prefix) {
            let scan = self.open(&prefix)?;
            self.projects.insert(prefix.clone(), scan);
        }
        Ok(self.projects[&prefix].as_ref())
    }

    /// A project's records, scanning it once; None when it is unreachable.
    pub fn project(&mut self, prefix: &str) -> Result<Option<&[Task]>> {
        Ok(self.scan(prefix)?.map(|scan| scan.tasks.as_slice()))
    }

    /// Cached per-project hierarchy index, opening through [`Self::project`] when needed.
    pub fn hierarchy(&mut self, prefix: &str) -> Result<Option<Arc<HierarchyIndex>>> {
        Ok(self.scan(prefix)?.map(|scan| Arc::clone(&scan.index)))
    }

    /// Forward lookup for a walk that uses both records and each project's child index.
    pub(crate) fn lookup_scanned_canonical(&mut self, id: &TaskId) -> Result<Option<Task>> {
        Ok(self
            .scan(&id.prefix)?
            .and_then(|scan| scan.index.position(id).map(|slot| scan.tasks[slot].clone())))
    }

    pub(crate) fn children_scanned_canonical(&mut self, id: &TaskId) -> Result<Vec<Task>> {
        Ok(self.scan(&id.prefix)?.map_or_else(Vec::new, |scan| {
            scan.index
                .children_of_id(id)
                .iter()
                .map(|&slot| scan.tasks[slot].clone())
                .collect()
        }))
    }

    pub(crate) fn scanned_color(&self, prefix: &str) -> Option<Rgb> {
        self.projects.get(prefix)?.as_ref()?.project.as_ref()?.color
    }

    pub(crate) fn into_foreign_scans(self) -> impl Iterator<Item = (Project, Vec<Task>)> {
        self.projects
            .into_values()
            .flatten()
            .filter_map(|scan| Some((scan.project?, scan.tasks)))
    }

    /// Opens and scans a project not in scope. Each warning is pushed once per prefix,
    /// because the result is cached.
    fn open(&mut self, prefix: &str) -> Result<Option<ProjectScan>> {
        let Some(dir) = crate::scope::config_dir(self.registry, prefix) else {
            self.warnings
                .push(format!("project {prefix} is not registered on this host"));
            return Ok(None);
        };
        if !crate::scope::has_config(&dir)? {
            let root = self.registry.project_root(prefix).unwrap_or(&dir);
            self.warnings.push(format!(
                "project {prefix} at {} is unreachable",
                root.display()
            ));
            return Ok(None);
        }
        let project =
            crate::scope::open_registered(self.registry, prefix, crate::scope::Origin::Prefix)?;
        let mixed = project
            .scan_mixed()
            .map_err(|error| error.in_project(&project.prefix))?;
        for future in mixed.unsupported {
            let warning = future.warning();
            if !self.warnings.contains(&warning) {
                self.warnings.push(warning);
            }
        }
        Ok(Some(ProjectScan::new(
            mixed.tasks,
            self.registry,
            Some(project),
        )))
    }

    /// Canonical prefixes of every member returned so far.
    pub fn reached_prefixes(&self) -> BTreeSet<String> {
        self.reached.clone()
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
}

#[cfg(test)]
impl<'r> Membership<'r> {
    /// Preloaded scans per canonical prefix; `None` marks an unreachable project.
    pub(crate) fn preloaded(
        registry: &'r Registry,
        projects: Vec<(&str, Option<Vec<Task>>)>,
    ) -> Self {
        Membership {
            registry,
            projects: projects
                .into_iter()
                .map(|(prefix, scan)| {
                    (
                        prefix.to_string(),
                        scan.map(|tasks| ProjectScan::new(tasks, registry, None)),
                    )
                })
                .collect(),
            memo: HashMap::new(),
            reached: BTreeSet::new(),
            warnings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hierarchy::tests::task;
    use crate::model::Status;

    fn id(text: &str) -> TaskId {
        TaskId::parse(text).unwrap()
    }

    fn ids(members: &[Task]) -> BTreeSet<String> {
        members.iter().map(|task| task.id.to_string()).collect()
    }

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn membership_closure_children_and_pieces() {
        let registry = Registry::default();
        let goal = task("aa-000000", None, Status::Todo);
        let mut child = task("aa-000001", Some("aa-000000"), Status::Todo);
        child.depends = vec![id("bb-000000")];
        child.pieces = vec![id("bb-000000")];
        let mut piece = task("bb-000000", None, Status::Todo);
        let mut piece_child = task("bb-000001", Some("bb-000000"), Status::Todo);
        piece_child.depends = vec![id("cc-000000")];
        piece_child.pieces = vec![id("cc-000000")];
        piece.depends = vec![];
        let deep = task("cc-000000", None, Status::Done);
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone(), child])),
                ("bb", Some(vec![piece, piece_child])),
                ("cc", Some(vec![deep])),
            ],
        );
        let members = membership.members(&goal).unwrap();
        assert_eq!(
            ids(&members),
            set(&["aa-000001", "bb-000000", "bb-000001", "cc-000000"])
        );
        assert_eq!(members.len(), 4);
        assert_eq!(membership.reached_prefixes(), set(&["aa", "bb", "cc"]));
    }

    #[test]
    fn membership_dedup_and_mixed_cycle_terminates() {
        let registry = Registry::default();
        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![id("bb-000000")];
        goal.pieces = vec![id("bb-000000")];
        let mut child = task("aa-000001", Some("aa-000000"), Status::Todo);
        child.depends = vec![id("bb-000000")];
        child.pieces = vec![id("bb-000000")];
        let mut piece = task("bb-000000", None, Status::Todo);
        piece.depends = vec![id("aa-000000")];
        piece.pieces = vec![id("aa-000000")];
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone(), child])),
                ("bb", Some(vec![piece])),
            ],
        );
        let members = membership.members(&goal).unwrap();
        assert_eq!(ids(&members), set(&["aa-000001", "bb-000000"]));
        assert_eq!(members.len(), 2);
    }

    #[test]
    fn membership_resolves_moved_piece() {
        let registry = Registry::default();
        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![id("bb-000000")];
        goal.pieces = vec![id("bb-000000")];
        let mut tombstone = task("bb-000000", None, Status::Moved);
        tombstone.moved_to = Some(id("cc-000005"));
        let mut successor = task("cc-000005", None, Status::Todo);
        successor.moved_from = Some(id("bb-000000"));
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone()])),
                ("bb", Some(vec![tombstone])),
                ("cc", Some(vec![successor])),
            ],
        );
        let members = membership.members(&goal).unwrap();
        assert_eq!(ids(&members), set(&["cc-000005"]));
    }

    #[test]
    fn membership_unresolved_piece_is_not_member() {
        let registry = Registry::default();
        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![id("bb-000009"), id("zz-000001")];
        goal.pieces = vec![id("bb-000009"), id("zz-000001")];
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone()])),
                ("bb", Some(vec![task("bb-000000", None, Status::Todo)])),
                ("zz", None),
            ],
        );
        assert!(membership.members(&goal).unwrap().is_empty());
    }

    #[test]
    fn membership_missing_piece_dedup() {
        let registry = Registry::default();
        let goal = task("aa-000000", None, Status::Todo);
        let mut sub1 = task("aa-000001", Some("aa-000000"), Status::Todo);
        sub1.depends = vec![id("bb-000099")];
        sub1.pieces = vec![id("bb-000099")];
        let mut sub2 = task("aa-000002", Some("aa-000000"), Status::Todo);
        sub2.depends = vec![id("bb-000099")];
        sub2.pieces = vec![id("bb-000099")];
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone(), sub1, sub2])),
                ("bb", Some(vec![task("bb-000000", None, Status::Todo)])),
            ],
        );
        assert_eq!(membership.members(&goal).unwrap().len(), 2);
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 1);
        // Memo hit retains the exact same deduplicated unresolved count.
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 1);
    }

    #[test]
    fn membership_missing_piece_alias_and_cycle() {
        let mut registry = Registry::default();
        registry.aliases.insert("old".into(), "bb".into());

        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![id("old-000099"), id("bb-000001")];
        goal.pieces = goal.depends.clone();

        let mut sub = task("aa-000001", Some("aa-000000"), Status::Todo);
        sub.depends = vec![id("bb-000099")];
        sub.pieces = vec![id("bb-000099")];

        let mut cycle_piece = task("bb-000001", None, Status::Todo);
        cycle_piece.depends = vec![id("aa-000000"), id("old-000099")];
        cycle_piece.pieces = cycle_piece.depends.clone();

        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone(), sub])),
                ("bb", Some(vec![cycle_piece])),
            ],
        );
        let members = membership.members(&goal).unwrap();
        assert_eq!(ids(&members), set(&["aa-000001", "bb-000001"]));
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 1);
    }

    #[test]
    fn goal_completion_counts_membership_scans_separately_from_display() {
        let dir = tempfile::tempdir().unwrap();
        let foreign = crate::repo::Project::init(dir.path(), "bb", None).unwrap();
        let mut registry = Registry::default();
        registry.register("bb", &foreign.root).unwrap();
        let piece =
            crate::commands::add::blank(&foreign, "Finished".into(), Status::Done, None).unwrap();
        foreign.write_task(&registry, &piece).unwrap();
        let local = task("aa-000001", None, Status::Todo);
        let child = task("aa-000002", Some("aa-000001"), Status::Done);
        let mut first = task("aa-000003", None, Status::Todo);
        first.pieces = vec![piece.id.clone()];
        first.depends = first.pieces.clone();
        let mut second = first.clone();
        second.id = id("aa-000004");
        let scan = vec![local.clone(), child, first.clone(), second.clone()];
        let mut membership = Membership::new(&registry, &["aa".into()], &scan);
        crate::hierarchy::reset_test_index_counts();
        assert!(
            membership
                .closeout(&local)
                .unwrap()
                .refusal(&local.id)
                .is_none()
        );
        assert_eq!(crate::hierarchy::test_index_counts().0, 0);
        for g in [&first, &second] {
            assert!(membership.closeout(g).unwrap().refusal(&g.id).is_none());
            assert_eq!(crate::hierarchy::test_index_counts().0, 1);
        }
        membership.members(&second).unwrap();
        assert_eq!(crate::hierarchy::test_index_counts().0, 1);
    }

    #[test]
    fn decayed_member_is_walked_held_apart_and_silent_at_the_offer() {
        let registry = Registry::default();
        let goal = task("aa-000001", None, Status::Todo);
        let mut decayed = task("aa-000002", Some("aa-000001"), Status::Dropped);
        decayed.tags = vec!["decayed".into()];
        decayed.closed = Some("2026-11-01T00:00:00Z".into());
        // Its open child is still walked, as an open member's is.
        let below = task("aa-000003", Some("aa-000002"), Status::Todo);
        let mut dropped = task("aa-000004", Some("aa-000001"), Status::Dropped);
        dropped.closed = Some("2026-11-01T00:00:00Z".into());
        let mut membership = Membership::preloaded(
            &registry,
            vec![("aa", Some(vec![goal.clone(), decayed, below, dropped]))],
        );
        let evidence = membership.closeout(&goal).unwrap();
        let strings = |ids: &BTreeSet<TaskId>| -> BTreeSet<String> {
            ids.iter().map(TaskId::to_string).collect()
        };
        assert_eq!(strings(&evidence.decayed), set(&["aa-000002"]));
        assert_eq!(strings(&evidence.open), set(&["aa-000003"]));
        let refusal = evidence.refusal(&goal.id).unwrap();
        assert_eq!(refusal.kind(), "decayed_goal_members");
        assert_eq!(
            refusal.to_string(),
            "aa-000001 has decayed goal members: aa-000002 (decayed: tasks revive aa-000002, \
             or tasks edit aa-000002 --rm-tag decayed); open members: aa-000003"
        );
        assert_eq!(
            evidence.waived(&goal.id, &registry),
            [
                "aa-000001 forced completion: decayed members: aa-000002",
                "aa-000001 forced completion: open members: aa-000003",
            ]
        );
        let mut warnings = Vec::new();
        assert!(!evidence.offer(&goal.id, &mut warnings));
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn goal_completion_direct_spelling_and_waiver_order() {
        let mut registry = Registry::default();
        registry.aliases.insert("old".into(), "bb".into());
        let mut goal = task("aa-000001", None, Status::Todo);
        goal.depends = vec![id("old-000003"), id("bb-000002")];
        let mut missing_hop = task("bb-000003", None, Status::Moved);
        missing_hop.moved_to = None;
        goal.pieces = vec![missing_hop.id.clone()];
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone()])),
                ("bb", Some(vec![missing_hop])),
            ],
        );
        let verdict = membership.closeout(&goal).unwrap();
        assert_eq!(
            verdict.refusal(&goal.id).unwrap().to_string(),
            "aa-000001 has open dependencies: old-000003, bb-000002"
        );
        assert_eq!(
            verdict.waived(&goal.id, &registry),
            [
                "aa-000001 forced completion: direct dependencies: bb-000002, bb-000003",
                "aa-000001 forced completion: unresolved goal members: aa-000001 -> bb-000003",
            ]
        );
    }

    #[test]
    fn membership_missing_piece_memo() {
        let dir_aa = tempfile::tempdir().unwrap();
        let dir_bb = tempfile::tempdir().unwrap();
        let proj_aa = crate::repo::Project::init(dir_aa.path(), "aa", None).unwrap();
        let proj_bb = crate::repo::Project::init(dir_bb.path(), "bb", None).unwrap();
        let mut registry = Registry::default();
        registry.register("aa", &proj_aa.root).unwrap();
        registry.register("bb", &proj_bb.root).unwrap();

        let bb_real =
            crate::commands::add::blank(&proj_bb, "Real piece".into(), Status::Todo, None).unwrap();
        proj_bb.write_task(&registry, &bb_real).unwrap();

        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![bb_real.id.clone(), id("bb-000099")];
        goal.pieces = goal.depends.clone();
        let child = task("aa-000001", Some("aa-000000"), Status::Done);

        // Corrupt bb config so the first traversal fails mid-walk; no partial memo may publish.
        let cfg_path = proj_bb.root.join(crate::repo::CONFIG_REL);
        let good_cfg = std::fs::read_to_string(&cfg_path).unwrap();
        std::fs::write(&cfg_path, "not valid toml = [").unwrap();

        let scanned = vec![goal.clone(), child];
        let mut membership = Membership::new(&registry, &["aa".to_string()], &scanned);
        assert!(membership.members(&goal).is_err());

        // Restore bb config; retry on the SAME membership instance must run a clean full walk.
        std::fs::write(&cfg_path, good_cfg).unwrap();

        crate::hierarchy::reset_test_index_counts();
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 1);
        let (_, lookups_after_first) = crate::hierarchy::test_index_counts();
        assert!(lookups_after_first > 0);
        // Memo hit on both unresolved_pieces and members performs zero additional index lookups.
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 1);
        assert_eq!(membership.members(&goal).unwrap().len(), 2);
        assert_eq!(crate::hierarchy::test_index_counts().1, lookups_after_first);
    }

    #[test]
    fn membership_missing_piece_ignores_prerequisites() {
        let registry = Registry::default();
        let mut goal = task("aa-000000", None, Status::Todo);
        goal.depends = vec![id("bb-000001"), id("bb-000088"), id("zz-000001")];
        goal.pieces = vec![id("bb-000001")];
        let mut child = task("aa-000001", Some("aa-000000"), Status::Todo);
        child.depends = vec![id("bb-000077"), id("zz-000002")];

        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone(), child])),
                ("bb", Some(vec![task("bb-000001", None, Status::Done)])),
            ],
        );
        assert_eq!(membership.members(&goal).unwrap().len(), 2);
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 0);
        assert!(membership.take_warnings().is_empty());
    }

    #[test]
    fn membership_unregistered_local_seed_walks_without_warning() {
        let dir_bb = tempfile::tempdir().unwrap();
        let proj_bb = crate::repo::Project::init(dir_bb.path(), "bb", None).unwrap();
        let mut registry = Registry::default();
        // Only "bb" is registered; local "xx" is absent from the registry.
        registry.register("bb", &proj_bb.root).unwrap();

        let mut bb_piece =
            crate::commands::add::blank(&proj_bb, "Foreign piece".into(), Status::Done, None)
                .unwrap();
        // Link back to xx-000000 to exercise `project("xx")` and `lookup("xx-000000")` on the
        // seeded unregistered local prefix as well as `children_of_id` on the root.
        bb_piece.depends = vec![id("xx-000000")];
        bb_piece.pieces = vec![id("xx-000000")];
        proj_bb.write_task(&registry, &bb_piece).unwrap();

        let mut goal = task("xx-000000", None, Status::Todo);
        goal.depends = vec![bb_piece.id.clone()];
        goal.pieces = vec![bb_piece.id.clone()];
        let local_child = task("xx-000001", Some("xx-000000"), Status::Todo);
        let scanned = vec![goal.clone(), local_child];

        let mut membership = Membership::new(&registry, &["xx".to_string()], &scanned);
        let members = membership.members(&goal).unwrap();
        assert_eq!(ids(&members), set(&["xx-000001", &bb_piece.id.to_string()]));
        assert_eq!(membership.unresolved_pieces(&goal).unwrap(), 0);
        assert!(
            membership.take_warnings().is_empty(),
            "local unregistered seed must not warn"
        );
    }
}
