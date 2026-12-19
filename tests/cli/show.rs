//! End-to-end CLI tests for `show`, `--summary`, `tree`, `doc`, and link forests.

use crate::cli_env::{overview_value, query_record, stamp};
use crate::common;
use crate::common::{
    TestEnv, as_agent, err_detail, err_kind, id_of, repo_with_worktree, warnings_of,
    worktree_with_excluded_docs, write_claim, write_doc,
};

/// `show` JSON with each action reason's `evidence.observed_at` removed: that stamp is
/// when this read observed claim liveness, so two reads straddling a second differ there
/// and nowhere else.
fn without_liveness_observation(show: &serde_json::Value) -> serde_json::Value {
    let mut show = show.clone();
    for action in show["actions"].as_array_mut().into_iter().flatten() {
        for reason in action["reasons"].as_array_mut().into_iter().flatten() {
            if let Some(evidence) = reason["evidence"].as_object_mut() {
                evidence.remove("observed_at");
            }
        }
    }
    show
}

#[test]
fn show_summary_format_and_recovery() {
    let mut env = TestEnv::new();
    let project = env.init("sci");
    write_doc(&project, "docs/input.md", "# Input\n");
    let id = id_of(env.json(
        &project,
        &[
            "add",
            "Work",
            "--source",
            "sci-ffffff",
            "--ref",
            "input (input): docs/input.md",
        ],
    ));
    write_claim(&env, "sci", &id, "fixture-owner", true);
    let caller = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(&project, caller.path().join("project with space")).unwrap();
    let full_args = [
        "-C",
        "project with space",
        "show",
        &id[4..],
        "--no-fetch",
        "--all-projects",
    ];
    let full = env.json(caller.path(), &full_args);
    assert_eq!(full["claim"]["session"], "fixture-owner");
    assert!(!full["warnings"].as_array().unwrap().is_empty());
    assert_eq!(full["inventory"][0]["handle"], "input");
    assert!(full.get("summary").is_none());

    let help = env.cmd(&project).args(["show", "--help"]).output().unwrap();
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--summary")
    );
    let pretty = env
        .cmd(&project)
        .args(["--pretty", "show", &id, "--summary"])
        .output()
        .unwrap();
    let from_env = env
        .cmd(&project)
        .env("TASKS_FORMAT", "pretty")
        .args(["show", &id, "--summary"])
        .output()
        .unwrap();
    for refused in [pretty, from_env] {
        assert_eq!(refused.status.code(), Some(1));
        assert!(refused.stdout.is_empty());
        assert_eq!(err_kind(&refused), "show_summary_requires_json");
    }

    let out = env
        .cmd(caller.path())
        .env("TASKS_FORMAT", "pretty")
        .arg("--json")
        .args(full_args)
        .arg("--summary")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let mut shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let summary = shown.as_object_mut().unwrap().remove("summary").unwrap();
    assert_eq!(summary["byte_limit"], 12_288);
    assert_eq!(summary["complete"], true);
    assert_eq!(
        without_liveness_observation(&shown),
        without_liveness_observation(&full)
    );
    let argv = summary["full"].as_array().unwrap();
    let args: Vec<_> = argv.iter().map(|arg| arg.as_str().unwrap()).collect();
    let absolute = std::path::absolute(caller.path().join("project with space")).unwrap();
    assert_eq!(
        &args[1..],
        &[
            "--json",
            "-C",
            absolute.to_str().unwrap(),
            "show",
            &id[4..],
            "--no-fetch",
            "--all-projects"
        ]
    );
    assert!(std::path::Path::new(args[0]).is_absolute());
    let recovered = std::process::Command::new(args[0])
        .current_dir(&project)
        .env_clear()
        .envs(common::isolated_env(env.home.path()))
        .args(&args[1..])
        .output()
        .unwrap();
    assert!(recovered.status.success(), "{recovered:?}");
    let recovered_json: serde_json::Value = serde_json::from_slice(&recovered.stdout).unwrap();
    assert_eq!(
        without_liveness_observation(&recovered_json),
        without_liveness_observation(&full)
    );
}

#[test]
fn show_summary_recovery_requires_directory() {
    let mut env = TestEnv::new();
    let project = env.init("sci");
    let id = id_of(env.json(&project, &["add", "Work"]));
    let file = project.join(format!("tasks/{id}.md"));
    let args = ["-C", file.to_str().unwrap(), "show", &id];
    env.cmd(&project).args(args).assert().success();
    let out = env
        .cmd(&project)
        .args(args)
        .arg("--summary")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(err_kind(&out), "io");
    assert!(err_detail(&out).contains("recovery directory"));
}

#[test]
fn show_summary_tail_and_limits() {
    use std::fmt::Write as _;

    let mut env = TestEnv::new();
    let project = env.init("sci");
    let id = id_of(env.json(&project, &["add", "Note history"]));
    let path = project.join(format!("tasks/{id}.md"));
    let created = std::fs::read_to_string(&path).unwrap();
    let show = || {
        env.cmd(&project)
            .args(["show", &id, "--summary"])
            .output()
            .unwrap()
    };
    let parse = |out: std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout.last(), Some(&b'\n'));
        assert!(out.stdout.len() <= 12_288);
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        (out.stdout.len(), json)
    };

    let mut tied = format!("{created}- 2026-10-31T00:00:00Z (fixture): edge λ\"\\\n");
    for index in 0..8 {
        writeln!(tied, "- 2026-10-31T00:00:00Z (fixture): recent {index}").unwrap();
    }
    std::fs::write(&path, &tied).unwrap();
    let (bytes, short) = parse(show());
    assert_eq!(short["summary"]["complete"], true);
    assert_eq!(
        short["summary"]["notes"],
        serde_json::json!({"total": 10, "shown": 10, "omitted": 0})
    );
    let pad = "x".repeat(12_288 - bytes);
    let at_limit = tied.replace("edge ", &format!("edge {pad}"));
    std::fs::write(&path, &at_limit).unwrap();
    let (bytes, exact) = parse(show());
    assert_eq!(bytes, 12_288);
    assert_eq!(exact["summary"]["complete"], true);
    let next = env.json(&project, &["next"]);
    assert!(next.get("summary").is_none());
    assert_eq!(next["next"]["task"]["id"], id);
    assert!(next["next"].get("summary").is_none());

    let over = at_limit.replace("edge ", "edge y");
    std::fs::write(&path, &over).unwrap();
    let (_, trimmed) = parse(show());
    assert_eq!(trimmed["summary"]["complete"], false);
    assert_eq!(
        trimmed["summary"]["notes"],
        serde_json::json!({"total": 10, "shown": 9, "omitted": 1})
    );
    assert_eq!(
        &trimmed["task"]["notes"].as_array().unwrap()[1..],
        &exact["task"]["notes"].as_array().unwrap()[2..]
    );
    let enormous = format!(
        "{over}- 2026-10-31T00:00:00Z (fixture): {}\n",
        "x".repeat(12_288)
    );
    std::fs::write(&path, enormous).unwrap();
    let (_, trimmed) = parse(show());
    assert_eq!(
        trimmed["summary"]["notes"],
        serde_json::json!({"total": 11, "shown": 1, "omitted": 10})
    );
    assert_eq!(trimmed["task"]["notes"][0], short["task"]["notes"][0]);

    let mut long = created.clone();
    for index in 0..2_699 {
        writeln!(long, "- 2026-10-31T00:00:00Z (fixture): note {index}").unwrap();
    }
    std::fs::write(&path, long).unwrap();
    let (_, trimmed) = parse(show());
    let full = env.json(&project, &["show", &id]);
    let notes = trimmed["task"]["notes"].as_array().unwrap();
    let full_notes = full["task"]["notes"].as_array().unwrap();
    assert_eq!(trimmed["summary"]["notes"]["total"], 2_700);
    assert!(notes.len() > 1 && notes.len() < full_notes.len());
    assert_eq!(notes[0], full_notes[0]);
    assert_eq!(
        &notes[1..],
        &full_notes[full_notes.len() + 1 - notes.len()..]
    );

    std::fs::write(&path, created.split_once("## Notes\n").unwrap().0).unwrap();
    let (_, empty) = parse(show());
    assert_eq!(empty["summary"]["complete"], true);
    assert_eq!(
        empty["summary"]["notes"],
        serde_json::json!({"total": 0, "shown": 0, "omitted": 0})
    );
    assert!(empty["task"].get("notes").is_none());

    let unmarked = format!(
        "{}## Notes\n\n- 2026-10-31T00:00:00Z (fixture): created\n- 2026-10-31T00:00:00Z (fixture): {}\n",
        created.split_once("## Notes\n").unwrap().0,
        "x".repeat(12_288),
    );
    std::fs::write(&path, unmarked).unwrap();
    let (_, legacy) = parse(show());
    assert_eq!(
        legacy["summary"]["notes"],
        serde_json::json!({"total": 2, "shown": 0, "omitted": 2})
    );
    assert!(legacy["task"].get("notes").is_none());
}

#[test]
fn show_summary_required_payload_overflow() {
    let mut env = TestEnv::new();
    let project = env.init("sci");
    let large = "x".repeat(12_288);
    let body = id_of(env.json(&project, &["add", "Large body", "--body", &large]));
    write_doc(&project, "docs/input.md", "# Input\n");
    let inventory = id_of(env.json(
        &project,
        &[
            "add",
            "Large inventory",
            "--ref",
            &format!("input (input): docs/input.md — {large}"),
        ],
    ));
    let origin = format!("codex:{large}");
    let creation = id_of(env.json(
        &project,
        &["add", "Large creation note", "--origin-session", &origin],
    ));
    let warnings = id_of(env.json(&project, &["add", "Large warning list"]));
    let path = project.join(format!("tasks/{warnings}.md"));
    let raw = std::fs::read_to_string(&path).unwrap();
    let missing = (0..450)
        .map(|index| format!("sci-{index:06x}"))
        .collect::<Vec<_>>();
    let raw = raw.replacen(
        "\n---\n",
        &format!("\nrelated: [{}]\n---\n", missing.join(", ")),
        1,
    );
    std::fs::write(&path, raw).unwrap();

    for (id, field) in [
        (body, "body"),
        (inventory, "inventory"),
        (creation, "creation"),
        (warnings, "warnings"),
    ] {
        let full = env.json(&project, &["show", &id]);
        let required = match field {
            "body" => &full["task"]["body"],
            "creation" => &full["task"]["notes"][0]["origin_session"],
            other => &full[other],
        };
        assert!(
            serde_json::to_vec(required).unwrap().len() > 12_288,
            "{field}"
        );
        let out = env
            .cmd(&project)
            .args(["show", &id, "--summary"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        assert_eq!(err_kind(&out), "show_summary_too_large", "{field}");
        assert!(err_detail(&out).contains("capture stdout to a file"));
    }
}

#[test]
fn show_resolves_local_and_foreign_dependencies() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let f = env.json(&fam, &["add", "Foreign dep"]);
    let fid = f["id"].as_str().unwrap().to_string();
    let a = env.json(&sci, &["add", "Local dep"]);
    let aid = a["id"].as_str().unwrap().to_string();
    let b = env.json(&sci, &["add", "Main", "--depends", &aid, "--depends", &fid]);
    let bid = b["id"].as_str().unwrap().to_string();
    let s = env.json(&sci, &["show", &bid]);
    let deps = s["depends_on"].as_array().unwrap();
    assert_eq!(deps.len(), 2);
    assert_eq!(deps[0]["id"], aid);
    assert_eq!(deps[0]["title"], "Local dep");
    assert_eq!(deps[0]["resolved"], true);
    assert_eq!(deps[1]["id"], fid);
    assert_eq!(deps[1]["title"], "Foreign dep");

    let today = s["depends_on"][0]["updated"].as_str().unwrap()[..10].to_string();
    let out = env
        .cmd(&sci)
        .args(["--pretty", "--color", "always", "show", &bid])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&format!(
            "\x1b[2m{aid}\x1b[0m  \x1b[2mdepends on\x1b[0m  todo     \x1b[38;2;163;88;159mP2\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  Local dep"
        )),
        "{text:?}"
    );
    assert!(
        text.contains(&format!(
            "\x1b[2m{fid}\x1b[0m  \x1b[2mdepends on\x1b[0m  todo     \x1b[38;2;163;88;159mP2\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  Foreign dep"
        )),
        "{text:?}"
    );

    std::fs::remove_file(fam.join(format!("tasks/{fid}.md"))).unwrap();
    let s = env.json(&sci, &["show", &bid]);
    assert_eq!(s["depends_on"][1]["resolved"], false);
    assert_eq!(s["depends_on"][1]["title"], serde_json::Value::Null);
    assert_eq!(s["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(env.fail(&sci, &["show", "sci-000000"]), "task_not_found");
    assert_eq!(env.fail(&sci, &["show", "bogus"]), "invalid_id");
}

#[test]
fn show_pretty_prints_the_model_line() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Pretty", "-p", "2"]));
    env.cmd(&sci)
        .args(["done", &id, "landed"])
        .env("TASKS_MODEL", "claude-fable-5-1")
        .assert()
        .success();
    let out = env
        .cmd(&sci)
        .args(["--pretty", "show", &id])
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout);
    assert_eq!(
        overview_value(&text, "model").as_deref(),
        Some("claude-fable-5-1")
    );
}

#[test]
fn show_closed_records_keeps_missing_historical_plan_links() {
    for close in ["done", "drop"] {
        for step in [false, true] {
            let mut env = TestEnv::new();
            let dir = env.init("sci");
            let plan = "docs/plans/history.md";
            write_doc(&dir, plan, "### Task 1: A\n");
            let mut args = vec!["add", "History", "--plan", "history"];
            if step {
                args.extend(["--step", "Task 1: A"]);
            }
            let id = id_of(env.json(&dir, &args));
            env.json(&dir, &[close, &id, "finished"]);
            let before = env.json(&dir, &["show", &id]);
            std::fs::remove_file(dir.join(plan)).unwrap();

            env.check(&dir);
            let shown = env.json(&dir, &["show", &id]);
            assert_eq!(shown["task"], before["task"]);
            assert_eq!(shown["plan_path"], before["plan_path"]);
            if step {
                assert_eq!(shown["step_found"], false);
            } else {
                assert!(shown.get("step_found").is_none());
            }
            assert!(
                shown["warnings"].as_array().unwrap().iter().any(|w| {
                    let w = w.as_str().unwrap();
                    w.contains(plan) && w.contains("unavailable")
                }),
                "{shown}"
            );
        }
    }
}

#[test]
fn show_missing_plans_stay_readable_and_keep_read_failures() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let plan = "docs/plans/history.md";
    write_doc(&dir, plan, "### Task 1: A\n");
    let linked = |title| {
        id_of(env.json(
            &dir,
            &["add", title, "--plan", "history", "--step", "Task 1: A"],
        ))
    };
    let open = linked("Open");
    let shelved = linked("Shelved");
    let closed = linked("Closed");
    env.json(&dir, &["shelve", &shelved, "--defer", "30d", "later"]);
    env.json(&dir, &["done", &closed]);
    std::fs::remove_file(dir.join(plan)).unwrap();
    for id in [&open, &shelved] {
        let shown = env.json(&dir, &["show", id]);
        assert!(shown.get("step_found").is_none(), "{shown}");
        assert_eq!(shown["inventory"][0]["status"], "missing");
    }
    let next = env.json(&dir, &["next"]);
    assert!(next["next"].get("step_found").is_none(), "{next}");
    assert_eq!(next["next"]["inventory"][0]["status"], "missing");

    std::fs::write(dir.join(plan), [0xff]).unwrap();
    assert_eq!(env.fail(&dir, &["show", &closed]), "io");
    std::fs::remove_file(dir.join(plan)).unwrap();
    std::fs::create_dir(dir.join(plan)).unwrap();
    let shown = env.json(&dir, &["show", &closed]);
    assert!(shown.get("step_found").is_none(), "{shown}");
    assert_eq!(shown["inventory"][0]["status"], "missing");
    assert!(
        shown["warnings"]
            .to_string()
            .contains("is not a regular file")
    );
}

#[test]
fn tree_nests_prunes_and_orders() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal", "-p", "1"]));
    let big = id_of(env.json(&dir, &["add", "Big", "--parent", &goal, "--size", "l"]));
    let small = id_of(env.json(&dir, &["add", "Small", "--parent", &goal, "--size", "xs"]));
    let deep = id_of(env.json(&dir, &["add", "Deep", "--parent", &big]));
    let loner = id_of(env.json(&dir, &["add", "Loner", "-p", "3"]));
    env.json(&dir, &["done", &small]);

    let tree = env.json(&dir, &["tree"]);
    let nodes = tree["nodes"].as_array().unwrap();
    assert_eq!(nodes[0]["id"], goal);
    assert_eq!(nodes[1]["id"], loner);
    let goal_children = nodes[0]["children"].as_array().unwrap();
    assert_eq!(goal_children.len(), 1, "closed Small is pruned: {tree}");
    assert_eq!(goal_children[0]["id"], big);
    assert_eq!(goal_children[0]["children"][0]["id"], deep);
    assert_eq!(nodes[0]["child_count"], 2);
    assert_eq!(nodes[0]["open_descendant_count"], 2);

    let all = env.json(&dir, &["tree", "--all"]);
    let goal_children = all["nodes"][0]["children"].as_array().unwrap();
    let ids: Vec<&str> = goal_children
        .iter()
        .map(|n| n["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [small.as_str(), big.as_str()],
        "ready order: xs before l"
    );

    let sub = env.json(&dir, &["tree", &big]);
    assert_eq!(sub["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(sub["nodes"][0]["id"], big);
    assert_eq!(env.fail(&dir, &["tree", "sci-ffffff"]), "task_not_found");

    // an open task under a closed parent stays visible with its closed ancestor
    env.json(&dir, &["done", &deep]);
    env.json(&dir, &["done", &big]);
    env.json(&dir, &["edit", &deep, "--status", "todo"]);
    let tree = env.json(&dir, &["tree"]);
    let big_node = &tree["nodes"][0]["children"][0];
    assert_eq!(big_node["id"], big);
    assert_eq!(big_node["status"], "done");
    assert_eq!(big_node["children"][0]["id"], deep);

    let out = env.cmd(&dir).args(["--pretty", "tree"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&format!("{goal}        P1")), "{text}");
    assert!(
        text.contains(&format!("└─ {big}     P2")),
        "children carry tree connectors: {text}"
    );
}

#[test]
fn tree_all_projects_groups_by_project_in_registry_order() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    // sci's root outranks fam's, but registry order (fam before sci) wins
    let s_goal = id_of(env.json(&sci, &["add", "S goal", "-p", "0"]));
    let s_child = id_of(env.json(&sci, &["add", "S child", "--parent", &s_goal]));
    let f_goal = id_of(env.json(&fam, &["add", "F goal", "-p", "3"]));
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["tree", "--all-projects"]);
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 2, "{v}");
    assert_eq!(nodes[0]["id"], f_goal);
    assert_eq!(nodes[1]["id"], s_goal);
    assert_eq!(nodes[1]["children"][0]["id"], s_child);

    let out = env
        .cmd(nowhere.path())
        .args(["tree", &s_goal, "--all-projects"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "id and --all-projects conflict");
}

#[test]
fn orphaned_tasks_are_roots_in_tree_and_roadmap() {
    use unicode_width::UnicodeWidthStr as _;

    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let mid = id_of(env.json(&dir, &["add", "Mid", "--parent", &goal, "-p", "0"]));
    let kid = id_of(env.json(&dir, &["add", "Kid", "--parent", &mid]));
    let standalone = id_of(env.json(&dir, &["add", "Standalone", "--status", "idea", "-p", "1"]));
    let lane = id_of(env.json(&dir, &["add", "Lane", "--lane", "-p", "4"]));
    std::fs::remove_file(dir.join(format!("tasks/{goal}.md"))).unwrap();
    let tree = env.json(&dir, &["tree"]);
    assert_eq!(tree["nodes"][0]["id"], mid, "{tree}");
    assert_eq!(tree["nodes"][0]["children"][0]["id"], kid, "{tree}");
    let prime = env.json(&dir, &["prime"]);
    assert_eq!(prime["roadmap"][0]["id"], mid, "{prime}");

    for command in ["tree", "prime"] {
        let pretty = env.pretty(&dir, &[command]);
        let heading = pretty
            .lines()
            .find(|line| line.trim_start() == "Ungrouped tasks:")
            .unwrap_or_else(|| panic!("missing Ungrouped tasks heading in {pretty}"));
        let (tree, ungrouped) = pretty
            .split_once(heading)
            .unwrap_or_else(|| panic!("missing ungrouped section in {pretty}"));
        let first_row = ungrouped.lines().find(|line| line.contains(&mid)).unwrap();
        let heading_prefix = heading.strip_suffix("Ungrouped tasks:").unwrap();
        let (row_prefix, _) = first_row.split_once(&mid).unwrap();
        assert_eq!(heading_prefix.width(), row_prefix.width(), "{pretty}");
        assert!(tree.contains(&lane), "{pretty}");
        assert!(
            !tree.contains(&mid) && !tree.contains(&standalone),
            "{pretty}"
        );
        assert!(
            ungrouped.contains(&mid) && ungrouped.contains(&standalone),
            "{pretty}"
        );
        assert!(ungrouped.contains(&format!("└─ {kid}")), "{pretty}");

        let scaled = env
            .cmd(&dir)
            .env("TASKS_TEXT_SIZING", "always")
            .env("COLUMNS", "40")
            .args(["--pretty", "--color", "always", command])
            .output()
            .unwrap();
        assert!(scaled.status.success(), "{scaled:?}");
        let scaled = String::from_utf8(scaled.stdout).unwrap();
        assert!(
            scaled.contains("\x1b]66;s=2:n=3:d=4:w=7:v=2;Ungrouped\x07"),
            "{scaled:?}"
        );
    }
    let subtree = env.pretty(&dir, &["tree", &kid]);
    assert!(
        subtree.contains(&kid) && !subtree.contains("Ungrouped tasks:"),
        "{subtree}"
    );

    // kid's own parent (mid) still exists; the walk only runs into the missing
    // grandparent (goal), so the write still succeeds.
    env.json(&dir, &["note", &kid, "still writable"]);
}

#[test]
fn show_reports_parent_and_children_and_list_filters_by_parent() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    // priorities pin the order: children are reported in ready order, not id order
    let two = id_of(env.json(&dir, &["add", "Two", "--parent", &goal, "-p", "2"]));
    let one = id_of(env.json(&dir, &["add", "One", "--parent", &goal, "-p", "1"]));
    let other = id_of(env.json(&dir, &["add", "Other"]));
    let shown = env.json(&dir, &["show", &one]);
    assert_eq!(shown["parent"]["id"], goal);
    assert_eq!(shown["parent"]["title"], "Goal");
    assert_eq!(shown["parent"]["status"], "todo");
    assert!(shown.get("children").is_none());
    let shown = env.json(&dir, &["show", &goal]);
    assert_eq!(shown["parent"], serde_json::Value::Null);
    let kids: Vec<&str> = shown["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(kids, [one.as_str(), two.as_str()]);
    let filtered = env.json(&dir, &["list", "--parent", &goal]);
    let ids: Vec<&str> = filtered["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(!ids.contains(&other.as_str()));
    assert_eq!(
        env.fail(&dir, &["list", "--parent", "sci-ffffff"]),
        "task_not_found"
    );

    let today = env.json(&dir, &["show", &one])["task"]["updated"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    let colored = |id: &str| {
        let out = env
            .cmd(&dir)
            .args(["--pretty", "--color", "always", "show", id])
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let text = colored(&goal);
    assert!(
        text.contains(&format!(
            "\x1b[2m{one}\x1b[0m  \x1b[2mchild\x1b[0m  todo     \x1b[38;2;215;95;215mP1\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  One"
        )),
        "{text:?}"
    );
    assert!(
        text.contains(&format!(
            "\x1b[2m{two}\x1b[0m  \x1b[2mchild\x1b[0m  todo     \x1b[38;2;163;88;159mP2\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  Two"
        )),
        "{text:?}"
    );

    env.json(&dir, &["block", &two, "waiting"]);
    let text = colored(&goal);
    assert!(
        text.contains(&format!(
            "\x1b[2m{two}\x1b[0m  \x1b[2mchild\x1b[0m  \x1b[31mblocked\x1b[0m  \x1b[38;2;163;88;159mP2\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  Two"
        )),
        "footer statuses use the same role as tables: {text:?}"
    );
    let text = colored(&one);
    assert!(
        text.contains(&format!(
            "\x1b[2m{goal}\x1b[0m  \x1b[2mparent\x1b[0m  todo     \x1b[38;2;163;88;159mP2\x1b[0m  -  -  -  \x1b[38;2;0;215;255m{today}\x1b[0m  Goal"
        )),
        "{text:?}"
    );
}

#[test]
fn show_warns_when_the_parent_is_missing_from_the_scan() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let kid = id_of(env.json(&dir, &["add", "Kid", "--parent", &goal]));
    std::fs::remove_file(dir.join(format!("tasks/{goal}.md"))).unwrap();
    let out = env.cmd(&dir).args(["show", &kid]).output().unwrap();
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shown["parent"], serde_json::Value::Null, "{shown}");
    assert_eq!(
        shown["warnings"],
        serde_json::json!([format!("parent {goal} not found")]),
        "{shown}"
    );
}

#[test]
fn show_resolves_a_foreign_id_read_only() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    write_doc(&fam, "docs/specs/2026-09-03-far-design.md", "# Far\n");
    let f = id_of(env.json(&fam, &["add", "Far", "--spec", "far"]));
    env.json(&fam, &["note", &f, "seen from afar"]);
    let shown = env.json(&sci, &["show", &f]);
    assert_eq!(shown["task"]["id"], f);
    assert_eq!(shown["task"]["notes"][1]["text"], "seen from afar");
    let spec_path = shown["spec_path"].as_str().unwrap();
    assert!(spec_path.starts_with(fam.to_str().unwrap()), "{spec_path}");
    assert_eq!(env.fail(&sci, &["show", "zzz-000001"]), "unresolvable_id");
    assert_eq!(env.fail(&sci, &["show", "fam-ffffff"]), "task_not_found");

    // relationships are read from the foreign project too
    let kid = id_of(env.json(&fam, &["add", "Kid", "--parent", &f]));
    let shown = env.json(&sci, &["show", &f]);
    assert_eq!(shown["children"][0]["id"], kid);
    assert_eq!(env.json(&sci, &["show", &kid])["parent"]["id"], f);

    let registry = env.home.path().join(".config/tasks/projects.toml");
    let mut text = std::fs::read_to_string(&registry).unwrap();
    text.push_str(&format!("zzz = {:?}\n", fam.to_str().unwrap()));
    std::fs::write(&registry, text).unwrap();
    assert_eq!(env.fail(&sci, &["show", "zzz-000001"]), "config");
}

#[test]
fn tree_routes_a_bare_id_by_its_prefix_like_show() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let goal = id_of(env.json(&fam, &["add", "Goal", "-p", "2"]));
    let kid = id_of(env.json(&fam, &["add", "Kid", "-p", "2", "--parent", &goal]));

    // The subtree of an id is read from that id's own project (docs/project-operations.md),
    // the way `show` and every write command already route it.
    let v = env.json(&sci, &["tree", &goal]);
    assert_eq!(v["nodes"][0]["id"], goal, "{v}");
    assert_eq!(v["nodes"][0]["children"][0]["id"], kid, "{v}");

    // The errors `show` gives for the same ids, rather than a misleading task_not_found
    // for a prefix that names no project at all.
    assert_eq!(env.fail(&sci, &["tree", "zzz-000001"]), "unresolvable_id");
    assert_eq!(env.fail(&sci, &["tree", "fam-ffffff"]), "task_not_found");

    // An explicit --project is the caller naming the scope, and wins over the prefix.
    assert_eq!(
        env.fail(&sci, &["tree", "--project", "sci", &goal]),
        "task_not_found"
    );

    // A local id still reads locally.
    let here = id_of(env.json(&sci, &["add", "Here", "-p", "2"]));
    let v = env.json(&sci, &["tree", &here]);
    assert_eq!(v["nodes"][0]["id"], here, "{v}");
}

#[test]
fn doc_reads_local_and_main_only_documents_with_stderr_warnings() {
    let mut env = TestEnv::new();
    let (main, side, id) = worktree_with_excluded_docs(&mut env);
    let expected = std::fs::read(main.join("docs/plans/x.md")).unwrap();
    for dir in [&main, &side] {
        let out = env.cmd(dir).args(["doc", &id, "--plan"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, expected);
        if dir == &side {
            assert!(String::from_utf8_lossy(&out.stderr).contains("main checkout"));
        }
    }
    let suffix = id.rsplit_once('-').unwrap().1;
    let out = env
        .cmd(&main)
        .args(["doc", suffix, "--spec"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stdout, b"# X\n");
}

#[test]
fn doc_reads_recorded_checkout_and_foreign_project() {
    let mut env = TestEnv::new();
    let (main, side, _) = repo_with_worktree(&mut env);
    write_doc(&side, "docs/plans/only.md", "# Only there");
    let id = id_of(env.json(&side, &["add", "There", "--plan", "only"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let caller = env.init("fam");
    for dir in [&main, &caller] {
        let out = env.cmd(dir).args(["doc", &id, "--plan"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        assert_eq!(out.stdout, b"# Only there");
        assert!(String::from_utf8_lossy(&out.stderr).contains("exists only"));
    }
}

#[test]
fn doc_plan_filter_parked_uses_recorded_copy() {
    let mut env = TestEnv::new();
    let (main, side, _) = repo_with_worktree(&mut env);
    for plan in ["first", "second"] {
        write_doc(&side, &format!("docs/plans/{plan}.md"), "# Plan\n");
    }
    let id = id_of(env.json(&side, &["add", "There", "--plan", "first"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &side, "agent-a")
        .args(["park", &id, "continue here"])
        .assert()
        .success();
    assert_eq!(
        env.json(
            &main,
            &["list", "--parked", "--plan", "docs/plans/first.md"]
        )["tasks"][0]["id"],
        id
    );
    assert!(
        env.json(
            &main,
            &["list", "--parked", "--plan", "docs/plans/second.md"]
        )["tasks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // A present local copy takes precedence over the record a park names.
    std::fs::copy(
        side.join(format!("tasks/{id}.md")),
        main.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    let record = main.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&record)
        .unwrap()
        .replace("docs/plans/first.md", "docs/plans/second.md");
    std::fs::write(record, text).unwrap();
    assert!(
        env.json(
            &main,
            &["list", "--parked", "--plan", "docs/plans/first.md"]
        )["tasks"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        env.json(
            &main,
            &[
                "search",
                "There",
                "--parked",
                "--plan",
                "docs/plans/second.md"
            ]
        )["tasks"][0]["id"],
        id
    );
}

/// The warnings in `v` that say a document was read from the main checkout at `main`.
fn main_checkout_warnings(v: &serde_json::Value, main: &std::path::Path) -> Vec<String> {
    v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|w| w.as_str())
        .filter(|w| w.contains("main checkout") && w.contains(main.to_str().unwrap()))
        .map(str::to_string)
        .collect()
}

#[test]
fn show_closed_record_reads_historical_plan_from_main_before_warning_when_missing() {
    let mut env = TestEnv::new();
    let (main, side, id) = worktree_with_excluded_docs(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    env.json(&side, &["done", &id]);
    let shown = env.json(&side, &["show", &id]);
    assert_eq!(shown["step_found"], true);
    assert_eq!(
        shown["plan_path"],
        main.join("docs/plans/x.md").to_str().unwrap()
    );
    assert_eq!(main_checkout_warnings(&shown, &main).len(), 2);

    write_doc(&main, "docs/plans/x.md", "### Task 2: B\n");
    let changed = env.json(&side, &["show", &id]);
    assert_eq!(changed["step_found"], false);
    assert!(
        !changed["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("unavailable"))
    );

    std::fs::remove_file(main.join("docs/plans/x.md")).unwrap();
    env.check(&side);
    let missing = env.json(&side, &["show", &id]);
    assert_eq!(missing["task"], shown["task"]);
    assert_eq!(missing["step_found"], false);
    assert!(missing["warnings"].as_array().unwrap().iter().any(|w| {
        let w = w.as_str().unwrap();
        w.contains("docs/plans/x.md") && w.contains("unavailable")
    }));
}

#[test]
#[cfg(unix)]
fn show_historical_plan_keeps_main_checkout_metadata_failures() {
    use std::os::unix::fs::PermissionsExt;

    let mut env = TestEnv::new();
    let (main, side, id) = worktree_with_excluded_docs(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    env.json(&side, &["done", &id]);
    let plans = main.join("docs/plans");
    let permissions = std::fs::metadata(&plans).unwrap().permissions();
    std::fs::set_permissions(&plans, std::fs::Permissions::from_mode(0o000)).unwrap();
    let denied = env.cmd(&side).args(["show", &id]).output().unwrap();
    std::fs::set_permissions(&plans, permissions).unwrap();
    assert_eq!(denied.status.code(), Some(1), "{denied:?}");
    assert_eq!(err_kind(&denied), "io");

    std::fs::remove_file(plans.join("x.md")).unwrap();
    std::fs::create_dir(plans.join("x.md")).unwrap();
    let shown = env.json(&side, &["show", &id]);
    assert!(shown.get("step_found").is_none(), "{shown}");
    assert_eq!(shown["inventory"][1]["status"], "missing");
    assert!(
        shown["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(plans.join("x.md").to_str().unwrap()) && w.contains("is not a regular file")
        }),
        "{shown}"
    );
}

#[test]
fn show_add_and_edit_in_a_worktree_read_git_excluded_docs_from_the_main_checkout() {
    let mut env = TestEnv::new();
    let (main, side, id) = worktree_with_excluded_docs(&mut env);

    // show reads the step from main's plan and points at main's copies.
    let v = env.json(&side, &["show", &id]);
    assert_eq!(v["step_found"], true, "{v}");
    for key in ["spec_path", "plan_path"] {
        let path = v[key].as_str().unwrap();
        assert!(path.starts_with(main.to_str().unwrap()), "{key}: {path}");
        assert!(std::path::Path::new(path).is_file(), "{key}: {path}");
    }
    assert_eq!(main_checkout_warnings(&v, &main).len(), 2, "{v}");

    // Keep the copies equal and older than the first write; real-clock stamps can otherwise
    // make that write look like a same-second fork of main's unchanged record.
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }

    // An edit that revalidates the step, and one that moves it, both succeed.
    let v = env.json(&side, &["edit", &id, "-p", "1"]);
    assert_eq!(main_checkout_warnings(&v, &main).len(), 1, "{v}");
    let v = env.json(&side, &["edit", &id, "--step", "Task 2: B"]);
    assert_eq!(main_checkout_warnings(&v, &main).len(), 1, "{v}");
    let v = env.json(&side, &["show", &id]);
    assert_eq!(v["task"]["step"], "Task 2: B", "{v}");
    assert_eq!(v["step_found"], true, "{v}");

    // add links by bare name and by path, finding both only in main.
    let v = env.json(
        &side,
        &[
            "add",
            "U",
            "--spec",
            "x",
            "--plan",
            "docs/plans/x.md",
            "--step",
            "Task 1: A",
        ],
    );
    assert_eq!(main_checkout_warnings(&v, &main).len(), 2, "{v}");
    let added = env.json(&side, &["show", &id_of(v)]);
    assert_eq!(added["task"]["spec"], "docs/specs/x-design.md", "{added}");
    assert_eq!(added["task"]["plan"], "docs/plans/x.md", "{added}");

    // A step main's plan lacks is still refused, and so is a doc absent from both.
    assert_eq!(
        env.fail(&side, &["edit", &id, "--step", "Task 9: Z"]),
        "validation"
    );
    assert_eq!(
        env.fail(&side, &["edit", &id, "--plan", "nosuch"]),
        "doc_not_found"
    );
    assert_eq!(
        env.fail(&side, &["edit", &id, "--plan", "docs/plans/nosuch.md"]),
        "doc_not_found"
    );

    // The main checkout itself warns about nothing.
    let v = env.json(&main, &["show", &id]);
    assert!(main_checkout_warnings(&v, &main).is_empty(), "{v}");
}

fn links_forest_fixture(env: &mut TestEnv, ready: bool) -> std::path::PathBuf {
    let dir = env.init("demo");
    let stamps = ("2026-12-07", "2026-12-08");
    let focal_links = if ready {
        "depends: [demo-000020]\nrelated: [demo-000020, demo-000021, demo-000099]\n"
    } else {
        "depends: [demo-000020, demo-000099]\nrelated: [demo-000020, demo-000021]\n"
    };
    query_record(
        &dir,
        "demo-000010",
        "Focal work",
        "todo",
        1,
        stamps,
        &format!("parent: demo-000001\nwake_on: [demo-000020]\n{focal_links}"),
    );
    for (id, title, status, fields) in [
        ("demo-000001", "Release", "doing", ""),
        (
            "demo-000020",
            "Prepare input",
            "done",
            "parent: demo-000001\n",
        ),
        ("demo-000021", "Check docs", "done", "parent: demo-000001\n"),
    ] {
        query_record(&dir, id, title, status, 2, stamps, fields);
    }
    if !ready {
        query_record(
            &dir,
            "demo-000030",
            "Write notes",
            "todo",
            2,
            stamps,
            "parent: demo-000010\n",
        );
    }
    dir
}

fn links_forest_section(text: &str) -> &str {
    let (_, after_rule) = text.split_once("── links ").expect("links heading");
    let (_, body) = after_rule.split_once('\n').expect("links rows");
    body.split("\n── ").next().unwrap()
}

fn links_forest_assert_rows(section: &str, expected_ids: &[&str]) {
    let ids: Vec<_> = section
        .split_whitespace()
        .filter(|word| word.starts_with("demo-"))
        .collect();
    assert_eq!(ids, expected_ids, "{section}");
    let row = |id: &str| {
        section
            .lines()
            .find(|line| line.contains(id))
            .unwrap_or_else(|| panic!("{id}: {section}"))
            .trim_start()
    };
    assert!(row("demo-000001").starts_with("demo-000001"), "{section}");
    let first = row("demo-000020");
    assert!(first.starts_with("├─ demo-000020"), "{section}");
    assert!(first.contains("depends on, wake on"), "{section}");
    assert!(!first.contains("related"), "{section}");
    assert!(
        row("demo-000021").starts_with("└─ demo-000021"),
        "{section}"
    );
    assert!(row("demo-000099").starts_with("demo-000099"), "{section}");
    assert!(section.contains("(unresolved)"), "{section}");
}

#[test]
fn links_forest_show_and_summary_keep_the_public_relationships() {
    let mut env = TestEnv::new();
    let dir = links_forest_fixture(&mut env, false);
    let shown = env.json(&dir, &["show", "demo-000010"]);
    let summary = env.json(&dir, &["show", "demo-000010", "--summary"]);
    let row = |id, title, status| serde_json::json!({"id": id, "title": title, "status": status, "updated": "2026-12-08T00:00:00Z"});
    let resolved = |id, title| {
        let mut item = row(id, title, "done");
        item["resolved"] = serde_json::json!(true);
        item
    };
    let first = resolved("demo-000020", "Prepare input");
    let second = resolved("demo-000021", "Check docs");
    for output in [&shown, &summary] {
        assert_eq!(output["parent"], row("demo-000001", "Release", "doing"));
        assert_eq!(
            output["depends_on"],
            serde_json::json!([first, {"id": "demo-000099", "resolved": false}])
        );
        assert_eq!(output["related_to"], serde_json::json!([first, second]));
        assert_eq!(output["wake_targets"], serde_json::json!([first]));
        assert_eq!(
            output["children"],
            serde_json::json!([row("demo-000030", "Write notes", "todo")])
        );
        assert_eq!(
            warnings_of(output),
            ["dependency demo-000099 is unreachable"]
        );
        assert!(output.get("links").is_none(), "{output}");
    }
    assert_eq!(summary["summary"]["complete"], true);

    let pretty = env.pretty(&dir, &["show", "demo-000010"]);
    let section = links_forest_section(&pretty);
    links_forest_assert_rows(
        section,
        &[
            "demo-000001",
            "demo-000020",
            "demo-000021",
            "demo-000099",
            "demo-000030",
        ],
    );
    assert!(
        section.lines().any(|line| line.starts_with("demo-000030")),
        "{section}"
    );
}

#[test]
fn links_forest_next_embeds_the_same_relationships_for_a_ready_task() {
    let mut env = TestEnv::new();
    // A child would make the focal record a goal. Put the unresolved link in related
    // instead of depends so the focal record stays in next's actionable pool.
    let dir = links_forest_fixture(&mut env, true);
    let shown = env.json(&dir, &["show", "demo-000010"]);
    let args = ["next", "--under", "demo-000001"];
    let next = env.json(&dir, &args);
    let fields = &next["next"];
    assert_eq!(fields["task"]["id"], "demo-000010", "{next}");
    for key in ["parent", "depends_on", "wake_targets", "related_to"] {
        assert_eq!(fields[key], shown[key], "{key}: {next}");
    }
    for key in ["children", "links", "warnings"] {
        assert!(fields.get(key).is_none(), "{key}: {next}");
    }
    assert_eq!(
        warnings_of(&next),
        ["related task demo-000099 is unreachable"]
    );

    let pretty = env.pretty(&dir, &args);
    let section = links_forest_section(&pretty);
    links_forest_assert_rows(
        section,
        &["demo-000001", "demo-000020", "demo-000021", "demo-000099"],
    );
}
