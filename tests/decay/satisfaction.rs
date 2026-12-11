//! A decayed task satisfies nothing: no dependent becomes ready, no shelf wakes and no
//! goal completes because something decayed (§6 of the task lifetimes design).

use crate::common::decayed::decay_record;
use crate::common::{TestEnv, id_of};
use serde_json::Value;
use std::path::Path;

fn add(env: &TestEnv, dir: &Path, title: &str, extra: &[&str]) -> String {
    let mut args = vec!["add", title];
    args.extend_from_slice(extra);
    id_of(env.json(dir, &args))
}

fn ids(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not an array: {value}"))
        .iter()
        .map(|row| {
            row.get("id")
                .or_else(|| row.get("task").and_then(|task| task.get("id")))
                .and_then(Value::as_str)
                .unwrap_or_else(|| panic!("no id: {row}"))
                .to_string()
        })
        .collect()
}

fn warnings(value: &Value) -> Vec<String> {
    value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

fn refusal(env: &TestEnv, dir: &Path, args: &[&str]) -> (String, String) {
    let out = env.cmd(dir).args(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "tasks {args:?} should refuse:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stderr).unwrap();
    (
        v["error"]["kind"].as_str().unwrap().to_string(),
        v["error"]["detail"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

/// Inserts `line` before the record's `depends` line.
fn raw_line(dir: &Path, id: &str, line: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        path,
        text.replacen("\ndepends:", &format!("\n{line}\ndepends:"), 1),
    )
    .unwrap();
}

fn remedy(id: &str) -> String {
    format!("{id} (decayed: tasks revive {id}, or tasks edit {id} --rm-tag decayed)")
}

#[test]
fn decayed_prerequisite_keeps_its_dependent_out_of_ready() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let dropped = add(&env, &dir, "Dropped", &[]);
    let waiting = add(&env, &dir, "Waits on the decayed one", &[]);
    let released = add(&env, &dir, "Waits on the dropped one", &[]);
    env.json(&dir, &["dep", &waiting, "--on", &decayed]);
    env.json(&dir, &["dep", &released, "--on", &dropped]);
    decay_record(&dir, &decayed);
    env.json(&dir, &["drop", &dropped, "not needed"]);
    let ready = ids(&env.json(&dir, &["ready"])["tasks"]);
    assert!(!ready.contains(&waiting), "{ready:?}");
    assert!(ready.contains(&released), "{ready:?}");
}

#[test]
fn done_refuses_over_a_decayed_dependency() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let leaf = add(&env, &dir, "Leaf", &[]);
    env.json(&dir, &["dep", &leaf, "--on", &decayed]);
    decay_record(&dir, &decayed);
    let (kind, detail) = refusal(&env, &dir, &["done", &leaf]);
    assert_eq!(kind, "open_dependencies");
    assert!(detail.contains(&remedy(&decayed)), "{detail}");
}

#[test]
fn goal_done_refuses_over_a_decayed_non_member_prerequisite() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let goal = add(&env, &dir, "Goal", &[]);
    let child = add(&env, &dir, "Child", &["--parent", &goal]);
    let decayed = add(&env, &dir, "Prerequisite", &[]);
    env.json(&dir, &["dep", &goal, "--on", &decayed]);
    env.json(&dir, &["done", &child]);
    decay_record(&dir, &decayed);
    let (kind, detail) = refusal(&env, &dir, &["done", &goal]);
    assert_eq!(kind, "open_dependencies");
    assert!(detail.contains(&remedy(&decayed)), "{detail}");
}

#[test]
fn decayed_wake_target_does_not_wake_its_shelf() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let dropped = add(&env, &dir, "Dropped", &[]);
    let shelf = add(&env, &dir, "Shelf", &[]);
    let due = add(&env, &dir, "Shelf at its checkpoint", &[]);
    let control = add(&env, &dir, "Shelf on a dropped target", &[]);
    for (id, target) in [(&shelf, &decayed), (&due, &decayed), (&control, &dropped)] {
        env.json(
            &dir,
            &["shelve", id, "--wake-on", target, "--defer", "30d", "later"],
        );
    }
    decay_record(&dir, &decayed);
    env.json(&dir, &["drop", &dropped, "not needed"]);
    let path = dir.join(format!("tasks/{due}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let defer = text
        .lines()
        .find(|line| line.starts_with("defer: "))
        .unwrap()
        .to_string();
    std::fs::write(&path, text.replacen(&defer, "defer: 2026-01-01", 1)).unwrap();

    assert_eq!(env.json(&dir, &["show", &shelf])["needs_review"], false);
    let due_view = env.json(&dir, &["show", &due]);
    assert_eq!(due_view["review_reason"], "woken", "{due_view}");
    assert_eq!(
        env.json(&dir, &["show", &control])["review_reason"],
        "woken"
    );
    let queue = ids(&env.json(&dir, &["list", "--needs-review"])["tasks"]);
    assert!(!queue.contains(&shelf), "{queue:?}");
}

#[test]
fn idea_reviewed_between_decay_and_confirmation_reads_as_woken() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let confirmed = add(&env, &dir, "Decays, then confirmed", &[]);
    let standing = add(&env, &dir, "Decays and stays decayed", &[]);
    let woken = add(&env, &dir, "Idea", &["--status", "idea"]);
    let waiting = add(&env, &dir, "Control idea", &["--status", "idea"]);
    env.json(&dir, &["dep", &woken, "--on", &confirmed]);
    env.json(&dir, &["dep", &waiting, "--on", &standing]);
    for id in [&woken, &waiting] {
        raw_line(
            &dir,
            id,
            "reviewed: true\nreviewed_at: 2026-11-02T00:00:00Z",
        );
    }
    // Decay at 2026-11-01, review on 2026-11-02, confirmation now.
    decay_record(&dir, &confirmed);
    decay_record(&dir, &standing);
    env.json(&dir, &["edit", &confirmed, "--rm-tag", "decayed"]);
    let view = env.json(&dir, &["show", &woken]);
    assert_eq!(view["review_reason"], "woken", "{view}");
    let view = env.json(&dir, &["show", &waiting]);
    assert_eq!(view["needs_review"], false, "{view}");
}

#[test]
fn confirmed_drop_satisfies_its_dependents() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let waiting = add(&env, &dir, "Waits", &[]);
    env.json(&dir, &["dep", &waiting, "--on", &decayed]);
    decay_record(&dir, &decayed);
    assert!(!ids(&env.json(&dir, &["ready"])["tasks"]).contains(&waiting));
    env.json(&dir, &["edit", &decayed, "--rm-tag", "decayed"]);
    assert!(ids(&env.json(&dir, &["ready"])["tasks"]).contains(&waiting));
    env.json(&dir, &["done", &waiting]);
}

#[test]
fn blockers_shows_a_decayed_prerequisite_as_an_open_one() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let waiting = add(&env, &dir, "Waits", &[]);
    env.json(&dir, &["dep", &waiting, "--on", &decayed]);
    decay_record(&dir, &decayed);
    let out = env.json(&dir, &["blockers"]);
    let rows = out["blockers"].as_array().unwrap();
    let row = rows
        .iter()
        .find(|row| row["id"] == decayed.as_str())
        .unwrap_or_else(|| panic!("no row for the decayed prerequisite: {out}"));
    assert_eq!(row["direct_work_count"], 1, "{row}");
    assert!(
        rows.iter().all(|row| row["id"] != waiting.as_str()),
        "{out}"
    );
}

#[test]
fn goal_with_a_decayed_child_is_not_offered_and_done_refuses() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let goal = add(&env, &dir, "Goal", &[]);
    let done = add(&env, &dir, "Finished child", &["--parent", &goal]);
    let decayed = add(&env, &dir, "Decayed child", &["--parent", &goal]);
    env.json(&dir, &["done", &done]);
    decay_record(&dir, &decayed);
    let prime = env.json(&dir, &["prime"]);
    assert!(!ids(&prime["closeout"]).contains(&goal), "{prime}");
    assert!(
        !warnings(&prime).iter().any(|w| w.contains(&goal)),
        "{prime}"
    );
    let (kind, detail) = refusal(&env, &dir, &["done", &goal]);
    assert_eq!(kind, "decayed_goal_members");
    assert!(
        detail.contains(&format!("tasks revive {decayed}")),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("tasks edit {decayed} --rm-tag decayed")),
        "{detail}"
    );
    let forced = env.json(&dir, &["done", &goal, "--force"]);
    assert!(
        warnings(&forced).contains(&format!(
            "{goal} forced completion: decayed members: {decayed}"
        )),
        "{forced}"
    );
}

#[test]
fn goal_with_decayed_and_open_members_lists_both() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let goal = add(&env, &dir, "Goal", &[]);
    let open = add(&env, &dir, "Open child", &["--parent", &goal]);
    let decayed = add(&env, &dir, "Decayed child", &["--parent", &goal]);
    decay_record(&dir, &decayed);
    let (kind, detail) = refusal(&env, &dir, &["done", &goal]);
    assert_eq!(kind, "decayed_goal_members");
    let at_decayed = detail.find(decayed.as_str()).unwrap();
    let at_open = detail.find(open.as_str()).unwrap();
    assert!(at_decayed < at_open, "{detail}");
}

#[test]
fn goal_with_a_decayed_piece_refuses_with_decayed_goal_members() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let piece = add(&env, &bb, "Piece", &[]);
    let hub = add(&env, &aa, "Hub", &[]);
    env.json(&aa, &["edit", &hub, "--piece", &piece]);
    decay_record(&bb, &piece);
    let (kind, detail) = refusal(&env, &aa, &["done", &hub]);
    assert_eq!(kind, "decayed_goal_members", "{detail}");
    assert!(
        detail.contains(&format!("tasks revive {piece}")),
        "{detail}"
    );

    // A goal that depends on its own decayed child is held the same way.
    let goal = add(&env, &aa, "Goal", &[]);
    let child = add(&env, &aa, "Child", &["--parent", &goal]);
    env.json(&aa, &["dep", &goal, "--on", &child]);
    decay_record(&aa, &child);
    assert_eq!(
        refusal(&env, &aa, &["done", &goal]).0,
        "decayed_goal_members"
    );
}

#[test]
fn prime_is_silent_about_a_goal_held_by_a_decayed_prerequisite() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let goal = add(&env, &dir, "Goal", &[]);
    let child = add(&env, &dir, "Child", &["--parent", &goal]);
    let decayed = add(&env, &dir, "Decayed prerequisite", &[]);
    let open = add(&env, &dir, "Open prerequisite", &[]);
    env.json(&dir, &["dep", &goal, "--on", &decayed]);
    env.json(&dir, &["done", &child]);
    decay_record(&dir, &decayed);
    let prime = env.json(&dir, &["prime"]);
    assert!(!ids(&prime["closeout"]).contains(&goal), "{prime}");
    assert!(
        !warnings(&prime).iter().any(|w| w.contains(&goal)),
        "{prime}"
    );
    // Open prerequisites as well: the existing line names only those.
    env.json(&dir, &["dep", &goal, "--on", &open]);
    let prime = env.json(&dir, &["prime"]);
    let expected = format!(
        "{goal} has no open children or pieces but is held by open prerequisites: {open}; it joins closeout when they close"
    );
    assert!(warnings(&prime).contains(&expected), "{prime}");
}

#[test]
fn goal_with_unresolved_and_decayed_members_keeps_the_unresolved_line() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let piece = add(&env, &bb, "Piece", &[]);
    let hub = add(&env, &aa, "Hub", &[]);
    let decayed = add(&env, &aa, "Decayed child", &["--parent", &hub]);
    env.json(&aa, &["edit", &hub, "--piece", &piece]);
    decay_record(&aa, &decayed);
    std::fs::rename(bb.join("tasks"), bb.join("offline")).unwrap();
    let prime = env.json(&aa, &["prime"]);
    assert!(!ids(&prime["closeout"]).contains(&hub), "{prime}");
    assert!(
        warnings(&prime)
            .iter()
            .any(|w| w.starts_with(&format!("{hub} has unresolved goal members:"))),
        "{prime}"
    );
}

#[test]
fn shelve_is_silent_about_a_decayed_wake_target() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let dropped = add(&env, &dir, "Dropped", &[]);
    let shelf = add(&env, &dir, "Shelf", &[]);
    decay_record(&dir, &decayed);
    env.json(&dir, &["drop", &dropped, "not needed"]);
    let out = env.json(
        &dir,
        &[
            "shelve",
            &shelf,
            "--wake-on",
            &decayed,
            "--defer",
            "30d",
            "later",
        ],
    );
    assert!(
        !warnings(&out).iter().any(|w| w.contains("already closed")),
        "{out}"
    );
    let other = add(&env, &dir, "Other shelf", &[]);
    let out = env.json(
        &dir,
        &[
            "shelve",
            &other,
            "--wake-on",
            &dropped,
            "--defer",
            "30d",
            "later",
        ],
    );
    assert!(
        warnings(&out).iter().any(|w| w.contains("already closed")),
        "{out}"
    );
}

#[test]
fn check_reports_decayed_dep_for_depends_and_wake_on() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let decayed = add(&env, &dir, "Decays", &[]);
    let waiting = add(&env, &dir, "Waits", &[]);
    let shelf = add(&env, &dir, "Shelf", &[]);
    env.json(&dir, &["dep", &waiting, "--on", &decayed]);
    env.json(
        &dir,
        &[
            "shelve",
            &shelf,
            "--wake-on",
            &decayed,
            "--defer",
            "30d",
            "later",
        ],
    );
    decay_record(&dir, &decayed);
    let report = env.check(&dir);
    let findings: Vec<&Value> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["kind"] == "decayed_dep")
        .collect();
    let mut owners: Vec<&str> = findings
        .iter()
        .map(|finding| finding["id"].as_str().unwrap())
        .collect();
    owners.sort();
    let mut expected = vec![waiting.as_str(), shelf.as_str()];
    expected.sort();
    assert_eq!(owners, expected, "{report}");
    for finding in findings {
        let detail = finding["detail"].as_str().unwrap();
        assert!(detail.contains(&decayed), "{detail}");
        assert!(
            detail.contains(&format!("tasks revive {decayed}")),
            "{detail}"
        );
    }
}

#[test]
fn park_wait_cycle_through_a_decayed_task_is_still_a_cycle() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let a = add(&env, &dir, "Cycle A", &[]);
    let b = add(&env, &dir, "Cycle B", &[]);
    let c = add(&env, &dir, "Cycle C", &[]);
    env.json(&dir, &["dep", &a, "--on", &b]);
    env.json(&dir, &["dep", &b, "--on", &c]);
    let path = dir.join(format!("tasks/{c}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []", &format!("depends: [{a}]")),
    )
    .unwrap();
    decay_record(&dir, &c);
    let (kind, _) = refusal(
        &env,
        &dir,
        &["park", &a, "wait on B", "--reason", "dependency"],
    );
    assert_eq!(kind, "cycle");
}
