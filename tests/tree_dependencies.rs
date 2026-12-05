mod common;

use common::{TestEnv, alias_registry, configure_color};
use serde_json::json;
use std::path::Path;

fn record(dir: &Path, id: &str, title: &str, fields: &str) {
    let depends = if fields.lines().any(|line| line.starts_with("depends:")) {
        ""
    } else {
        "depends: []\n"
    };
    let text = format!(
        "---\nid: {id}\ntitle: {title}\npriority: 2\n\
         created: 2026-11-01T00:00:00Z\nupdated: 2026-11-01T00:00:00Z\n\
         tags: []\n{fields}{depends}---\n"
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
        pretty.contains("\n├─ child sci-000006 todo Urgent child  [pick_up available on this host]\n")
            && pretty.contains("\n├─ child sci-000002 todo Child  [pick_up held on this host")
            && pretty.contains(
                "\n│  └─ dependency fam-000001 todo Foreign piece  [pick_up held on this host"
            )
            && pretty.contains(
                "\n│     └─ dependency sci-000003 blocked Local prerequisite  [pick_up held on this host"
            )
            && pretty.contains(
                "\n│        └─ dependency sci-000005 todo Leaf  [pick_up available on this host]\n"
            ),
        "{pretty}"
    );
    assert!(
        pretty.contains("\n├─ dependency sci-000003 blocked Local prerequisite (reference)  [pick_up held on this host"),
        "{pretty}"
    );
    assert!(
        pretty.contains("\n├─ dependency zzz-000001 unresolved\n")
            && pretty.contains("\n└─ dependency fam-000099 unresolved\n"),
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
            .filter(|line| {
                line.split_whitespace()
                    .skip_while(|token| matches!(*token, "│" | "├─" | "└─"))
                    .nth(1)
                    == Some(id)
            })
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

#[test]
fn pretty_dependency_tree_guides_multi_depth_fork_and_narrow_width() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let foreign = env.init("fam");
    record(
        &local,
        "sci-000001",
        "Root goal with a long descriptive title for wrapping",
        "status: todo\ndepends: [sci-000003, zzz-000001]\n",
    );
    record(
        &local,
        "sci-000002",
        "Child branch with a long title that wraps at narrow width",
        "status: todo\nparent: sci-000001\ndepends: [fam-000001, sci-000006]\n",
    );
    record(
        &foreign,
        "fam-000001",
        "Foreign fork prerequisite with enough words to wrap cleanly",
        "status: todo\ndepends: [sci-000003, fam-000002]\n",
    );
    record(
        &local,
        "sci-000003",
        "Shared prerequisite shown expanded first then as a reference",
        "status: blocked\ndepends: [sci-000005]\n",
    );
    record(
        &local,
        "sci-000005",
        "Deep leaf",
        "status: todo\ndepends: []\n",
    );
    record(
        &foreign,
        "fam-000002",
        "Fork sibling",
        "status: todo\ndepends: []\n",
    );
    record(
        &local,
        "sci-000006",
        "Second dependency of child",
        "status: todo\ndepends: []\n",
    );

    let json_out = env.json(&local, &["tree", "sci-000001", "--deps"]);
    assert_eq!(
        json_out["root"],
        json!({
            "id": "sci-000001",
            "state": "expanded",
            "title": "Root goal with a long descriptive title for wrapping",
            "status": "todo",
            "children": [
                {
                    "id": "sci-000002",
                    "edge": "child",
                    "state": "expanded",
                    "title": "Child branch with a long title that wraps at narrow width",
                    "status": "todo",
                    "children": [
                        {
                            "id": "fam-000001",
                            "edge": "dependency",
                            "state": "expanded",
                            "title": "Foreign fork prerequisite with enough words to wrap cleanly",
                            "status": "todo",
                            "children": [
                                {
                                    "id": "sci-000003",
                                    "edge": "dependency",
                                    "state": "expanded",
                                    "title": "Shared prerequisite shown expanded first then as a reference",
                                    "status": "blocked",
                                    "children": [
                                        {
                                            "id": "sci-000005",
                                            "edge": "dependency",
                                            "state": "expanded",
                                            "title": "Deep leaf",
                                            "status": "todo",
                                            "children": []
                                        }
                                    ]
                                },
                                {
                                    "id": "fam-000002",
                                    "edge": "dependency",
                                    "state": "expanded",
                                    "title": "Fork sibling",
                                    "status": "todo",
                                    "children": []
                                }
                            ]
                        },
                        {
                            "id": "sci-000006",
                            "edge": "dependency",
                            "state": "expanded",
                            "title": "Second dependency of child",
                            "status": "todo",
                            "children": []
                        }
                    ]
                },
                {
                    "id": "sci-000003",
                    "edge": "dependency",
                    "state": "reference",
                    "title": "Shared prerequisite shown expanded first then as a reference",
                    "status": "blocked"
                },
                {
                    "id": "zzz-000001",
                    "edge": "dependency",
                    "state": "unresolved"
                }
            ]
        })
    );

    let piped = env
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
    assert!(piped.status.success(), "{piped:?}");
    let piped = String::from_utf8(piped.stdout).unwrap();
    let piped_lines: Vec<&str> = piped.trim_end().lines().collect();
    assert_eq!(piped_lines.len(), 9, "{piped}");
    assert!(piped_lines[0].starts_with("sci-000001 todo "));
    assert!(piped_lines[1].starts_with("├─ child sci-000002 todo "));
    assert!(piped_lines[2].starts_with("│  ├─ dependency fam-000001 todo "));
    assert!(piped_lines[3].starts_with("│  │  ├─ dependency sci-000003 blocked "));
    assert!(piped_lines[4].starts_with("│  │  │  └─ dependency sci-000005 todo Deep leaf"));
    assert!(piped_lines[5].starts_with("│  │  └─ dependency fam-000002 todo Fork sibling"));
    assert!(
        piped_lines[6].starts_with("│  └─ dependency sci-000006 todo Second dependency of child")
    );
    assert!(
        piped_lines[7].starts_with("├─ dependency sci-000003 blocked ")
            && piped_lines[7].contains("(reference)")
    );
    assert_eq!(piped_lines[8], "└─ dependency zzz-000001 unresolved");

    let narrow = env
        .cmd(&local)
        .env("COLUMNS", "52")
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
    assert!(narrow.status.success(), "{narrow:?}");
    let narrow = String::from_utf8(narrow.stdout).unwrap();
    let lines: Vec<&str> = narrow.trim_end().lines().collect();
    assert!(lines.len() > 9, "narrow output should wrap:\n{narrow}");
    for line in &lines {
        assert!(
            line.chars().count() <= 52,
            "line too wide ({}): {line:?}\n{narrow}",
            line.chars().count()
        );
        assert_eq!(*line, line.trim_end(), "trailing whitespace: {line:?}");
    }
    let child_idx = lines
        .iter()
        .position(|l| l.starts_with("├─ child sci-000002"))
        .unwrap();
    let fam_idx = lines
        .iter()
        .position(|l| l.starts_with("│  ├─ dependency fam-000001"))
        .unwrap();
    let shared_idx = lines
        .iter()
        .position(|l| l.starts_with("│  │  ├─ dependency sci-000003"))
        .unwrap();
    let leaf_idx = lines
        .iter()
        .position(|l| l.starts_with("│  │  │  └─ dependency sci-000005"))
        .unwrap();
    let ref_idx = lines
        .iter()
        .position(|l| l.starts_with("├─ dependency sci-000003"))
        .unwrap();
    let unresolved_idx = lines
        .iter()
        .position(|l| *l == "└─ dependency zzz-000001 unresolved")
        .unwrap();
    for line in &lines[child_idx + 1..fam_idx] {
        assert!(
            line.starts_with("│  "),
            "child continuation: {line:?}\n{narrow}"
        );
    }
    for line in &lines[fam_idx + 1..shared_idx] {
        assert!(
            line.starts_with("│  │  "),
            "fam continuation: {line:?}\n{narrow}"
        );
    }
    for line in &lines[shared_idx + 1..leaf_idx] {
        assert!(
            line.starts_with("│  │  │  "),
            "shared continuation: {line:?}\n{narrow}"
        );
    }
    for line in &lines[ref_idx + 1..unresolved_idx] {
        assert!(
            line.starts_with("│  "),
            "reference continuation: {line:?}\n{narrow}"
        );
    }
}

fn frontier_row<'a>(
    report: &'a serde_json::Value,
    section: &str,
    subject: &str,
    kind: &str,
) -> &'a serde_json::Value {
    let mut matches = report[section]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["subject"] == subject && row["kind"] == kind);
    let row = matches
        .next()
        .unwrap_or_else(|| panic!("missing {kind} on {subject}: {report}"));
    assert!(
        matches.next().is_none(),
        "duplicate {kind} on {subject}: {report}"
    );
    row
}

#[test]
fn frontier_requires_root_and_open_dependency_tree() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    record(&local, "sci-000001", "Closed", "status: done\n");
    let args = ["tree", "sci-000001", "--deps", "--frontier"];
    let report = env.json(&local, &args);
    assert_eq!(report["root"], "sci-000001");
    for key in ["actions", "waits", "edges", "warnings"] {
        assert_eq!(report[key], json!([]), "{key}");
    }
    assert_eq!(report["coverage"], json!({"complete": true, "gaps": []}));
    for (args, error) in [
        (&["tree", "--deps", "--frontier"][..], "<ID>"),
        (&["tree", "sci-000001", "--frontier"][..], "--deps"),
        (
            &["tree", "sci-000001", "--deps", "--frontier", "--all"][..],
            "--all",
        ),
        (
            &[
                "tree",
                "sci-000001",
                "--deps",
                "--frontier",
                "--all-projects",
            ][..],
            "--all-projects",
        ),
    ] {
        let out = env.cmd(&local).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(error),
            "{out:?}"
        );
    }
    for (id, error) in [("bad", "invalid_id"), ("sci-ffffff", "task_not_found")] {
        assert_eq!(
            env.fail(&local, &["tree", id, "--deps", "--frontier"]),
            error
        );
    }
}

#[test]
fn frontier_shared_plan_and_host_waits() {
    let mut env = TestEnv::new();
    let hq = env.init("hq");
    let obs = env.init("obs");
    let relay = env.init("relay");
    configure_color(&relay);
    let root = "hq-a4ed45";
    let plan = "obs-111111";
    let host_wait = "relay-f11acb";
    record(
        &hq,
        root,
        "Dispatch evidence and owner contact",
        "status: todo\n",
    );
    for (id, dependency) in [
        ("hq-d8a38c", "obs-55431b"),
        ("hq-cfab55", "obs-55431b"),
        ("hq-e15558", host_wait),
    ] {
        record(
            &hq,
            id,
            "Held idea",
            &format!("status: idea\nreviewed: true\nparent: {root}\ndepends: [{dependency}]\n"),
        );
    }
    record(
        &obs,
        "obs-f5710b",
        "Session episodes",
        "status: todo\nlane: true\n",
    );
    record(
        &obs,
        "obs-222222",
        "Unrelated sibling",
        "status: todo\nparent: obs-f5710b\n",
    );
    record(
        &obs,
        "obs-55431b",
        "Prepare launchers",
        &format!(
            "status: todo\nparent: obs-f5710b\nprocess: direct\ndefer: 2099-01-01\ndepends: [{plan}]\n"
        ),
    );
    record(
        &obs,
        plan,
        "Draft replacement Stage B plan",
        "status: todo\nprocess: direct\nparent: obs-f5710b\n",
    );
    record(
        &relay,
        "relay-19adfb",
        "Owner coordination",
        "status: todo\n",
    );
    record(
        &relay,
        host_wait,
        "Deliver questions",
        "status: doing\nstarted: 2026-11-01T00:00:00Z\nparent: relay-19adfb\n",
    );
    common::write_park(
        &env,
        "relay",
        host_wait,
        "test:park",
        "user",
        relay.to_str().unwrap(),
    );
    let store_path = env.claim_store("relay");
    let mut store: toml::Value =
        toml::from_str(&std::fs::read_to_string(&store_path).unwrap()).unwrap();
    let park = store["parks"][host_wait].as_table_mut().unwrap();
    park.insert("host".into(), "Titan".into());
    park.insert("reason".into(), "quiet".into());
    let next_step = concat!(
        "Provide idle Titan window so the controller can rerun the measurement. ",
        "Keep the host free until the final selection map completes.",
    );
    park.insert("next_step".into(), next_step.into());
    std::fs::write(&store_path, toml::to_string(&store).unwrap()).unwrap();

    let args = ["tree", root, "--deps", "--frontier"];
    let report = env.json(&hq, &args);
    let pickup = frontier_row(&report, "actions", plan, "pick_up");
    let plan_affected = json!(["hq-cfab55", "hq-d8a38c", "obs-55431b"]);
    let plan_goals = json!(["hq-a4ed45", "obs-f5710b"]);
    let host_affected = json!(["hq-e15558"]);
    let host_goals = json!(["hq-a4ed45", "relay-19adfb"]);
    assert_eq!(pickup["owner"], "agent");
    assert_eq!(pickup["affected"], plan_affected);
    assert_eq!(pickup["goals"], plan_goals);
    assert_eq!(pickup["evidence"][0]["field"], "title");
    assert!(report["edges"].as_array().unwrap().contains(&json!({
        "from": "obs-55431b", "to": plan, "kinds": ["dependency"]
    })));
    assert!(report["edges"].as_array().unwrap().contains(&json!({
        "from": "obs-f5710b", "to": plan, "kinds": ["parent_context"]
    })));
    assert!(!report.to_string().contains("obs-222222"));

    let quiet = frontier_row(&report, "actions", host_wait, "host_condition");
    assert_eq!(quiet["owner"], "user");
    assert_eq!(quiet["text"], next_step);
    assert_eq!(quiet["evidence"][0]["host"], "Titan");
    assert_eq!(quiet["evidence"][0]["at"], "2026-01-02T00:00:00Z");
    assert_eq!(quiet["affected"], host_affected);
    assert_eq!(quiet["goals"], host_goals);
    assert_eq!(report["actions"][0]["owner"], "user");
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    assert_eq!(report["host"], host.trim());
    let pretty = env
        .cmd(&hq)
        .args(args)
        .args(["--pretty", "--color", "never"])
        .assert()
        .success();
    let pretty = String::from_utf8_lossy(&pretty.get_output().stdout);
    for text in [
        "Draft replacement Stage B plan",
        "Provide idle Titan window",
        "obs-f5710b",
        "hq-e15558",
    ] {
        assert!(pretty.contains(text), "{pretty}");
    }

    let wrapped = env
        .cmd(&hq)
        .env("COLUMNS", "68")
        .args(args)
        .args(["--pretty", "--color", "always"])
        .assert()
        .success();
    let wrapped = String::from_utf8_lossy(&wrapped.get_output().stdout);
    assert!(
        wrapped.contains("\x1b[") && wrapped.contains(host_wait),
        "{wrapped}"
    );
    assert!(
        !wrapped.contains(next_step),
        "expected a wrapped action: {wrapped}"
    );
    let words = wrapped.split_whitespace().collect::<Vec<_>>().join(" ");
    let (_, after_action) = words
        .split_once(next_step)
        .expect("wrapped text is complete");
    let (park_details, _) = after_action
        .split_once("Draft replacement Stage B plan")
        .unwrap();
    assert!(park_details.contains("quiet park on Titan"), "{wrapped}");

    let elsewhere = tempfile::tempdir().unwrap();
    let other = || {
        let out = env
            .cmd(&hq)
            .env("XDG_STATE_HOME", elsewhere.path())
            .args(args)
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&out.get_output().stdout).unwrap()
    };
    let report = other();
    let unknown = frontier_row(&report, "waits", host_wait, "evidence_unknown");
    assert!(unknown.get("owner").is_none());
    assert_eq!(unknown["affected"], host_affected);
    assert_eq!(unknown["goals"], host_goals);
    assert_eq!(unknown["evidence"][0]["evidence"]["host"], host.trim());
    assert!(
        !report["actions"]
            .to_string()
            .contains("Provide idle Titan window")
    );
    assert_eq!(report["coverage"]["complete"], false);

    let approval = "24040d2e-3509-4e57-935b-9f2bc6f73f68";
    let question = "a44da260-c3d6-452a-9eed-a59d4ff289ba";
    let commit = "1234567890123456789012345678901234567890";
    env.json(
        &obs,
        &[
            "decision",
            "open",
            plan,
            "--id",
            approval,
            "--kind",
            "approval",
            "--origin",
            "test",
            "--text",
            "Approve the replacement plan?",
            "--artifact-repo",
            "records",
            "--artifact-path",
            "obs/docs/plan.md",
            "--artifact-commit",
            commit,
        ],
    );
    env.json(
        &obs,
        &[
            "decision",
            "open",
            plan,
            "--id",
            question,
            "--kind",
            "question",
            "--origin",
            "test",
            "--text",
            "An unrelated question?",
        ],
    );
    env.cmd(&obs)
        .env("TASKS_SESSION", "test:park")
        .args([
            "park",
            plan,
            "Review the replacement plan",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision",
            approval,
        ])
        .assert()
        .success();
    let pin = json!({"repo": "records", "path": "obs/docs/plan.md", "commit": commit});
    for (report, visible) in [(env.json(&hq, &args), true), (other(), false)] {
        let answers: Vec<_> = report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["subject"] == plan && row["kind"] == "answer")
            .collect();
        assert_eq!(answers.len(), 2, "{report}");
        assert_eq!(answers[0]["evidence"][0]["entry"], approval);
        assert_eq!(answers[0]["evidence"][0]["pin"], pin);
        assert_eq!(answers[1]["evidence"][0]["entry"], question);
        assert_eq!(answers[1]["affected"], json!([]));
        assert_eq!(answers[1]["goals"], json!([]));
        if visible {
            assert_eq!(answers[0]["affected"], plan_affected);
            assert_eq!(answers[0]["goals"], plan_goals);
            assert_eq!(
                answers[0]["evidence"][1]["next_step"],
                "Review the replacement plan"
            );
        } else {
            assert_eq!(answers[0]["affected"], json!([]));
            assert_eq!(answers[0]["goals"], json!([]));
        }
    }
    env.cmd(&obs)
        .env("TASKS_SESSION", "test:park")
        .args([
            "park",
            plan,
            "Provide planning input",
            "--waiting-on",
            "user",
            "--reason",
            "session",
        ])
        .assert()
        .success();
    let report = env.json(&hq, &args);
    let unlinked = frontier_row(&report, "actions", plan, "user_handoff");
    assert_eq!(unlinked["affected"], plan_affected);
    assert_eq!(unlinked["goals"], plan_goals);
    record(
        &obs,
        plan,
        "Draft replacement Stage B plan",
        "status: done\nparent: obs-f5710b\n",
    );
    let report = env.json(&hq, &args);
    let deferred = frontier_row(&report, "waits", "obs-55431b", "deferred");
    assert_eq!(deferred["evidence"][0]["evidence"]["date"], "2099-01-01");
    assert!(
        !report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["subject"] == plan)
    );
}

#[test]
fn frontier_follows_canonical_edges_and_keeps_independent_branches() {
    let mut env = TestEnv::new();
    let registered = env.init("sci");
    let local = env.init_forced("sci");
    env.json(&registered, &["init", "--prefix", "sci", "--force"]);
    let foreign = env.init("fam");
    alias_registry(&env, "old", "sci");
    record(
        &registered,
        "sci-000004",
        "Registered copy",
        "status: blocked\n",
    );
    record(
        &local,
        "sci-000001",
        "Root",
        "status: todo\npieces: [fam-000001]\ndepends: [fam-000001, fam-000002, sci-000009, sci-000010, sci-000011, sci-000012, sci-000013]\n",
    );
    record(
        &local,
        "sci-000002",
        "Branch",
        "status: todo\nparent: sci-000001\ndepends: [fam-000001, old-000004]\n",
    );
    record(
        &local,
        "sci-000003",
        "Cycle",
        "status: todo\ndepends: [sci-000001]\n",
    );
    record(
        &local,
        "sci-000004",
        "Local copy",
        "status: todo\nprocess: direct\n",
    );
    record(
        &local,
        "sci-000008",
        "Replacement",
        "status: todo\nprocess: direct\nmoved_from: fam-000002\n",
    );
    record(&local, "sci-000009", "Done", "status: done\n");
    record(&local, "sci-000010", "Dropped", "status: dropped\n");
    record(
        &local,
        "sci-000011",
        "Recurring done",
        "status: done\nevery: 1d\n",
    );
    record(
        &local,
        "sci-000012",
        "Recurring reopened",
        "status: doing\nevery: 1d\n",
    );
    record(
        &local,
        "sci-000013",
        "Sleeping shelf",
        "status: shelved\ndefer: 2099-01-01\n",
    );
    record(
        &local,
        "sci-000014",
        "Loop hop",
        "status: moved\nmoved_to: fam-000003\n",
    );
    record(
        &foreign,
        "fam-000001",
        "Shared piece",
        "status: todo\ndepends: [sci-000003, sci-0000ff, fam-000003]\n",
    );
    record(
        &foreign,
        "fam-000002",
        "Moved",
        "status: moved\nmoved_to: sci-000008\n",
    );
    record(
        &foreign,
        "fam-000003",
        "Move loop",
        "status: moved\nmoved_to: sci-000014\n",
    );
    let report = env.json(&local, &["tree", "sci-000001", "--deps", "--frontier"]);
    let edges = report["edges"].as_array().unwrap();
    for edge in [
        json!({"from":"sci-000001","to":"fam-000001","kinds":["dependency","piece"]}),
        json!({"from":"sci-000002","to":"fam-000001","kinds":["dependency"]}),
        json!({"from":"sci-000001","to":"sci-000008","kinds":["dependency"]}),
    ] {
        assert!(edges.contains(&edge), "{edge}: {report}");
    }
    let pickup = frontier_row(&report, "actions", "sci-000004", "pick_up");
    assert!(pickup["text"].as_str().unwrap().contains("Local copy"));
    frontier_row(&report, "actions", "sci-000008", "pick_up");
    frontier_row(&report, "waits", "sci-000012", "evidence_unknown");
    frontier_row(&report, "waits", "sci-000013", "shelf_sleeping");
    for closed in ["sci-000009", "sci-000010", "sci-000011"] {
        assert!(!report.to_string().contains(closed));
    }
    let gaps = report["coverage"]["gaps"].as_array().unwrap();
    assert!(gaps.iter().any(|gap| gap["source"]["code"] == "cycle"
        && gap["source"]["evidence"]["tasks"]
            == json!(["fam-000001", "sci-000001", "sci-000002", "sci-000003"])));
    for missing in ["fam-000003", "sci-0000ff"] {
        assert!(
            gaps.iter().any(|gap| gap["category"] == "structural"
                && gap["source"]["evidence"]["task"] == missing)
        );
    }
    assert_eq!(report["coverage"]["complete"], false);
}

#[test]
fn frontier_prefers_assessment_and_resume_and_reports_host_holders() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let config = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[needs.quiet]\nmeaning = 'quiet host'\nexclusive = true\n");
    std::fs::write(config, text).unwrap();
    record(&dir, "sci-000001", "Root", "status: todo\n");
    record(
        &dir,
        "sci-000002",
        "Unassessed",
        "status: todo\nparent: sci-000001\n",
    );
    record(
        &dir,
        "sci-000003",
        "Resume here",
        "status: todo\nparent: sci-000001\nprocess: direct\n",
    );
    record(
        &dir,
        "sci-000004",
        "Closeable",
        "status: todo\nparent: sci-000001\n",
    );
    record(
        &dir,
        "sci-000005",
        "Finished child",
        "status: done\nparent: sci-000004\n",
    );
    record(
        &dir,
        "sci-000006",
        "Need quiet",
        "status: todo\nparent: sci-000001\nprocess: direct\nneeds: [quiet]\n",
    );
    for holder in ["sci-000007", "sci-000008"] {
        record(&dir, holder, "Holder", "status: todo\nneeds: [quiet]\n");
        common::as_agent(&env, &dir, "test:holder")
            .args(["start", holder])
            .assert()
            .success();
    }
    common::write_park(
        &env,
        "sci",
        "sci-000003",
        "test:park",
        "agent",
        dir.to_str().unwrap(),
    );
    let run = || {
        let out = common::as_agent(&env, &dir, "test:reader")
            .args(["tree", "sci-000001", "--deps", "--frontier"])
            .assert()
            .success();
        serde_json::from_slice::<serde_json::Value>(&out.get_output().stdout).unwrap()
    };
    let report = run();
    let actions = report["actions"].as_array().unwrap();
    assert_eq!(
        actions
            .iter()
            .map(|row| row["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["assess", "resume", "close_goal",]
    );
    let resume = frontier_row(&report, "actions", "sci-000003", "resume");
    assert_eq!(resume["evidence"][0]["host"], "h");
    let waits: Vec<_> = report["waits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "resource_held")
        .collect();
    assert_eq!(waits.len(), 2);
    for (wait, holder) in waits.into_iter().zip(["sci-000007", "sci-000008"]) {
        assert_eq!(wait["owner"], "host");
        assert_eq!(wait["subject"], "sci-000006");
        assert_eq!(wait["evidence"][0]["evidence"]["task"], holder);
        assert_eq!(wait["evidence"][0]["evidence"]["resource"], "quiet");
        assert_eq!(wait["evidence"][0]["evidence"]["host"], report["host"]);
    }
    record(
        &dir,
        "sci-000003",
        "Resume here",
        "status: todo\nparent: sci-000001\nprocess: direct\ndefer: 2099-01-01\n",
    );
    let report = run();
    assert!(
        !report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["subject"] == "sci-000003")
    );
    frontier_row(&report, "waits", "sci-000003", "deferred");
}

#[test]
fn frontier_distinguishes_independent_answers_and_park_families() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let root = "sci-000001";
    let drop = "sci-000002";
    let decision = "2609ab5b-7ab2-4ba1-80df-aa99a2eda161";
    record(&dir, root, "Root", "status: todo\n");
    record(
        &dir,
        "sci-000005",
        "Dependent",
        "status: todo\nparent: sci-000001\ndepends: [sci-000002]\n",
    );
    record(
        &dir,
        drop,
        "Drop candidate",
        "status: todo\nprocess: direct\n",
    );
    env.json(
        &dir,
        &[
            "decision",
            "open",
            drop,
            "--id",
            decision,
            "--kind",
            "drop",
            "--origin",
            "test",
            "--text",
            "Drop this prerequisite?",
        ],
    );
    record(
        &dir,
        "sci-000003",
        "Legacy user request",
        "status: idea\nawaiting_user: true\nreviewed: true\nparent: sci-000001\n",
    );
    for (id, reason) in [
        ("sci-000010", "environment"),
        ("sci-000011", "capability"),
        ("sci-000012", "dependency"),
        ("sci-000013", "session"),
        ("sci-000014", "approval"),
        ("sci-000015", "review"),
        ("sci-000016", "decision"),
        ("sci-000017", ""),
    ] {
        record(
            &dir,
            id,
            "Parked",
            "status: todo\nparent: sci-000001\nprocess: direct\n",
        );
        common::write_park(&env, "sci", id, "test:park", "user", dir.to_str().unwrap());
        if !reason.is_empty() {
            let path = env.claim_store("sci");
            let mut store: toml::Value =
                toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            store["parks"][id]
                .as_table_mut()
                .unwrap()
                .insert("reason".into(), reason.into());
            std::fs::write(path, toml::to_string(&store).unwrap()).unwrap();
        }
    }
    let report = env.json(&dir, &["tree", root, "--deps", "--frontier"]);
    let answer = frontier_row(&report, "actions", drop, "answer");
    assert_eq!(answer["evidence"][0]["entry"], decision);
    assert_eq!(answer["affected"], json!(["sci-000005"]));
    assert_eq!(answer["goals"], json!([root]));
    let legacy = frontier_row(&report, "actions", "sci-000003", "answer");
    assert_eq!(legacy["evidence"][0]["source"], "awaiting_user");
    assert_eq!(legacy["goals"], json!([]));
    for (id, kind) in [
        ("sci-000010", "host_condition"),
        ("sci-000011", "user_handoff"),
        ("sci-000012", "user_handoff"),
        ("sci-000013", "user_handoff"),
        ("sci-000014", "answer"),
        ("sci-000015", "answer"),
        ("sci-000016", "answer"),
        ("sci-000017", "user_handoff"),
    ] {
        let row = frontier_row(&report, "actions", id, kind);
        assert_eq!(row["owner"], "user");
        assert_eq!(row["goals"], json!([root]));
        assert_eq!(row["evidence"][0]["host"], "h");
        assert_eq!(row["evidence"][0]["next_step"], "finish §3");
    }
}

#[test]
fn frontier_keeps_shelf_signals_and_claim_uncertainty() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    record(&dir, "sci-000001", "Root", "status: todo\n");
    record(
        &dir,
        "sci-000002",
        "Woken shelf",
        "status: shelved\nparent: sci-000001\ndefer: 2026-11-01\nwake_on: [sci-000006, sci-0000ff]\n",
    );
    record(
        &dir,
        "sci-000003",
        "Active",
        "status: doing\nparent: sci-000001\n",
    );
    record(
        &dir,
        "sci-000004",
        "Unverifiable",
        "status: doing\nparent: sci-000001\n",
    );
    record(
        &dir,
        "sci-000005",
        "Empty lane",
        "status: todo\nparent: sci-000001\nlane: true\n",
    );
    record(
        &dir,
        "sci-000006",
        "Closed wake target",
        "status: dropped\n",
    );
    common::write_claim(&env, "sci", "sci-000003", "test:agent", true);
    common::write_claim_in_view(&env, "sci", "sci-000004", "test:other", "other-pid-view");
    let report = env.json(&dir, &["tree", "sci-000001", "--deps", "--frontier"]);
    let shelf = frontier_row(&report, "actions", "sci-000002", "reconsider");
    for signal in ["shelf_due", "wake_target_closed", "wake_target_unknown"] {
        assert!(
            shelf["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["code"] == signal)
        );
    }
    let active = frontier_row(&report, "waits", "sci-000003", "already_active");
    assert_eq!(active["owner"], "agent");
    assert_eq!(active["evidence"][0]["evidence"]["owner"], "someone");
    frontier_row(&report, "waits", "sci-000002", "wake_target_unknown");
    assert!(
        frontier_row(&report, "waits", "sci-000004", "claim_unknown")
            .get("owner")
            .is_none()
    );
    assert!(
        frontier_row(&report, "waits", "sci-000005", "lifecycle_ineligible")
            .get("owner")
            .is_none()
    );
}

#[test]
fn frontier_follows_reopened_members_through_done_subgoals() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let foreign = env.init("fam");
    record(
        &local,
        "sci-000001",
        "Root",
        "status: todo\npieces: [fam-000002]\ndepends: [fam-000002]\n",
    );
    record(
        &local,
        "sci-000002",
        "Done subgoal",
        "status: done\nparent: sci-000001\ndepends: [sci-000009]\n",
    );
    record(
        &local,
        "sci-000003",
        "Reopened child",
        "status: todo\nprocess: direct\nparent: sci-000002\n",
    );
    record(
        &local,
        "sci-000004",
        "Dropped branch",
        "status: dropped\nparent: sci-000001\n",
    );
    record(
        &local,
        "sci-000005",
        "Hidden child",
        "status: todo\nparent: sci-000004\n",
    );
    record(
        &local,
        "sci-000009",
        "Prerequisite of completed subgoal",
        "status: todo\nprocess: direct\n",
    );
    record(&foreign, "fam-000002", "Done piece", "status: done\n");
    record(
        &foreign,
        "fam-000003",
        "Reopened member of piece",
        "status: todo\nprocess: direct\nparent: fam-000002\n",
    );
    let report = env.json(&local, &["tree", "sci-000001", "--deps", "--frontier"]);
    for subject in ["sci-000003", "fam-000003"] {
        let action = frontier_row(&report, "actions", subject, "pick_up");
        assert_eq!(action["affected"], json!([]));
        assert_eq!(action["goals"], json!(["sci-000001"]));
    }
    for id in ["sci-000004", "sci-000005", "sci-000009"] {
        assert!(!report.to_string().contains(id));
    }
    assert!(report["edges"].as_array().unwrap().contains(&json!({
        "from": "sci-000001", "to": "fam-000002", "kinds": ["piece"]
    })));
    assert_eq!(report["coverage"]["complete"], true);
}

#[test]
fn frontier_reports_each_missing_piece_at_its_declaring_connector() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let foreign = env.init("fam");
    record(&local, "sci-000001", "Root", "status: todo\n");
    record(
        &local,
        "sci-000002",
        "Done direct subgoal",
        "status: done\nparent: sci-000001\npieces: [fam-fffffe]\ndepends: [fam-fffffe]\n",
    );
    record(
        &local,
        "sci-000003",
        "Dependent branch",
        "status: todo\nparent: sci-000001\ndepends: [fam-000001]\n",
    );
    record(
        &foreign,
        "fam-000001",
        "Prerequisite goal",
        "status: todo\n",
    );
    record(
        &foreign,
        "fam-000002",
        "Done subgoal",
        "status: done\nparent: fam-000001\npieces: [sci-fffffe]\ndepends: [sci-fffffe]\n",
    );
    let report = env.json(&local, &["tree", "sci-000001", "--deps", "--frontier"]);
    let gaps = report["coverage"]["gaps"].as_array().unwrap();
    assert_eq!(gaps.len(), 2, "{report}");
    let waits = report["waits"].as_array().unwrap();
    assert_eq!(
        waits
            .iter()
            .filter(|wait| wait["kind"] == "member_unknown")
            .count(),
        2,
        "{report}"
    );
    for (subject, target, affected, goals) in [
        ("sci-000002", "fam-fffffe", json!([]), json!(["sci-000001"])),
        (
            "fam-000002",
            "sci-fffffe",
            json!(["sci-000003"]),
            json!(["fam-000001", "sci-000001"]),
        ),
    ] {
        let wait = frontier_row(&report, "waits", subject, "member_unknown");
        assert_eq!(wait["affected"], affected);
        assert_eq!(wait["goals"], goals);
        assert_eq!(wait["evidence"][0]["evidence"]["task"], target);
        assert!(
            gaps.iter()
                .any(|gap| gap["subject"] == subject && gap["source"] == wait["evidence"][0])
        );
    }
}

#[test]
fn frontier_pretty_discloses_changed_decision_scope() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    record(
        &dir,
        "sci-000001",
        "Drop candidate",
        "status: todo\nprocess: direct\n",
    );
    env.json(
        &dir,
        &[
            "decision",
            "open",
            "sci-000001",
            "--kind",
            "drop",
            "--origin",
            "test",
            "--text",
            "Drop this task?",
        ],
    );
    env.json(
        &dir,
        &["edit", "sci-000001", "--body", "New scope after opening"],
    );
    let args = ["tree", "sci-000001", "--deps", "--frontier"];
    let report = env.json(&dir, &args);
    let answer = frontier_row(&report, "actions", "sci-000001", "answer");
    assert!(
        answer["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["code"] == "scope_changed_since_open"),
        "{report}"
    );
    let out = env
        .cmd(&dir)
        .args(args)
        .args(["--pretty", "--color", "never"])
        .assert()
        .success();
    let pretty = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(
        pretty.contains("Scope changed since the decision opened"),
        "{pretty}"
    );
}

#[test]
fn frontier_action_order_uses_owner_subject_kind_and_support() {
    let expected = json!([
        [
            "user",
            "sci-000003",
            "answer",
            "24040d2e-3509-4e57-935b-9f2bc6f73f68"
        ],
        [
            "user",
            "sci-000003",
            "answer",
            "a44da260-c3d6-452a-9eed-a59d4ff289ba"
        ],
        ["agent", "sci-000002", "assess", null],
        ["agent", "sci-000002", "resume", null],
        ["agent", "sci-000003", "pick_up", null],
    ]);
    for reverse in [false, true] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        record(&dir, "sci-000001", "Root", "status: todo\n");
        let mut records = [
            (
                "sci-000002",
                "Unassessed park",
                "status: todo\nparent: sci-000001\n",
            ),
            (
                "sci-000003",
                "Two approvals",
                "status: todo\nprocess: direct\nparent: sci-000001\n",
            ),
        ];
        let mut approvals = [
            "24040d2e-3509-4e57-935b-9f2bc6f73f68",
            "a44da260-c3d6-452a-9eed-a59d4ff289ba",
        ];
        if reverse {
            records.reverse();
            approvals.reverse();
        }
        for (id, title, fields) in records {
            record(&dir, id, title, fields);
        }
        common::write_park(
            &env,
            "sci",
            "sci-000002",
            "test:park",
            "agent",
            dir.to_str().unwrap(),
        );
        for id in approvals {
            env.json(
                &dir,
                &[
                    "decision",
                    "open",
                    "sci-000003",
                    "--id",
                    id,
                    "--kind",
                    "approval",
                    "--origin",
                    "test",
                    "--text",
                    "Review this evidence?",
                    "--artifact-path",
                    "docs/plan.md",
                    "--artifact-sha256",
                    &"f".repeat(64),
                ],
            );
        }
        let report = env.json(&dir, &["tree", "sci-000001", "--deps", "--frontier"]);
        let rows: Vec<_> = report["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|action| {
                json!([
                    action["owner"],
                    action["subject"],
                    action["kind"],
                    action["evidence"][0]["entry"]
                ])
            })
            .collect();
        assert_eq!(json!(rows), expected);
    }
}
