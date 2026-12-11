//! The order `tasks decay --apply` writes its set in (§7 of the task lifetimes design).

use std::collections::{BTreeMap, BTreeSet};

use super::select::Snapshot;
use crate::model::TaskId;

/// Members before their goals (required); where that allows, a dependent before what it
/// depends on; ties by project, then id.
pub(crate) fn write_order(set: &BTreeSet<TaskId>, snapshot: &Snapshot) -> Vec<TaskId> {
    let in_set = |ids: Vec<TaskId>| -> Vec<TaskId> {
        ids.into_iter().filter(|id| set.contains(id)).collect()
    };
    let members: BTreeMap<&TaskId, Vec<TaskId>> = set
        .iter()
        .map(|id| (id, in_set(snapshot.members(id))))
        .collect();
    let dependents: BTreeMap<&TaskId, Vec<TaskId>> = set
        .iter()
        .map(|id| (id, in_set(snapshot.dependents_of(id))))
        .collect();
    let mut written: BTreeSet<TaskId> = BTreeSet::new();
    let mut order = Vec::with_capacity(set.len());
    while order.len() < set.len() {
        let unwritten = |ids: &[TaskId]| ids.iter().any(|id| !written.contains(id));
        // Kahn over the required edges: a goal waits for every member in the set. The
        // set's member links form no cycle (a goal on one is held), so one is available.
        let next = set
            .iter()
            .filter(|id| !written.contains(*id) && !unwritten(&members[id]))
            .min_by_key(|id| (unwritten(&dependents[id]), &id.prefix, *id))
            .expect("the set's member links form no cycle")
            .clone();
        written.insert(next.clone());
        order.push(next);
    }
    order
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claims::ClaimSnapshot;
    use crate::decay::fixture::*;

    fn order(scans: Vec<(&str, bool, Vec<crate::model::Task>)>, set: &[&str]) -> Vec<String> {
        let snapshot = snapshot_with(scans, ClaimSnapshot::default(), BTreeMap::new());
        let set: BTreeSet<TaskId> = set.iter().map(|t| id(t)).collect();
        write_order(&set, &snapshot)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_child_is_written_before_its_goal() {
        let tasks = vec![
            stale("aa-000001", ""),
            stale("aa-000002", "parent: aa-000001\n"),
        ];
        assert_eq!(
            order(vec![("aa", true, tasks)], &["aa-000001", "aa-000002"]),
            ["aa-000002", "aa-000001"]
        );
    }

    #[test]
    fn a_piece_in_another_project_is_written_before_its_goal() {
        let scans = vec![
            (
                "aa",
                true,
                vec![stale("aa-000001", "pieces: [bb-000001]\n")],
            ),
            ("bb", true, vec![stale("bb-000001", "")]),
        ];
        assert_eq!(
            order(scans, &["aa-000001", "bb-000001"]),
            ["bb-000001", "aa-000001"]
        );
    }

    #[test]
    fn a_dependent_is_written_before_its_prerequisite() {
        let tasks = vec![
            stale("aa-000001", ""),
            stale("aa-000002", "depends: [aa-000001]\n"),
        ];
        assert_eq!(
            order(vec![("aa", true, tasks)], &["aa-000001", "aa-000002"]),
            ["aa-000002", "aa-000001"]
        );
    }

    #[test]
    fn a_goal_that_depends_on_its_own_child_writes_the_child_first() {
        let tasks = vec![
            stale("aa-000001", "depends: [aa-000002]\n"),
            stale("aa-000002", "parent: aa-000001\n"),
        ];
        assert_eq!(
            order(vec![("aa", true, tasks)], &["aa-000001", "aa-000002"]),
            ["aa-000002", "aa-000001"]
        );
    }

    #[test]
    fn ties_break_by_project_then_id_whatever_the_scan_order() {
        let forward = vec![
            (
                "aa",
                true,
                vec![stale("aa-000002", ""), stale("aa-000001", "")],
            ),
            ("bb", true, vec![stale("bb-000001", "")]),
        ];
        let shuffled = vec![
            ("bb", true, vec![stale("bb-000001", "")]),
            (
                "aa",
                true,
                vec![stale("aa-000001", ""), stale("aa-000002", "")],
            ),
        ];
        let set = ["bb-000001", "aa-000002", "aa-000001"];
        let expected = ["aa-000001", "aa-000002", "bb-000001"];
        assert_eq!(order(forward, &set), expected);
        assert_eq!(order(shuffled, &set), expected);
    }

    #[test]
    fn links_to_tasks_outside_the_set_do_not_order_it() {
        let tasks = vec![
            stale("aa-000001", ""),
            stale("aa-000002", "parent: aa-000003\ndepends: [aa-000001]\n"),
            stale("aa-000003", ""),
        ];
        assert_eq!(
            order(vec![("aa", true, tasks)], &["aa-000001", "aa-000003"]),
            ["aa-000001", "aa-000003"]
        );
    }
}
