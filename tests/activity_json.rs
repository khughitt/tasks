//! The `activity` field on JSON task rows: the score that colours a title, published on
//! every multi-task view that colours titles with it (docs/task-model.md, JSON and errors).

mod common;
use common::{TestEnv, id_of};
use serde_json::Value;
use std::path::Path;

fn add(env: &TestEnv, dir: &Path, title: &str, extra: &[&str]) -> String {
    let mut args = vec!["add", title];
    args.extend_from_slice(extra);
    id_of(env.json(dir, &args))
}

/// Moves a fresh record's only dated events to 2020, where its direct activity rounds to 0.
fn cool(dir: &Path, id: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let cooled: Vec<String> = text
        .lines()
        .map(|line| match line.split_once(": ") {
            Some((key @ ("created" | "updated"), _)) => format!("{key}: 2020-01-01T00:00:00Z"),
            _ => line.to_string(),
        })
        .collect();
    std::fs::write(&path, cooled.join("\n") + "\n").unwrap();
}

/// The first object with this `id` anywhere in `value`.
fn find<'a>(value: &'a Value, id: &str) -> Option<&'a Value> {
    match value {
        Value::Object(map) if map.get("id").is_some_and(|found| found == id) => Some(value),
        Value::Object(map) => map.values().find_map(|inner| find(inner, id)),
        Value::Array(items) => items.iter().find_map(|inner| find(inner, id)),
        _ => None,
    }
}

fn row<'a>(out: &'a Value, id: &str) -> &'a Value {
    find(out, id).unwrap_or_else(|| panic!("no row for {id}: {out}"))
}

fn mentions_activity(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key("activity") || map.values().any(mentions_activity),
        Value::Array(items) => items.iter().any(mentions_activity),
        _ => false,
    }
}

#[test]
fn tree_rows_carry_hot_cold_and_neighbour_activity_at_every_depth() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = add(&env, &dir, "Goal", &[]);
    let child = add(&env, &dir, "Child", &["--parent", &goal]);
    let leaf = add(&env, &dir, "Leaf", &["--parent", &child]);
    let cold = add(&env, &dir, "Cold", &[]);
    for id in [&goal, &child, &cold] {
        cool(&dir, id);
    }
    let tree = env.json(&dir, &["tree"]);
    assert_eq!(row(&tree, &leaf)["activity"], 1.0);
    // One hop: 0.75 of the only child's score, stored as step 191 of 255.
    assert_eq!(row(&tree, &child)["activity"], 0.749);
    // Two hops away is out of reach, and a cold score is 0.0, not a missing key.
    assert_eq!(row(&tree, &goal)["activity"], 0.0);
    assert_eq!(row(&tree, &cold)["activity"], 0.0);
}

#[test]
fn every_view_that_colours_titles_by_activity_publishes_it() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let lane = add(&env, &dir, "Lane", &["--lane"]);
    let pick = add(&env, &dir, "Pick", &["--parent", &lane]);
    let goal = add(&env, &dir, "Goal", &["--origin", "user"]);
    let piece = add(&env, &dir, "Piece", &["--parent", &goal]);
    let first = add(&env, &dir, "First", &[]);
    let stale = add(&env, &dir, "Second", &["--depends", &first]);
    cool(&dir, &stale);
    let parked = add(&env, &dir, "Parked", &[]);
    env.json(&dir, &["start", &parked]);
    env.json(
        &dir,
        &[
            "park",
            &parked,
            "run the pilot",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
        ],
    );
    let doing = add(&env, &dir, "Doing", &[]);
    env.json(&dir, &["start", &doing]);
    for (args, id) in [
        (&["list"][..], &first),
        (&["search", "First"], &first),
        (&["ready"], &first),
        (&["tree"], &piece),
        (&["list", "--parked"], &parked),
        (&["quiet"], &parked),
        (&["goals"], &goal),
        (&["lanes"], &lane),
        (&["lanes"], &pick),
        (&["blockers"], &first),
        (&["prime"], &first),
        (&["prime"], &parked),
        (&["prime"], &doing),
        (&["prime"], &piece),
        (&["prime"], &lane),
    ] {
        let out = env.json(&dir, args);
        let row = find(&out, id).unwrap_or_else(|| panic!("{args:?} has no {id}: {out}"));
        assert_eq!(row["activity"], 1.0, "{args:?}: {row}");
    }
    // `sample` draws only tasks untouched for a week: 0.55 of the hot prerequisite's score.
    let sample = env.json(&dir, &["sample"]);
    assert_eq!(row(&sample, &stale)["activity"], 0.549, "{sample}");
}

#[test]
fn bounded_single_task_and_log_views_leave_activity_out() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let lane = add(&env, &dir, "Lane", &["--lane"]);
    add(&env, &dir, "Pick", &["--parent", &lane]);
    let task = add(&env, &dir, "Task", &[]);
    let parked = add(&env, &dir, "Parked", &[]);
    env.json(&dir, &["start", &parked]);
    env.json(&dir, &["park", &parked, "resume the parser"]);
    let doing = add(&env, &dir, "Doing", &[]);
    env.json(&dir, &["start", &doing]);
    for args in [
        &["prime", "--summary"][..],
        &["show", &task],
        &["next"],
        &["recent"],
        &["graph"],
        &["graph", "--activity"],
    ] {
        let out = env.json(&dir, args);
        assert!(!mentions_activity(&out), "{args:?}: {out}");
    }
}

#[test]
fn a_blocker_outside_the_scanned_scope_omits_activity() {
    let mut env = TestEnv::new();
    let ops = env.init("ops");
    let sci = env.init("sci");
    let foreign = add(&env, &ops, "Foreign", &[]);
    add(&env, &sci, "Waits", &["--depends", &foreign]);
    let narrow = env.json(&sci, &["blockers"]);
    assert!(row(&narrow, &foreign).get("activity").is_none(), "{narrow}");
    let wide = env.json(&sci, &["blockers", "--all-projects"]);
    assert_eq!(row(&wide, &foreign)["activity"], 1.0, "{wide}");
}
