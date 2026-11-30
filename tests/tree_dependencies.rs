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
        pretty.contains(
            "\n  child sci-000002 todo Child\n    dependency fam-000001 todo Foreign piece\n"
        ),
        "{pretty}"
    );
    assert!(
        pretty.contains("\n  dependency sci-000003 blocked Local prerequisite (reference)\n"),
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
