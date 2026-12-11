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

#[test]
fn prime_summary_recent_efforts_and_byte_eviction() {
    use time::format_description::well_known::Rfc3339;

    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let now = time::OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .unwrap();
    let write = |id: &str, title: &str, parent: Option<&str>, days: i64| {
        let at = (now - time::Duration::days(days)).format(&Rfc3339).unwrap();
        let parent = parent
            .map(|id| format!("parent: {id}\n"))
            .unwrap_or_default();
        let text = format!(
            "---\nid: {id}\ntitle: {title}\nstatus: todo\npriority: 2\ncreated: {at}\nupdated: {at}\n{parent}depends: []\ntags: []\n---\n"
        );
        std::fs::write(dir.join(format!("tasks/{id}.md")), text).unwrap();
    };
    write("aa-000001", "Grouped work", None, 30);
    write("aa-000002", "First observation", Some("aa-000001"), 1);
    write("aa-000003", "Second effort", None, 2);
    write("aa-000004", "Third effort", None, 3);
    write("aa-000005", "Fourth effort", None, 4);

    let full = env.json(&dir, &["prime"]);
    let rows = full["recent"]
        .as_array()
        .expect("full prime recent section");
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["id"], "aa-000001");
    assert_eq!(rows[0]["title"], "Grouped work");
    assert_eq!(
        rows[0]["latest_task"],
        json!({"id":"aa-000002","title":"First observation"})
    );
    assert_eq!(rows[0]["events"], json!({"created":1}));
    assert_eq!(rows[1]["id"], "aa-000003");
    assert_eq!(rows[2]["id"], "aa-000004");
    let pretty = env.pretty(&dir, &["prime"]);
    let section = pretty
        .split_once("recent:\n")
        .expect("pretty recent section")
        .1;
    for needle in [
        "aa-000001",
        "Grouped work",
        "aa-000002",
        "First observation",
        "created",
    ] {
        assert!(
            section.lines().next().unwrap().contains(needle),
            "{section}"
        );
    }
    let summary = env.json(&dir, &["prime", "--summary"]);
    assert_eq!(summary["recent"], full["recent"]);
    assert_eq!(
        summary["summary"]["sections"]["recent"],
        json!({"total":3,"shown":3,"omitted":0})
    );

    write("aa-000004", &"Oversized".repeat(1800), None, 3);
    let out = env.cmd(&dir).args(["prime", "--summary"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stdout.len() <= 12_288);
    let bounded: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(bounded["recent"].as_array().unwrap().as_slice(), &rows[..2]);
    assert_eq!(
        bounded["summary"]["sections"]["recent"],
        json!({"total":3,"shown":2,"omitted":1,"first_omitted":"aa-000004"})
    );
    assert_eq!(bounded["summary"]["complete"], false);
    assert_eq!(bounded["warnings"], full["warnings"]);
    assert_eq!(bounded["summary"]["full"], summary["summary"]["full"]);
}

#[test]
fn recent_lists_a_deliberate_drop_and_no_drop_for_a_decayed_record() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    common::decayed::plant(&dir, "aa-000001", "dropped", &[], "", &[]);
    common::decayed::plant_decayed(&dir, "aa-000002", "todo", "");

    let recent = env.json(&dir, &["recent", "--since", "0d"]);
    let events = |id: &str| {
        recent["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id} absent: {recent}"))["events"]
            .clone()
    };
    assert_eq!(events("aa-000001"), json!({"created": 1, "dropped": 1}));
    assert_eq!(events("aa-000002"), json!({"created": 1}));
}
