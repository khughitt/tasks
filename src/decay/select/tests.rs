//! `select` over hand-built scans: one case per exemption and per hold, their order,
//! and the fixed point.

use super::*;
use crate::claims::{Claim, Park, WaitingOn};
use crate::decay::fixture::*;
use serde_json::json;

/// A todo with a note at `FRESH`.
fn fresh(task: &str, frontmatter: &str) -> Task {
    record(task, "todo", frontmatter, &[(FRESH, "worked on it")])
}

fn snapshot(tasks: Vec<Task>) -> Snapshot {
    snapshot_with(
        vec![("aa", true, tasks)],
        ClaimSnapshot::default(),
        BTreeMap::new(),
    )
}

fn run(snapshot: &Snapshot) -> Selection {
    select(snapshot, &["aa".to_string()], &Lifetimes::built_in())
}

fn decayed(selection: &Selection) -> Vec<String> {
    selection.set.keys().map(ToString::to_string).collect()
}

fn exempt_reason(selection: &Selection, task: &str) -> Option<Exemption> {
    selection
        .exempt
        .iter()
        .find(|(t, _)| t.to_string() == task)
        .map(|(_, reason)| *reason)
}

fn hold_of(selection: &Selection, task: &str) -> Option<(Hold, Option<String>)> {
    selection
        .held
        .iter()
        .find(|(t, _, _)| t.to_string() == task)
        .map(|(_, by, holder)| (*by, holder.as_ref().map(ToString::to_string)))
}

fn claim() -> Claim {
    serde_json::from_value(json!({
        "owner": "o", "session": "s", "host": "h", "worktree": "/w",
        "started": NOW, "seen": NOW
    }))
    .unwrap()
}

fn park() -> Park {
    Park {
        owner: "o".into(),
        session: "s".into(),
        host: "h".into(),
        worktree: "/w".into(),
        at: OLD.into(),
        next_step: "next".into(),
        waiting_on: WaitingOn::Agent,
        reason: None,
        needs: None,
        conditions: None,
        pins: Vec::new(),
        minutes: None,
        decision_id: None,
        awaited_decision: None,
        title: "Parked".into(),
    }
}

#[test]
fn a_stale_candidate_decays_with_its_class_and_age() {
    let selection = run(&snapshot(vec![stale("aa-000001", "")]));
    let due = selection.set[&id("aa-000001")];
    assert_eq!(due.class, Class::Default);
    assert_eq!(due.last_attention, at(OLD));
    assert_eq!(due.age_days, 334);
    assert_eq!(due.lifetime_days, 30);
    assert!(selection.held.is_empty() && selection.exempt.is_empty());
}

#[test]
fn only_open_unstarted_statuses_past_their_lifetime_are_candidates() {
    let tasks = vec![
        record("aa-000001", "idea", "", &[]),
        record("aa-000002", "blocked", "", &[]),
        record("aa-000003", "doing", "", &[]),
        record("aa-000004", "shelved", "", &[]),
        fresh("aa-000005", ""),
        record(
            "aa-000006",
            "done",
            &format!("completed: {OLD}\nclosed: {OLD}\n"),
            &[],
        ),
    ];
    let selection = run(&snapshot(tasks));
    assert_eq!(decayed(&selection), ["aa-000001", "aa-000002"]);
}

#[test]
fn past_its_lifetime_is_strict() {
    // Exactly 30 days without attention is not past a 30-day lifetime; one second more is.
    let on_the_day = record("aa-000001", "todo", "", &[("2026-11-01T00:00:00Z", "note")]);
    let past = record("aa-000002", "todo", "", &[("2026-10-31T23:59:59Z", "note")]);
    let snap = snapshot(vec![on_the_day, past]);
    let lifetimes = Lifetimes::built_in();
    let none = BTreeSet::new();
    assert_eq!(
        snap.decide(&id("aa-000001"), &lifetimes, &none),
        Decision::WithinLifetime
    );
    assert!(matches!(
        snap.decide(&id("aa-000002"), &lifetimes, &none),
        Decision::Decay(Due { age_days: 30, .. })
    ));
}

#[test]
fn each_exemption_keeps_a_stale_candidate() {
    let cases: Vec<(Task, Exemption)> = vec![
        (
            stale("aa-000002", ""),
            Exemption::Park, // parked in the store, below
        ),
        (
            record(
                "aa-000003",
                "todo",
                "",
                &[(OLD, "parked (waiting on user): choose")],
            ),
            Exemption::Park,
        ),
        (
            stale("aa-000004", "awaiting_user: true\n"),
            Exemption::Decision,
        ),
        (
            stale("aa-000005", "defer: 2026-12-20\n"),
            Exemption::Deferred,
        ),
        (stale("aa-000006", "every: 7d\n"), Exemption::Recurring),
        (stale("aa-000007", ""), Exemption::Retained),
        (stale("aa-000008", "tags: [keep]\n"), Exemption::Keep),
        (stale("aa-000009", "tags: [halt]\n"), Exemption::Halt),
        (stale("aa-00000a", "lane: true\n"), Exemption::Lane),
        (stale("aa-00000b", "priority: 1\n"), Exemption::Priority),
        (stale("aa-00000c", "priority: 0\n"), Exemption::Priority),
    ];
    let mut tasks = vec![stale("aa-000001", "")];
    tasks.extend(cases.iter().map(|(task, _)| task.clone()));
    let claims = ClaimSnapshot::from_parts(
        BTreeMap::from([("aa-000001".to_string(), (claim(), Liveness::Live))]),
        BTreeMap::from([("aa-000002".to_string(), park())]),
        BTreeMap::new(),
    );
    let clearances = BTreeMap::from([(
        id("aa-000007"),
        Clearance::NotClear("kept item /data/a is owned by session:x".into()),
    )]);
    let selection = run(&snapshot_with(
        vec![("aa", true, tasks)],
        claims,
        clearances,
    ));
    assert_eq!(
        exempt_reason(&selection, "aa-000001"),
        Some(Exemption::Claim)
    );
    for (task, reason) in &cases {
        let name = task.id.to_string();
        assert_eq!(exempt_reason(&selection, &name), Some(*reason), "{name}");
    }
    assert!(selection.set.is_empty(), "{:?}", decayed(&selection));
    assert_eq!(
        selection.warnings,
        [
            "aa-000007 is exempt as retained: its custody is not cleared: \
          kept item /data/a is owned by session:x"
        ]
    );
}

#[test]
fn a_stale_claim_and_a_later_resume_do_not_exempt() {
    let resumed = record(
        "aa-000002",
        "todo",
        "",
        &[(OLD, "parked (waiting on user): choose"), (OLD, "resumed")],
    );
    let claims = ClaimSnapshot::from_parts(
        BTreeMap::from([(
            "aa-000001".to_string(),
            (claim(), Liveness::Stale("dead".into())),
        )]),
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let selection = run(&snapshot_with(
        vec![("aa", true, vec![stale("aa-000001", ""), resumed])],
        claims,
        BTreeMap::new(),
    ));
    assert_eq!(decayed(&selection), ["aa-000001", "aa-000002"]);
}

#[test]
fn an_unverifiable_claim_exempts() {
    let claims = ClaimSnapshot::from_parts(
        BTreeMap::from([(
            "aa-000001".to_string(),
            (claim(), Liveness::Unverifiable("other view".into())),
        )]),
        BTreeMap::new(),
        BTreeMap::new(),
    );
    let selection = run(&snapshot_with(
        vec![("aa", true, vec![stale("aa-000001", "")])],
        claims,
        BTreeMap::new(),
    ));
    assert_eq!(
        exempt_reason(&selection, "aa-000001"),
        Some(Exemption::Claim)
    );
}

#[test]
fn the_first_exemption_in_order_is_reported() {
    let selection = run(&snapshot(vec![stale(
        "aa-000001",
        "tags: [keep]\npriority: 1\n",
    )]));
    assert_eq!(
        exempt_reason(&selection, "aa-000001"),
        Some(Exemption::Keep)
    );
}

#[test]
fn a_live_dependent_holds_its_prerequisite() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale("aa-000002", "depends: [aa-000001]\npriority: 1\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Dependent, Some("aa-000002".into())))
    );
}

#[test]
fn an_open_child_holds_its_goal() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale("aa-000002", "parent: aa-000001\npriority: 1\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Child, Some("aa-000002".into())))
    );
}

#[test]
fn an_open_parent_holds_its_stale_child() {
    // The goal stays open (exempt as P1), so it leaves the set and holds its child. A
    // fresh goal would not show this: its attention keeps its children fresh too.
    let selection = run(&snapshot(vec![
        stale("aa-000001", "priority: 1\n"),
        stale("aa-000002", "parent: aa-000001\n"),
    ]));
    assert!(selection.set.is_empty(), "{:?}", decayed(&selection));
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Parent, Some("aa-000001".into())))
    );
}

#[test]
fn a_doing_parent_holds_its_stale_child() {
    let selection = run(&snapshot(vec![
        record("aa-000001", "doing", "", &[(OLD, "started")]),
        stale("aa-000002", "parent: aa-000001\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Parent, Some("aa-000001".into())))
    );
}

#[test]
fn a_lane_parent_does_not_hold() {
    // A lane is always exempt; holding would keep its whole subtree from decaying.
    let selection = run(&snapshot(vec![
        stale("aa-000001", "lane: true\n"),
        stale("aa-000002", "parent: aa-000001\n"),
    ]));
    assert_eq!(decayed(&selection), ["aa-000002"]);
}

#[test]
fn a_closed_parent_does_not_hold() {
    let closed = format!("completed: {OLD}\nclosed: {OLD}\n");
    let selection = run(&snapshot(vec![
        record("aa-000001", "done", &closed, &[]),
        stale("aa-000002", "parent: aa-000001\n"),
        record("aa-000003", "dropped", &closed, &[]),
        stale("aa-000004", "parent: aa-000003\n"),
    ]));
    assert_eq!(decayed(&selection), ["aa-000002", "aa-000004"]);
}

#[test]
fn a_parent_naming_a_pre_move_id_holds() {
    let snap = snapshot_with(
        vec![
            (
                "aa",
                true,
                vec![
                    stale("aa-000001", "priority: 1\n"),
                    stale("aa-000002", "parent: bb-000001\n"),
                ],
            ),
            (
                "bb",
                true,
                vec![record(
                    "bb-000001",
                    "moved",
                    &format!("moved_to: aa-000001\nclosed: {OLD}\n"),
                    &[],
                )],
            ),
        ],
        ClaimSnapshot::default(),
        BTreeMap::new(),
    );
    let selection = run(&snap);
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Parent, Some("aa-000001".into())))
    );
}

#[test]
fn an_open_piece_holds_its_goal() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", "depends: [aa-000002]\npieces: [aa-000002]\n"),
        stale("aa-000002", "priority: 1\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Piece, Some("aa-000002".into())))
    );
}

#[test]
fn a_goal_the_tracker_would_offer_for_closeout_is_held() {
    let done = format!("completed: {OLD}\nclosed: {OLD}\nparent: aa-000001\n");
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        record("aa-000002", "done", &done, &[]),
        record("aa-000003", "done", &done, &[]),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Closeout, None))
    );
}

#[test]
fn a_wake_target_of_a_shelf_is_held() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        record("aa-000002", "shelved", "wake_on: [aa-000001]\n", &[]),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Wake, Some("aa-000002".into())))
    );
}

#[test]
fn a_child_and_piece_cycle_is_held() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale(
            "aa-000002",
            "parent: aa-000001\ndepends: [aa-000001]\npieces: [aa-000001]\n",
        ),
    ]));
    assert_eq!(hold_of(&selection, "aa-000001"), Some((Hold::Cycle, None)));
    assert_eq!(hold_of(&selection, "aa-000002"), Some((Hold::Cycle, None)));
    assert!(selection.set.is_empty());
}

#[test]
fn the_first_hold_in_order_is_reported() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale("aa-000002", "depends: [aa-000001]\npriority: 1\n"),
        record("aa-000003", "shelved", "wake_on: [aa-000001]\n", &[]),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Dependent, Some("aa-000002".into())))
    );
}

#[test]
fn a_dependent_is_reported_before_a_parent() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", "priority: 1\n"),
        stale("aa-000002", "parent: aa-000001\n"),
        stale("aa-000003", "depends: [aa-000002]\npriority: 1\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Dependent, Some("aa-000003".into())))
    );
}

#[test]
fn a_stale_goal_decays_with_its_stale_children_and_is_held_by_one_that_stays() {
    let child = "parent: aa-000001\n";
    let together = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale("aa-000002", child),
        stale("aa-000003", child),
    ]));
    assert_eq!(decayed(&together), ["aa-000001", "aa-000002", "aa-000003"]);

    // One child that stays open (here exempt as P1) holds the goal, and the held goal
    // holds its other stale child.
    let held = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale("aa-000002", child),
        stale("aa-000003", &format!("{child}priority: 1\n")),
    ]));
    assert!(held.set.is_empty(), "{:?}", decayed(&held));
    assert_eq!(
        hold_of(&held, "aa-000001"),
        Some((Hold::Child, Some("aa-000003".into())))
    );
    assert_eq!(
        hold_of(&held, "aa-000002"),
        Some((Hold::Parent, Some("aa-000001".into())))
    );
}

#[test]
fn a_stale_chain_decays_together_and_is_held_together() {
    // a depends on b.
    let a = || stale("aa-000001", "depends: [aa-000002]\n");
    let together = run(&snapshot(vec![a(), stale("aa-000002", "")]));
    assert_eq!(decayed(&together), ["aa-000001", "aa-000002"]);

    // A third task that stays open (exempt as P1) depends on a: a is held, and so is b.
    let held = run(&snapshot(vec![
        a(),
        stale("aa-000002", ""),
        stale("aa-000003", "depends: [aa-000001]\npriority: 1\n"),
    ]));
    assert!(held.set.is_empty(), "{:?}", decayed(&held));
    assert_eq!(
        hold_of(&held, "aa-000001"),
        Some((Hold::Dependent, Some("aa-000003".into())))
    );
    assert_eq!(
        hold_of(&held, "aa-000002"),
        Some((Hold::Dependent, Some("aa-000001".into())))
    );
}

#[test]
fn a_done_recurrence_holds_and_a_plain_done_dependent_does_not() {
    let done = format!("completed: {OLD}\nclosed: {OLD}\nlast_done: {OLD}\n");
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        record(
            "aa-000002",
            "done",
            &format!("{done}every: 7d\ndepends: [aa-000001]\n"),
            &[],
        ),
        stale("aa-000003", ""),
        record(
            "aa-000004",
            "done",
            &format!("completed: {OLD}\nclosed: {OLD}\ndepends: [aa-000003]\n"),
            &[],
        ),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Dependent, Some("aa-000002".into())))
    );
    assert!(selection.set.contains_key(&id("aa-000003")));
}

#[test]
fn a_dependent_naming_a_pre_move_id_holds() {
    let snap = snapshot_with(
        vec![
            (
                "aa",
                true,
                vec![
                    stale("aa-000002", ""),
                    stale("aa-000003", "depends: [bb-000001]\npriority: 1\n"),
                ],
            ),
            (
                "bb",
                true,
                vec![record(
                    "bb-000001",
                    "moved",
                    &format!("moved_to: aa-000002\nclosed: {OLD}\n"),
                    &[],
                )],
            ),
        ],
        ClaimSnapshot::default(),
        BTreeMap::new(),
    );
    let selection = run(&snap);
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Dependent, Some("aa-000003".into())))
    );
}

#[test]
fn a_project_with_decay_disabled_contributes_holds_and_no_candidates() {
    let snap = snapshot_with(
        vec![
            ("aa", true, vec![stale("aa-000001", "")]),
            (
                "bb",
                false,
                vec![stale("bb-000001", "depends: [aa-000001]\n")],
            ),
        ],
        ClaimSnapshot::default(),
        BTreeMap::new(),
    );
    let selection = select(
        &snap,
        &["aa".to_string(), "bb".to_string()],
        &Lifetimes::built_in(),
    );
    assert!(selection.set.is_empty(), "{:?}", decayed(&selection));
    assert_eq!(
        hold_of(&selection, "aa-000001"),
        Some((Hold::Dependent, Some("bb-000001".into())))
    );
    assert_eq!(hold_of(&selection, "bb-000001"), None);
}

#[test]
fn clearance_is_evaluated_only_for_a_due_candidate_no_earlier_exemption_keeps() {
    let snap = snapshot(vec![
        stale("aa-000001", ""),
        fresh("aa-000002", ""),
        stale("aa-000003", "defer: 2026-12-20\n"),
    ]);
    let selection = run(&snap);
    assert_eq!(decayed(&selection), ["aa-000001"]);
    assert_eq!(*snap.evaluated.borrow(), [id("aa-000001")]);
}

#[test]
fn lifetimes_choose_the_set() {
    let snap = snapshot(vec![
        record(
            "aa-000001",
            "todo",
            "origin: user\n",
            &[("2026-10-27T00:00:00Z", "n")],
        ),
        record(
            "aa-000002",
            "todo",
            "tags: [feedback]\n",
            &[("2026-11-10T00:00:00Z", "n")],
        ),
    ]);
    let built_in = run(&snap);
    assert_eq!(decayed(&built_in), ["aa-000002"]);
    let shorter = Lifetimes::built_in()
        .with_overrides(&["user=30d".to_string(), "feedback=30d".to_string()])
        .unwrap();
    let selection = select(&snap, &["aa".to_string()], &shorter);
    assert_eq!(decayed(&selection), ["aa-000001"]);
}

#[test]
fn a_live_dependent_outside_a_cycle_still_holds_a_member_first() {
    let selection = run(&snapshot(vec![
        stale("aa-000001", ""),
        stale(
            "aa-000002",
            "parent: aa-000001\ndepends: [aa-000001]\npieces: [aa-000001]\n",
        ),
        stale("aa-000003", "depends: [aa-000002]\npriority: 1\n"),
    ]));
    assert_eq!(
        hold_of(&selection, "aa-000002"),
        Some((Hold::Dependent, Some("aa-000003".into())))
    );
    assert_eq!(hold_of(&selection, "aa-000001"), Some((Hold::Cycle, None)));
}
