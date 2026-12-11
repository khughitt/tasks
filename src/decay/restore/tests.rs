//! `restore_set` over hand-built records: the walk of Ruling 3, its reasons and order,
//! its refusals; and `mark_revived`.

use super::*;
use crate::decay::fixture::*;

const CLOSED: &str = "2026-11-01T00:00:00Z";

fn receipt(was: &str) -> String {
    format!("decayed: was {was}; class default; lifetime 30d; last attention 2026-01-01")
}

/// A record decayed from `was` at `CLOSED`.
fn decayed(task: &str, was: &str, frontmatter: &str) -> Task {
    record(
        task,
        "dropped",
        &format!("tags: [decayed]\nclosed: {CLOSED}\n{frontmatter}"),
        &[(CLOSED, &receipt(was))],
    )
}

fn open(task: &str, frontmatter: &str) -> Task {
    record(task, "todo", frontmatter, &[])
}

fn run(tasks: Vec<Task>, named: &[&str]) -> Result<RestoreSet> {
    let by_id: BTreeMap<TaskId, Task> = tasks.into_iter().map(|t| (t.id.clone(), t)).collect();
    let named: Vec<TaskId> = named.iter().map(|t| id(t)).collect();
    restore_set(&Registry::default(), &named, |wanted| {
        Ok(by_id.get(wanted).cloned())
    })
}

fn members(set: &RestoreSet) -> Vec<(String, &'static str, &'static str)> {
    set.members
        .iter()
        .map(|m| (m.id.to_string(), m.to.as_str(), m.reason.as_str()))
        .collect()
}

fn refusal(tasks: Vec<Task>, named: &[&str]) -> String {
    match run(tasks, named) {
        Err(Error::Validation(text)) => text,
        other => panic!("expected a validation refusal, got {other:?}"),
    }
}

#[test]
fn the_walk_restores_ancestors_and_prerequisites_with_their_reasons_in_order() {
    let tasks = vec![
        decayed("aa-000001", "todo", ""),
        decayed("aa-000002", "idea", "parent: aa-000001\n"),
        decayed(
            "aa-000003",
            "blocked",
            "parent: aa-000002\ndepends: [bb-000002]\n",
        ),
        decayed("bb-000001", "todo", ""),
        decayed("bb-000002", "todo", "parent: bb-000001\n"),
    ];
    let set = run(tasks, &["aa-000003"]).unwrap();
    assert_eq!(
        members(&set),
        [
            ("aa-000001".into(), "todo", "ancestor"),
            ("aa-000002".into(), "idea", "ancestor"),
            ("aa-000003".into(), "blocked", "requested"),
            ("bb-000001".into(), "todo", "ancestor"),
            ("bb-000002".into(), "todo", "prerequisite"),
        ]
    );
    assert!(set.already_open.is_empty() && set.closed_ancestors.is_empty());
}

#[test]
fn a_decayed_task_behind_an_open_prerequisite_is_restored_and_the_open_one_is_not() {
    let tasks = vec![
        decayed("aa-000001", "todo", "depends: [aa-000002]\n"),
        open("aa-000002", "depends: [aa-000003]\n"),
        decayed("aa-000003", "todo", ""),
    ];
    let set = run(tasks, &["aa-000001"]).unwrap();
    assert_eq!(
        members(&set),
        [
            ("aa-000001".into(), "todo", "requested"),
            ("aa-000003".into(), "todo", "prerequisite"),
        ]
    );
}

#[test]
fn a_dependency_cycle_ends() {
    let tasks = vec![
        decayed("aa-000001", "todo", "depends: [aa-000002]\n"),
        decayed("aa-000002", "todo", "depends: [aa-000001]\n"),
    ];
    let set = run(tasks, &["aa-000001"]).unwrap();
    assert_eq!(
        members(&set),
        [
            ("aa-000001".into(), "todo", "requested"),
            ("aa-000002".into(), "todo", "prerequisite"),
        ]
    );
}

#[test]
fn an_ancestors_own_prerequisites_are_left() {
    let tasks = vec![
        decayed("aa-000001", "todo", "depends: [aa-000003]\n"),
        decayed("aa-000002", "todo", "parent: aa-000001\n"),
        decayed("aa-000003", "todo", ""),
    ];
    let set = run(tasks, &["aa-000002"]).unwrap();
    assert_eq!(
        members(&set),
        [
            ("aa-000001".into(), "todo", "ancestor"),
            ("aa-000002".into(), "todo", "requested"),
        ]
    );
}

#[test]
fn a_named_open_id_is_passed_over_and_its_decayed_parent_restored() {
    let tasks = vec![
        decayed("aa-000001", "todo", ""),
        open("aa-000002", "parent: aa-000001\n"),
    ];
    let set = run(tasks, &["aa-000002"]).unwrap();
    assert_eq!(members(&set), [("aa-000001".into(), "todo", "ancestor")]);
    assert_eq!(set.already_open, [id("aa-000002")]);
}

#[test]
fn a_closed_ancestor_that_is_not_decayed_stays_closed_and_the_walk_stops_there() {
    let tasks = vec![
        decayed("aa-000001", "todo", ""),
        record(
            "aa-000002",
            "done",
            &format!("parent: aa-000001\nclosed: {CLOSED}\n"),
            &[],
        ),
        decayed("aa-000003", "todo", "parent: aa-000002\n"),
    ];
    let set = run(tasks, &["aa-000003"]).unwrap();
    assert_eq!(members(&set), [("aa-000003".into(), "todo", "requested")]);
    assert_eq!(set.closed_ancestors, [id("aa-000002")]);
}

#[test]
fn a_done_or_deliberately_dropped_named_id_refuses() {
    let done = record("aa-000001", "done", &format!("closed: {CLOSED}\n"), &[]);
    assert!(refusal(vec![done], &["aa-000001"]).contains("tasks edit aa-000001 --status todo"));
    let dropped = record("aa-000001", "dropped", &format!("closed: {CLOSED}\n"), &[]);
    assert!(refusal(vec![dropped], &["aa-000001"]).contains("not decayed"));
}

#[test]
fn a_member_without_one_standing_receipt_refuses_the_whole_set() {
    let bare = record(
        "aa-000002",
        "dropped",
        &format!("tags: [decayed]\nclosed: {CLOSED}\n"),
        &[],
    );
    let tasks = vec![decayed("aa-000001", "todo", "depends: [aa-000002]\n"), bare];
    let text = refusal(tasks, &["aa-000001"]);
    assert!(
        text.contains("aa-000002") && text.contains("no standing receipt"),
        "{text}"
    );
    assert!(
        text.contains("tasks edit aa-000002 --rm-tag decayed"),
        "{text}"
    );

    let twice = record(
        "aa-000001",
        "dropped",
        &format!("tags: [decayed]\nclosed: {CLOSED}\n"),
        &[(CLOSED, &receipt("todo")), (CLOSED, &receipt("blocked"))],
    );
    let text = refusal(vec![twice], &["aa-000001"]);
    assert!(
        text.contains("2 standing receipts") && text.contains("was blocked"),
        "{text}"
    );
}

#[test]
fn mark_revived_restores_each_status_with_an_explicit_now() {
    let now = "2026-12-11T09:30:00Z";
    for was in ["idea", "todo", "blocked"] {
        let mut task = record(
            "aa-000001",
            "dropped",
            &format!("tags: [x, decayed]\nclosed: {CLOSED}\nreviewed: true\n"),
            &[(CLOSED, &receipt(was))],
        );
        let to = Status::parse(was).unwrap();
        mark_revived(&Registry::default(), &mut task, to, "aa", None, now).unwrap();
        assert_eq!(task.status, to);
        assert_eq!(task.closed, None);
        assert_eq!(task.tags, ["x"]);
        assert!(!task.reviewed);
        let note = task.notes.last().unwrap();
        assert_eq!(
            (note.at.as_str(), note.text.as_str(), note.by.as_str()),
            (now, "revived", "aa")
        );
        assert!(task.notes.iter().all(|note| note.text != "reopened"));
    }
}
