//! A task held by a decayed prerequisite or member is explained where someone looks for
//! the next action (§6 of the task lifetimes design): the frontier gives the waiting
//! task a structural wait row, and `tree --deps` keeps the decayed prerequisite.

use crate::common::TestEnv;
use crate::common::decayed::{plant, plant_decayed};
use serde_json::{Value, json};

const ROOT: &str = "sci-000001";
const DECAYED: &str = "sci-000002";
const BELOW: &str = "sci-000003";
const CHILD: &str = "sci-000004";

fn rows<'a>(report: &'a Value, section: &str) -> &'a Vec<Value> {
    report[section]
        .as_array()
        .unwrap_or_else(|| panic!("{section} absent from {report}"))
}

fn row<'a>(report: &'a Value, subject: &str, kind: &str) -> &'a Value {
    let mut matches = rows(report, "waits")
        .iter()
        .filter(|row| row["subject"] == subject && row["kind"] == kind);
    let row = matches
        .next()
        .unwrap_or_else(|| panic!("no {kind} wait on {subject}: {report}"));
    assert!(matches.next().is_none(), "duplicate {kind} on {subject}");
    row
}

fn has_no_row(report: &Value, subject: &str) {
    for section in ["actions", "waits"] {
        assert!(
            rows(report, section)
                .iter()
                .all(|row| row["subject"] != subject),
            "{subject} has a {section} row: {report}"
        );
    }
}

fn gap_category(report: &Value, subject: &str, code: &str) -> String {
    report["coverage"]["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|gap| gap["subject"] == subject && gap["source"]["code"] == code)
        .unwrap_or_else(|| panic!("no {code} gap on {subject}: {report}"))["category"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn frontier_gives_a_structural_wait_row_for_a_decayed_prerequisite() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant(
        &dir,
        ROOT,
        "todo",
        &[],
        &format!("depends: [{DECAYED}]\n"),
        &[],
    );
    plant_decayed(&dir, DECAYED, "todo", &format!("depends: [{BELOW}]\n"));
    plant(&dir, BELOW, "todo", &[], "process: direct\n", &[]);

    let report = env.json(&dir, &["tree", ROOT, "--deps", "--frontier"]);
    let wait = row(&report, ROOT, "dependency_decayed");
    assert_eq!(
        wait["text"],
        format!("Dependency {DECAYED} decayed · tasks revive {DECAYED}")
    );
    assert_eq!(
        gap_category(&report, ROOT, "dependency_decayed"),
        "structural"
    );
    has_no_row(&report, DECAYED);
    // The decayed node is a closed connector: its edge stays and nothing below it is
    // walked, so its own open prerequisite is not on this root's frontier.
    assert!(rows(&report, "edges").contains(&json!({
        "from": ROOT, "to": DECAYED, "kinds": ["dependency"]
    })));
    has_no_row(&report, BELOW);
    assert!(
        rows(&report, "edges")
            .iter()
            .all(|edge| edge["to"] != BELOW),
        "{report}"
    );
}

#[test]
fn frontier_gives_a_structural_wait_row_for_a_decayed_member() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant(&dir, ROOT, "todo", &[], "", &[]);
    plant_decayed(&dir, CHILD, "todo", &format!("parent: {ROOT}\n"));
    plant(&dir, BELOW, "done", &[], &format!("parent: {ROOT}\n"), &[]);

    let report = env.json(&dir, &["tree", ROOT, "--deps", "--frontier"]);
    let wait = row(&report, ROOT, "decayed_member");
    assert_eq!(
        wait["text"],
        format!(
            "Member {CHILD} decayed · tasks revive {CHILD}, or tasks edit {CHILD} --rm-tag decayed"
        )
    );
    assert_eq!(gap_category(&report, ROOT, "decayed_member"), "structural");
    has_no_row(&report, CHILD);
}

#[test]
fn tree_deps_keeps_a_decayed_prerequisite() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant(
        &dir,
        ROOT,
        "todo",
        &[],
        &format!("depends: [{DECAYED}]\n"),
        &[],
    );
    plant_decayed(&dir, DECAYED, "todo", &format!("depends: [{BELOW}]\n"));
    plant(&dir, BELOW, "todo", &[], "", &[]);
    plant_decayed(&dir, CHILD, "todo", &format!("parent: {ROOT}\n"));

    let tree = env.json(&dir, &["tree", ROOT, "--deps"]);
    assert_eq!(
        tree["root"]["children"],
        json!([{
            "id": DECAYED, "edge": "dependency", "state": "expanded",
            "title": format!("Planted {DECAYED}"), "status": "dropped",
            "children": [{
                "id": BELOW, "edge": "dependency", "state": "expanded",
                "title": format!("Planted {BELOW}"), "status": "todo", "children": []
            }]
        }])
    );
    let all = env.json(&dir, &["tree", ROOT, "--deps", "--all"]);
    assert!(
        rows(&all["root"], "children")
            .iter()
            .any(|child| child["id"] == CHILD),
        "{all}"
    );
}
