mod common;

use common::{TestEnv, alias_registry, configure_color};
use serde_json::json;
use std::path::Path;

fn record(dir: &Path, id: &str, title: &str, fields: &str) {
    let text = format!(
        "---\nid: {id}\ntitle: {title}\npriority: 2\n\
         created: 2026-11-01T00:00:00Z\nupdated: 2026-11-01T00:00:00Z\n\
         tags: []\n{fields}---\n"
    );
    std::fs::write(dir.join(format!("tasks/{id}.md")), text).unwrap();
}

#[test]
fn crosses_projects_and_preserves_each_path_to_a_shared_prerequisite() {
    let mut env = TestEnv::new();
    let registered = env.init("sci");
    let local = env.init_forced("sci");
    env.json(&registered, &["init", "--prefix", "sci", "--force"]);
    let foreign = env.init("fam");
    configure_color(&foreign);
    alias_registry(&env, "old", "sci");
    record(
        &registered,
        "sci-000003",
        "Registered copy",
        "status: todo\ndepends: []\n",
    );
    record(
        &local,
        "sci-000001",
        "Root",
        "status: todo\ndepends: [old-000003, sci-000004, zzz-000001, fam-000099]\n",
    );
    record(
        &local,
        "sci-000002",
        "Child",
        "status: todo\nparent: sci-000001\ndepends: [fam-000001]\npieces: [fam-000001]\n",
    );
    record(
        &local,
        "sci-000003",
        "Local prerequisite",
        "status: blocked\ndepends: [sci-000005]\n",
    );
    record(
        &local,
        "sci-000004",
        "Closed branch",
        "status: done\nclosed: 2026-11-01T00:00:00Z\ndepends: []\n",
    );
    record(&local, "sci-000005", "Leaf", "status: todo\ndepends: []\n");
    record(
        &local,
        "sci-000006",
        "Urgent child",
        "status: todo\nparent: sci-000001\ndepends: []\n",
    );
    env.json(&local, &["edit", "sci-000006", "-p", "0"]);
    record(
        &foreign,
        "fam-000001",
        "Foreign piece",
        "status: todo\ndepends: [sci-000003]\n",
    );

    let tree = env.json(&local, &["tree", "sci-000001", "--deps"]);
    assert_eq!(
        tree["root"],
        json!({
            "id": "sci-000001", "state": "expanded", "title": "Root", "status": "todo", "children": [
                {"id": "sci-000006", "edge": "child", "state": "expanded", "title": "Urgent child", "status": "todo", "children": []},
                {"id": "sci-000002", "edge": "child", "state": "expanded", "title": "Child", "status": "todo", "children": [
                    {"id": "fam-000001", "edge": "dependency", "state": "expanded", "title": "Foreign piece", "status": "todo", "children": [
                        {"id": "sci-000003", "edge": "dependency", "state": "expanded", "title": "Local prerequisite", "status": "blocked", "children": [
                            {"id": "sci-000005", "edge": "dependency", "state": "expanded", "title": "Leaf", "status": "todo", "children": []}
                        ]}
                    ]}
                ]},
                {"id": "sci-000003", "edge": "dependency", "state": "reference", "title": "Local prerequisite", "status": "blocked"},
                {"id": "zzz-000001", "edge": "dependency", "state": "unresolved"},
                {"id": "fam-000099", "edge": "dependency", "state": "unresolved"}
            ]
        })
    );
    assert_eq!(
        tree["warnings"],
        json!(["project zzz is not registered on this host"])
    );

    let all = env.json(&local, &["tree", "sci-000001", "--deps", "--all"]);
    assert_eq!(all["root"]["children"][3]["id"], "sci-000004");
    assert_eq!(all["root"]["children"][3]["status"], "done");
    assert_eq!(
        env.json(&local, &["tree", "sci-000004", "--deps"])["root"],
        json!(null)
    );

    let pretty = env
        .cmd(&local)
        .args([
            "tree",
            "sci-000001",
            "--deps",
            "--pretty",
            "--color",
            "never",
        ])
        .output()
        .unwrap();
    assert!(pretty.status.success(), "{pretty:?}");
    let pretty = String::from_utf8(pretty.stdout).unwrap();
    assert!(
        pretty.contains("\n  child sci-000002 todo Child  [pick_up held on this host")
            && pretty.contains(
                "\n    dependency fam-000001 todo Foreign piece  [pick_up held on this host"
            ),
        "{pretty}"
    );
    assert!(
        pretty.contains("\n  dependency sci-000003 blocked Local prerequisite (reference)  [pick_up held on this host"),
        "{pretty}"
    );
    assert!(
        pretty.contains("\n  dependency zzz-000001 unresolved\n"),
        "{pretty}"
    );

    let colored = env
        .cmd(&local)
        .args([
            "tree",
            "sci-000001",
            "--deps",
            "--pretty",
            "--color",
            "always",
        ])
        .output()
        .unwrap();
    assert!(colored.status.success(), "{colored:?}");
    let colored = String::from_utf8(colored.stdout).unwrap();
    assert!(
        colored.contains("\x1b[38;2;121;188;200mfam-000001\x1b[0m"),
        "{colored:?}"
    );
}

#[test]
fn pretty_rows_show_pickup_reasons_and_unknown_resume_evidence() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let foreign = env.init("fam");
    record(
        &local,
        "sci-000001",
        "Root",
        "status: todo\ndepends: [fam-000001, fam-000002, fam-000003, fam-000004, fam-000005, fam-000006, fam-000007]\n",
    );
    record(
        &foreign,
        "fam-000001",
        "Branch",
        "status: todo\ndepends: [fam-000002]\n",
    );
    record(
        &foreign,
        "fam-000002",
        "Deferred",
        "status: todo\ndefer: 2099-01-01\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000003",
        "Waiting for host",
        "status: todo\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000004",
        "Shelf",
        "status: shelved\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000005",
        "Idea",
        "status: idea\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000006",
        "Ready",
        "status: todo\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000007",
        "Doing elsewhere",
        "status: doing\nstarted: 2026-11-01T00:00:00Z\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000008",
        "Waiting for user",
        "status: todo\nparent: fam-000001\ndepends: []\n",
    );
    for (id, reason) in [("fam-000003", "environment"), ("fam-000008", "session")] {
        env.cmd(&foreign)
            .env("TASKS_SESSION", "test:parking")
            .args([
                "park",
                id,
                "Provide the next input",
                "--waiting-on",
                "user",
                "--reason",
                reason,
            ])
            .assert()
            .success();
    }

    let pretty = env
        .cmd(&local)
        .args([
            "tree",
            "sci-000001",
            "--deps",
            "--pretty",
            "--color",
            "never",
        ])
        .output()
        .unwrap();
    assert!(pretty.status.success(), "{pretty:?}");
    let pretty = String::from_utf8(pretty.stdout).unwrap();
    for (id, kind, codes, visits) in [
        ("fam-000002", "pick_up", &["deferred"][..], 2),
        ("fam-000003", "pick_up", &["host_condition"], 1),
        ("fam-000004", "pick_up", &["shelved"], 1),
        ("fam-000005", "pick_up", &["lifecycle_ineligible"], 1),
        ("fam-000006", "pick_up", &[], 1),
        ("fam-000007", "pick_up", &["lifecycle_ineligible"], 1),
        ("fam-000007", "resume", &["evidence_unknown"], 1),
        ("fam-000008", "pick_up", &["user_handoff"], 1),
    ] {
        let show = env.json(&foreign, &["show", id, "--no-fetch"]);
        let action = show["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|action| action["action"] == kind)
            .unwrap();
        let reasons = action["reasons"].as_array().unwrap();
        let observed_codes: Vec<_> = reasons
            .iter()
            .map(|reason| reason["code"].as_str().unwrap())
            .collect();
        assert_eq!(observed_codes, codes, "{id} {kind}");
        assert_eq!(action["available"], codes.is_empty(), "{id} {kind}");
        let label = match (kind, codes.is_empty()) {
            ("resume", _) => "[resume park unknown on this host",
            (_, true) => "[pick_up available on this host",
            _ => "[pick_up held on this host",
        };
        let rows: Vec<_> = pretty
            .lines()
            .filter(|line| line.split_whitespace().nth(1) == Some(id))
            .collect();
        assert_eq!(rows.len(), visits, "{pretty}");
        for row in rows {
            let suffix = row
                .split_once(label)
                .unwrap_or_else(|| panic!("{row} is missing {label}"))
                .1;
            let displayed = suffix.split_once(']').unwrap().0;
            for reason in reasons {
                assert!(
                    displayed.contains(reason["code"].as_str().unwrap()),
                    "{row}"
                );
                for key in ["host", "date"] {
                    if let Some(value) = reason["evidence"][key].as_str() {
                        assert!(displayed.contains(value), "{row} is missing {key} {value}");
                    }
                }
            }
            if codes.is_empty() {
                assert!(displayed.is_empty(), "{row}");
            }
        }
    }
    assert!(
        pretty
            .lines()
            .any(|line| line.contains("fam-000002 todo Deferred (reference)"))
    );
}

#[test]
fn validates_the_root_and_keeps_the_ordinary_tree_contract() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let missing = env.cmd(&local).args(["tree", "--deps"]).output().unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&missing.stderr).contains("<ID>"));
    assert_eq!(
        env.fail(&local, &["tree", "nonsense", "--deps"]),
        "invalid_id"
    );
    assert_eq!(
        env.fail(&local, &["tree", "sci-ffffff", "--deps"]),
        "task_not_found"
    );

    record(&local, "sci-000001", "Root", "status: todo\ndepends: []\n");
    record(
        &local,
        "sci-000002",
        "Child",
        "status: todo\nparent: sci-000001\ndepends: []\n",
    );
    let tree = env.json(&local, &["tree", "--project", "sci", "--json"]);
    assert!(tree.get("root").is_none());
    assert_eq!(tree["warnings"], json!([]));
    let root = &tree["nodes"][0];
    assert_eq!(root["id"], "sci-000001");
    assert_eq!(root["child_count"], 1);
    assert_eq!(root["open_descendant_count"], 1);
    assert_eq!(root["children"][0]["id"], "sci-000002");
}
