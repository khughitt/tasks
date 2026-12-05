//! The recent activity read through the public CLI, in isolated project scopes.
mod common;

use common::{TestEnv, id_of};
use serde_json::json;

#[test]
fn recent_reports_scoped_activity_in_json_and_one_line_per_task() {
    let mut env = TestEnv::new();
    let first = env.init("aa");
    let second = env.init("bb");
    let title = "Inspect the most recent observations for this project";
    let id = id_of(env.json(
        &first,
        &[
            "add",
            title,
            "-p",
            "2",
            "--tag",
            "science",
            "-b",
            "First sentence. More detail.",
        ],
    ));
    let other = id_of(env.json(&second, &["add", "Other project", "-p", "2"]));

    let recent = env.json(&first, &["recent"]);
    assert_eq!(recent["warnings"], json!([]));
    let rows = recent["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row["id"], id);
    assert_eq!(row["title"], title);
    assert_eq!(row["status"], "todo");
    assert_eq!(row["tags"], json!(["science"]));
    assert_eq!(row["first_sentence"], "First sentence.");
    assert_eq!(row.get("parent"), Some(&serde_json::Value::Null));
    assert!(row["last_activity"].as_str().unwrap().ends_with('Z'));
    assert_eq!(row["events"], json!({"created": 1}));

    let combined = env.json(&first, &["recent", "--all-projects", "--since", "2w"]);
    assert_eq!(combined["tasks"].as_array().unwrap().len(), 2);
    let selected = env.json(&first, &["recent", "--project", "bb", "-n", "1"]);
    assert_eq!(selected["tasks"][0]["title"], "Other project");
    env.cmd(&first)
        .args(["recent", "--since", "soon"])
        .assert()
        .code(2);

    let path = second.join(format!("tasks/{other}.md"));
    std::fs::write(path, format!("---\nformat: 9\nid: {other}\n---\n")).unwrap();
    let future = env.json(&first, &["recent", "--project", "bb"]);
    assert_eq!(future["tasks"], json!([]));
    assert!(
        common::warnings_of(&future)
            .iter()
            .any(|w| w.contains(&other))
    );
    let empty = env
        .cmd(&second)
        .args(["--pretty", "recent"])
        .output()
        .unwrap();
    assert!(empty.status.success(), "{empty:?}");
    assert_eq!(
        String::from_utf8(empty.stdout).unwrap().trim(),
        "no recent activity"
    );
    assert!(String::from_utf8(empty.stderr).unwrap().contains(&other));

    let path = first.join(format!("tasks/{id}.md"));
    let mut record = std::fs::read_to_string(&path).unwrap();
    let at = row["last_activity"].as_str().unwrap();
    for event in [
        "started",
        "parked (waiting on user): review",
        "resumed",
        "progress",
    ] {
        record.push_str(&format!("- {at} (main): {event}\n"));
    }
    std::fs::write(path, record).unwrap();

    let out = env
        .cmd(&first)
        .env("COLUMNS", "64")
        .args(["--pretty", "recent"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let pretty = String::from_utf8(out.stdout).unwrap();
    assert_eq!(pretty.lines().count(), 1, "{pretty}");
    let line = pretty.trim_end();
    assert!(
        line.contains(&id) && line.contains("created") && line.contains("Inspect"),
        "{line}"
    );
    assert!(line.chars().count() <= 64 && line.ends_with('…'), "{line}");
}
