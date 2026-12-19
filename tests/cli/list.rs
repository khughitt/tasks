//! End-to-end CLI tests for `list`, `ready`, `next`, complexity cutoffs, and `--by-project`.

use crate::cli_env::{by_project_layout, list_ids, search_ids, stamp, strings, two_roots};
use crate::common::{
    TestEnv, alias_registry, as_agent, err_detail, err_kind, error_of, id_of, warnings_of,
    write_claim, write_park,
};

#[test]
fn next_is_the_head_of_ready_in_show_shape() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let nowhere = tempfile::tempdir().unwrap();

    let empty = env.json(nowhere.path(), &["next", "--all-projects"]);
    assert_eq!(empty["next"], serde_json::Value::Null);
    assert_eq!(empty["warnings"], serde_json::json!([]));
    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "next", "--all-projects"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "nothing ready");

    // Top and Piece are both P1; Top is sized and Piece is not, so Top sorts first
    // whatever the clock says (timestamps have second precision; ids are random).
    let dep = id_of(env.json(&sci, &["add", "Dep", "-p", "3"]));
    let top = id_of(env.json(
        &fam,
        &[
            "add",
            "Top",
            "-p",
            "1",
            "--size",
            "s",
            "-b",
            "do the thing",
            "--depends",
            &dep,
        ],
    ));
    let goal = id_of(env.json(&fam, &["add", "Goal", "-p", "0"]));
    let piece = id_of(env.json(&fam, &["add", "Piece", "-p", "1", "--parent", &goal]));

    // locally, while Top is still blocked on Dep: Piece, with its parent resolved
    let v = env.json(&fam, &["next"]);
    assert_eq!(v["next"]["task"]["id"], piece, "{v}");
    assert_eq!(v["next"]["parent"]["id"], goal);
    assert!(
        v["next"].get("warnings").is_none(),
        "warnings live at the top: {v}"
    );

    // once Dep closes, Top is the head across projects, and its dependency is described
    env.json(&sci, &["done", &dep]);
    let v = env.json(nowhere.path(), &["next", "--all-projects"]);
    assert_eq!(v["next"]["task"]["id"], top, "{v}");
    assert_eq!(v["next"]["task"]["body"], "do the thing");
    assert_eq!(v["next"]["depends_on"][0]["id"], dep);
    assert_eq!(v["next"]["depends_on"][0]["status"], "done");
    assert_eq!(v["next"]["spec_path"], serde_json::Value::Null);
    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "next", "--all-projects"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.lines().any(|line| line == "Top")
            && text
                .lines()
                .any(|line| line.starts_with("id:") && line.ends_with(top.as_str()))
            && text.contains("── links")
            && text.contains("depends on"),
        "{text}"
    );
}

#[test]
fn list_warns_about_unreachable_dependencies() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let dep = env.json(&fam, &["add", "F"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&sci, &["add", "S", "--depends", &dep]);
    std::fs::remove_file(fam.join(format!("tasks/{dep}.md"))).unwrap();
    let v = env.json(&sci, &["list"]);
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
    assert!(v["warnings"][0].as_str().unwrap().contains(&dep));
}

#[test]
fn list_defaults_to_open_and_filters() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A", "-p", "3", "--tag", "x"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B", "-p", "0"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = env.json(&dir, &["add", "C", "--status", "idea", "--tag", "x"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["drop", &a, "obsolete"]);
    let v = env.json(&dir, &["list"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [b.as_str(), c.as_str()]);
    let v = env.json(&dir, &["list", "--status", "dropped"]);
    assert_eq!(v["tasks"][0]["id"], a);
    let v = env.json(
        &dir,
        &[
            "list", "--status", "idea", "--status", "dropped", "--tag", "x",
        ],
    );
    assert_eq!(v["tasks"].as_array().unwrap().len(), 2);
    let err = env.usage(&dir, &["list", "--status", "weird"]);
    assert!(err.contains("--status") && err.contains("weird"), "{err}");
    let summary = &v["tasks"][0];
    for key in [
        "id", "title", "status", "priority", "created", "updated", "tags",
    ] {
        assert!(summary.get(key).is_some(), "summary missing {key}");
    }
    assert!(summary.get("body").is_none());
}

#[test]
fn ready_excludes_ideas_doing_and_open_deps() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B", "--depends", &a, "-p", "0"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["add", "I", "--status", "idea", "-p", "0"]);
    let d = env.json(&dir, &["add", "D", "-p", "0"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["start", &d]);
    let v = env.json(&dir, &["ready"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [a.as_str()]);
    env.json(&dir, &["done", &a]);
    let v = env.json(&dir, &["ready"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [b.as_str()]);
    let v = env.json(&dir, &["ready", "-n", "0"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 0);
}

#[test]
fn ready_all_projects_orders_across_projects() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let low = id_of(env.json(&sci, &["add", "Low", "-p", "3"]));
    let high = id_of(env.json(&fam, &["add", "High", "-p", "1", "--size", "s"]));
    let mid = id_of(env.json(&sci, &["add", "Mid", "-p", "1", "--size", "m"]));
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["ready", "--all-projects"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [high.as_str(), mid.as_str(), low.as_str()]);
    let v = env.json(nowhere.path(), &["ready", "--all-projects", "-n", "1"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
}

#[test]
fn ready_never_lists_a_task_with_children_and_summaries_carry_counts() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let leaf = id_of(env.json(&dir, &["add", "Leaf", "--parent", &goal]));
    let ready = env.json(&dir, &["ready"]);
    let ids: Vec<&str> = ready["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [leaf.as_str()]);
    let list = env.json(&dir, &["list"]);
    let goal_row = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == goal)
        .unwrap();
    assert_eq!(goal_row["parent"], serde_json::Value::Null);
    assert_eq!(goal_row["child_count"], 1);
    assert_eq!(goal_row["open_descendant_count"], 1);
    let leaf_row = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == leaf)
        .unwrap();
    assert_eq!(leaf_row["parent"], goal);
    assert_eq!(leaf_row["child_count"], 0);
    env.json(&dir, &["done", &leaf]);
    let ready = env.json(&dir, &["ready"]);
    assert_eq!(
        ready["tasks"].as_array().unwrap().len(),
        0,
        "a parent is never ready"
    );
}

#[test]
fn json_rows_carry_the_goal_flag() {
    fn flag<'a>(rows: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        let rows = rows.as_array().unwrap();
        &rows.iter().find(|row| row["id"] == id).unwrap()["goal"]
    }

    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let other = env.init("aa");
    let pieces: Vec<String> = (1..=7)
        .map(|n| id_of(env.json(&other, &["add", &format!("Piece {n}")])))
        .collect();
    let mut args = vec!["add", "Hub"];
    for piece in &pieces {
        args.extend(["--piece", piece.as_str()]);
    }
    let hub = id_of(env.json(&sci, &args));
    let lane = id_of(env.json(&sci, &["add", "Lane", "--lane"]));
    let leaf = id_of(env.json(&sci, &["add", "Leaf"]));

    for command in ["tree", "list"] {
        let out = env.json(&sci, &[command]);
        let rows = if command == "tree" {
            &out["nodes"]
        } else {
            &out["tasks"]
        };
        assert_eq!(flag(rows, &hub), true, "{command}: {out}");
        assert_eq!(flag(rows, &lane), true, "{command}: {out}");
        assert_eq!(flag(rows, &leaf), false, "{command}: {out}");
    }
    assert_eq!(flag(&env.json(&sci, &["prime"])["ready"], &leaf), false);
    let lanes = env.json(&sci, &["lanes"]);
    assert_eq!(lanes["lanes"][0]["lane"]["goal"], true, "{lanes}");

    env.json(&sci, &["park", &hub, "coordinate the pieces"]);
    let parked = env.json(&sci, &["list", "--parked"]);
    assert_eq!(flag(&parked["tasks"], &hub), true, "{parked}");
}

#[test]
fn next_prefers_the_most_recently_parked_candidate_and_applies_the_eligibility_rules() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let urgent = id_of(env.json(&sci, &["add", "Urgent", "-p", "0", "--size", "xs"]));
    let work = id_of(env.json(&sci, &["add", "Work", "-p", "3"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &work, "continue"])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["next"])["next"]["task"]["id"], work);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let idea = id_of(env.json(&sci, &["add", "Idea", "--status", "idea"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &idea, "write the problem statement"])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["next"])["next"]["task"]["id"], idea);
    env.json(&sci, &["drop", &work, "x"]);
    env.json(&sci, &["drop", &idea, "x"]);
    let blocked = id_of(env.json(&sci, &["add", "Blocked", "-p", "1"]));
    env.json(&sci, &["block", &blocked, "why"]);
    as_agent(&env, &sci, "agent-a")
        .args(["park", &blocked, "x"])
        .assert()
        .success();
    let open_dep = id_of(env.json(&sci, &["add", "OpenDep", "-p", "1"]));
    let held = id_of(env.json(&sci, &["add", "Held", "-p", "1", "--depends", &open_dep]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &held, "x"])
        .assert()
        .success();
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "1"]));
    env.json(&sci, &["add", "Child", "-p", "1", "--parent", &goal]);
    as_agent(&env, &sci, "agent-a")
        .args(["park", &goal, "x"])
        .assert()
        .success();
    let foreign = id_of(env.json(&fam, &["add", "F", "-p", "2"]));
    let unreachable = id_of(env.json(
        &sci,
        &["add", "Unreachable", "-p", "1", "--depends", &foreign],
    ));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &unreachable, "x"])
        .assert()
        .success();
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], urgent, "{next}");
    assert!(
        next["warnings"].to_string().contains("unreachable"),
        "{next}"
    );
    assert_eq!(
        env.json(&sci, &["prime"])["parked"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
}

#[test]
fn ready_omits_a_task_claimed_from_another_root_and_says_why() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2", "--size", "s"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();

    assert_eq!(env.json(&b, &["ready"])["tasks"][0]["id"], id);

    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    for v in [
        env.json(&b, &["ready"]),
        serde_json::from_slice(
            &as_agent(&env, &b, "agent-a")
                .args(["ready"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap(),
    ] {
        assert_eq!(v["tasks"].as_array().unwrap().len(), 0, "{v}");
        assert!(
            v["warnings"].as_array().unwrap().iter().any(|w| {
                let w = w.as_str().unwrap();
                w.contains(&id) && w.contains("agent-a")
            }),
            "a silent omission is worse than an explained one: {v}"
        );
    }
    let v: serde_json::Value = serde_json::from_slice(
        &as_agent(&env, &b, "agent-a")
            .args(["next"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(v["next"], serde_json::Value::Null, "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("agent-a")),
        "{v}"
    );
}

#[test]
fn ready_parallel_filters_and_still_honours_limit() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // C outranks both marked tasks, so it heads the unfiltered ready list. That is what
    // makes the -n 1 assertion below able to catch a truncate-before-filter regression:
    // with the filter in the wrong place, `--parallel -n 1` truncates to [C] and then
    // filters to nothing. Give them distinct priorities — equal priority and size would
    // fall through to `created`, and whenever a marked task happened to sort first the
    // broken order would still pass.
    env.json(&dir, &["add", "C", "-p", "0"]);
    let a = id_of(env.json(&dir, &["add", "A", "-p", "1", "--parallel"]));
    let b = id_of(env.json(&dir, &["add", "B", "-p", "2", "--parallel"]));

    let ids = |v: serde_json::Value| -> Vec<String> {
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(ids(env.json(&dir, &["ready"])).len(), 3);
    assert_eq!(
        ids(env.json(&dir, &["ready", "--parallel"])),
        [a.clone(), b.clone()],
        "marked only, in the usual ready order"
    );
    assert_eq!(
        ids(env.json(&dir, &["ready", "--parallel", "-n", "1"])),
        [a],
        "the limit applies after the filter"
    );

    // A doing task is not ready, so it never joins the marked set.
    env.json(&dir, &["start", &b]);
    assert_eq!(ids(env.json(&dir, &["ready", "--parallel"])).len(), 1);
}

#[test]
fn list_sorts_by_priority_updated_or_created_and_prints_the_date() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A", "-p", "1"]));
    let b = id_of(env.json(&dir, &["add", "B", "-p", "2"]));
    let c = id_of(env.json(&dir, &["add", "C", "-p", "3"]));
    let (a, b, c) = (a.as_str(), b.as_str(), c.as_str());
    // priority order is A B C; updated desc is C A B; created desc is B C A
    stamp(&dir, a, "2026-01-01T00:00:00Z", "2026-02-02T00:00:00Z");
    stamp(&dir, b, "2026-03-03T00:00:00Z", "2026-01-01T00:00:00Z");
    stamp(&dir, c, "2026-02-02T00:00:00Z", "2026-03-03T00:00:00Z");
    let ids = |v: serde_json::Value| -> Vec<String> {
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };

    assert_eq!(ids(env.json(&dir, &["list"])), [a, b, c]);
    assert_eq!(
        ids(env.json(&dir, &["list", "--sort", "priority"])),
        [a, b, c]
    );
    assert_eq!(
        ids(env.json(&dir, &["list", "--sort", "updated"])),
        [c, a, b]
    );
    let v = env.json(&dir, &["list", "--sort", "created"]);
    assert_eq!(v["tasks"][0]["created"], "2026-03-03T00:00:00Z");
    assert_eq!(ids(v), [b, c, a]);
    assert_eq!(ids(env.json(&dir, &["list", "--reverse"])), [c, b, a]);
    assert_eq!(
        ids(env.json(&dir, &["list", "--sort", "created", "--reverse"])),
        [a, c, b]
    );
    let err = env.usage(&dir, &["list", "--sort", "weird"]);
    assert!(err.contains("--sort") && err.contains("weird"), "{err}");

    // pretty rows carry the day of last activity, or of creation when sorting by it
    let pretty = |args: &[&str]| -> String {
        let out = env.cmd(&dir).arg("--pretty").args(args).output().unwrap();
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let text = pretty(&["list"]);
    assert!(text.contains("todo  2026-02-02  A\n"), "{text}");
    let text = pretty(&["list", "--sort", "created"]);
    assert!(text.contains("todo  2026-01-01  A\n"), "{text}");
    let text = pretty(&["ready"]);
    assert!(text.contains("todo  2026-02-02  A\n"), "{text}");
}

#[test]
fn list_limit_truncates_after_sorting_in_every_mode() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A", "-p", "1"]));
    let b = id_of(env.json(&dir, &["add", "B", "-p", "2"]));
    let c = id_of(env.json(&dir, &["add", "C", "-p", "3"]));
    let (a, b, c) = (a.as_str(), b.as_str(), c.as_str());
    // priority order is A B C; updated desc is C A B; reversed priority is C B A
    stamp(&dir, a, "2026-01-01T00:00:00Z", "2026-02-02T00:00:00Z");
    stamp(&dir, b, "2026-03-03T00:00:00Z", "2026-01-01T00:00:00Z");
    stamp(&dir, c, "2026-02-02T00:00:00Z", "2026-03-03T00:00:00Z");
    let ids = |v: serde_json::Value| -> Vec<String> {
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };

    // No limit keeps the whole list; the JSON shape is unchanged.
    assert_eq!(ids(env.json(&dir, &["list"])), [a, b, c]);
    // The limit applies after filtering and sorting, and after --reverse.
    assert_eq!(ids(env.json(&dir, &["list", "-n", "2"])), [a, b]);
    assert_eq!(
        ids(env.json(&dir, &["list", "--limit", "2", "--sort", "updated"])),
        [c, a]
    );
    assert_eq!(ids(env.json(&dir, &["list", "--reverse", "-n", "1"])), [c]);
    // A limit past the end keeps everything; 0 keeps nothing.
    assert_eq!(ids(env.json(&dir, &["list", "-n", "10"])), [a, b, c]);
    assert_eq!(ids(env.json(&dir, &["list", "-n", "0"])).len(), 0);

    // The parked mode keeps its own order (most recent park first) under a limit.
    as_agent(&env, &dir, "agent-a")
        .args(["park", a, "first"])
        .assert()
        .success();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    as_agent(&env, &dir, "agent-a")
        .args(["park", b, "second"])
        .assert()
        .success();
    assert_eq!(ids(env.json(&dir, &["list", "--parked"])), [b, a]);
    assert_eq!(ids(env.json(&dir, &["list", "--parked", "-n", "1"])), [b]);

    // `search` takes every list option, so it takes the limit too.
    assert_eq!(ids(env.json(&dir, &["search", "A", "-n", "1"])), [a]);
}

#[test]
fn list_filters_by_exact_source() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let fam = env.init("fam");

    let one = id_of(env.json(&dir, &["add", "One", "--source", "note:abc", "--tag", "x"]));
    let two = id_of(env.json(&dir, &["add", "Two", "--source", "note:abc"]));
    env.json(&dir, &["add", "Three", "--source", "note:xyz"]);
    env.json(&dir, &["add", "Plain"]);
    let far = id_of(env.json(&fam, &["add", "Far", "--source", "note:abc"]));

    let ids = |v: serde_json::Value| -> Vec<String> {
        let mut ids: Vec<String> = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect();
        ids.sort();
        ids
    };
    let mut want = vec![one.clone(), two.clone()];
    want.sort();
    assert_eq!(ids(env.json(&dir, &["list", "--source", "note:abc"])), want);

    // exact: never a prefix, a substring, or a case-folded match
    for near in ["note:", "abc", "note:ABC", "note:abcd"] {
        let v = env.json(&dir, &["list", "--source", near]);
        assert!(v["tasks"].as_array().unwrap().is_empty(), "{near}: {v}");
    }

    // composes with the other filters, with the statuses, and with the read scopes
    assert_eq!(
        ids(env.json(&dir, &["list", "--source", "note:abc", "--tag", "x"])),
        vec![one.clone()]
    );
    env.json(&dir, &["done", &one, "landed"]);
    assert_eq!(
        ids(env.json(&dir, &["list", "--source", "note:abc"])),
        vec![two.clone()]
    );
    assert_eq!(
        ids(env.json(&dir, &["list", "--source", "note:abc", "--status", "done"])),
        vec![one.clone()]
    );
    assert_eq!(
        ids(env.json(&fam, &["list", "--project", "sci", "--source", "note:abc"])),
        vec![two.clone()]
    );
    let mut across = vec![two.clone(), far.clone()];
    across.sort();
    assert_eq!(
        ids(env.json(&dir, &["list", "--all-projects", "--source", "note:abc"])),
        across
    );

    // the flag completes; nothing in complete.rs mentions it
    let flags = env.complete(&dir, "bash", 2, &["tasks", "list", "--sour"]);
    assert_eq!(flags, ["--source"]);
}

#[test]
fn complexity_is_set_cleared_listed_and_completed() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Rate me", "-p", "2", "--complexity", "mid"]));
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["task"]["complexity"], "mid");
    let v = env.json(&sci, &["list"]);
    assert_eq!(v["tasks"][0]["complexity"], "mid");
    let text = std::fs::read_to_string(sci.join(format!("tasks/{id}.md"))).unwrap();
    assert!(text.contains("\ncomplexity: mid\n"), "{text}");

    let pretty = env.pretty(&sci, &["list"]);
    assert!(pretty.contains(" mid "), "{pretty}");

    env.json(&sci, &["edit", &id, "--complexity", "high"]);
    assert_eq!(env.json(&sci, &["show", &id])["task"]["complexity"], "high");
    env.json(&sci, &["edit", &id, "--no-complexity"]);
    assert!(env.json(&sci, &["show", &id])["task"]["complexity"].is_null());
    let pretty = env.pretty(&sci, &["list"]);
    assert!(
        pretty.lines().next().unwrap().split_whitespace().nth(3) == Some("-"),
        "unassessed shows a dash in the complexity column: {pretty}"
    );

    let err = env.usage(&sci, &["add", "Bad", "--complexity", "medium"]);
    assert!(
        err.contains("--complexity") && err.contains("medium"),
        "{err}"
    );
    let err = env.usage(&sci, &["edit", &id, "--complexity", "5"]);
    assert!(err.contains("--complexity") && err.contains("'5'"), "{err}");
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--complexity", "low", "--no-complexity"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "clap conflict is a usage error");

    let values = env.complete_values(&sci, "bash", 4, &["tasks", "add", "T", "--complexity", ""]);
    assert_eq!(values, vec!["low", "mid", "high"]);
    let values = env.complete_values(&sci, "zsh", 4, &["tasks", "edit", &id, "--complexity", ""]);
    assert!(
        values.iter().any(|value| value.starts_with("high")),
        "{values:?}"
    );
    let values = env.complete_values(&sci, "bash", 3, &["tasks", "ready", "--max-complexity", ""]);
    assert_eq!(values, vec!["low", "mid", "high"]);
    let values = env.complete_values(&sci, "bash", 3, &["tasks", "next", "--max-complexity", ""]);
    assert_eq!(values, vec!["low", "mid", "high"]);
}

#[test]
fn ready_and_next_hide_above_cutoff_and_unassessed_with_counts() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let low = id_of(env.json(&sci, &["add", "Low", "-p", "1", "--complexity", "low"]));
    let mid = id_of(env.json(&sci, &["add", "Mid", "-p", "2", "--complexity", "mid"]));
    let high = id_of(env.json(&sci, &["add", "High", "-p", "0", "--complexity", "high"]));
    let none = id_of(env.json(&sci, &["add", "Unassessed", "-p", "0"]));

    let v = env.json(&sci, &["ready"]);
    assert_eq!(
        v["tasks"].as_array().unwrap().len(),
        4,
        "no cutoff, nothing hidden"
    );
    assert!(v["warnings"].as_array().unwrap().is_empty());

    let v = env.json(&sci, &["ready", "--max-complexity", "mid"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![low.as_str(), mid.as_str()],
        "priority order kept: {v}"
    );
    let warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(
        warnings,
        vec![
            "max-complexity mid: 1 above cutoff hidden",
            "max-complexity mid: 1 unassessed hidden"
        ]
    );

    let v = env.json(&sci, &["ready", "--max-complexity", "low", "-n", "1"]);
    assert_eq!(v["tasks"][0]["id"], low);
    let warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(
        warnings,
        vec![
            "max-complexity low: 2 above cutoff hidden",
            "max-complexity low: 1 unassessed hidden"
        ]
    );

    let v = env.json(&sci, &["next", "--max-complexity", "mid"]);
    assert_eq!(v["next"]["task"]["id"], low, "{v}");

    let v = env.json(&sci, &["ready", "--max-complexity", "high"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 3);
    let warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(warnings, vec!["max-complexity high: 1 unassessed hidden"]);

    // The selection runs before the cutoff, so the cutoff's counts cover only selected
    // tasks (docs/user-guide.md, amending complexity):
    // only Low is size s, and Low is within the cutoff.
    env.json(&sci, &["edit", &low, "--size", "s", "--parallel"]);
    env.json(&sci, &["edit", &mid, "--size", "m"]);
    let v = env.json(&sci, &["ready", "--max-complexity", "mid", "--size", "s"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(v["tasks"][0]["id"], low);
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    let v = env.json(&sci, &["ready", "--max-complexity", "mid", "--parallel"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(v["tasks"][0]["id"], low);
    let v = env.json(
        &sci,
        &[
            "ready",
            "--max-complexity",
            "mid",
            "--parallel",
            "--size",
            "m",
        ],
    );
    assert!(v["tasks"].as_array().unwrap().is_empty());

    // Across projects the counts are one total for the scope, not one line per project.
    let fam = env.init("fam");
    env.json(&fam, &["add", "Fam unassessed", "-p", "2"]);
    env.json(
        &fam,
        &["add", "Fam high", "-p", "2", "--complexity", "high"],
    );
    let v = env.json(
        &sci,
        &["ready", "--all-projects", "--max-complexity", "mid"],
    );
    assert_eq!(v["tasks"].as_array().unwrap().len(), 2, "{v}");
    let warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(
        warnings,
        vec![
            "max-complexity mid: 2 above cutoff hidden",
            "max-complexity mid: 2 unassessed hidden"
        ]
    );
    let v = env.json(&fam, &["next", "--all-projects", "--max-complexity", "mid"]);
    assert_eq!(
        v["next"]["task"]["id"], low,
        "priority order across the scope"
    );

    let err = env.usage(&sci, &["ready", "--max-complexity", "huge"]);
    assert!(
        err.contains("--max-complexity") && err.contains("huge"),
        "{err}"
    );
    let _ = (high, none);
}

#[test]
fn the_cutoff_variable_drives_ready_next_and_prime_and_the_flag_wins() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let low = id_of(env.json(&sci, &["add", "Low", "-p", "2", "--complexity", "low"]));
    let high = id_of(env.json(&sci, &["add", "High", "-p", "0", "--complexity", "high"]));
    let with_env = |args: &[&str], value: &str| -> serde_json::Value {
        let out = env
            .cmd(&sci)
            .env("TASKS_MAX_COMPLEXITY", value)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let v = with_env(&["ready"], "low");
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(v["tasks"][0]["id"], low);
    let v = with_env(&["next"], "low");
    assert_eq!(v["next"]["task"]["id"], low);
    let v = with_env(&["prime"], "low");
    assert_eq!(v["ready"].as_array().unwrap().len(), 1, "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "max-complexity low: 1 above cutoff hidden")
    );
    let v = with_env(&["ready"], "");
    assert_eq!(
        v["tasks"].as_array().unwrap().len(),
        2,
        "empty means no cutoff"
    );

    // The flag wins over the variable.
    let v = with_env(&["ready", "--max-complexity", "high"], "low");
    assert_eq!(v["tasks"].as_array().unwrap().len(), 2);
    // An invalid variable fails even when the flag is given.
    let out = env
        .cmd(&sci)
        .env("TASKS_MAX_COMPLEXITY", "huge")
        .args(["ready", "--max-complexity", "high"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "validation");
    let out = env
        .cmd(&sci)
        .env("TASKS_MAX_COMPLEXITY", "huge")
        .args(["prime"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let _ = high;
}

#[test]
fn next_skips_parked_work_above_the_cutoff_and_falls_through() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let parked = id_of(env.json(
        &sci,
        &["add", "Parked high", "-p", "0", "--complexity", "high"],
    ));
    let low = id_of(env.json(&sci, &["add", "Low", "-p", "2", "--complexity", "low"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &parked, "continue"])
        .assert()
        .success();

    let v = env.json(&sci, &["next"]);
    assert_eq!(
        v["next"]["task"]["id"], parked,
        "parked work waiting on the agent comes first"
    );
    let v = env.json(&sci, &["next", "--max-complexity", "mid"]);
    assert_eq!(v["next"]["task"]["id"], low, "{v}");
    let v = env.json(&sci, &["next", "--max-complexity", "low"]);
    assert_eq!(v["next"]["task"]["id"], low);
    env.json(&sci, &["edit", &low, "--complexity", "high"]);
    let v = env.json(&sci, &["next", "--max-complexity", "low"]);
    assert!(v["next"].is_null(), "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "max-complexity low: 2 above cutoff hidden"),
        "{v}"
    );
}

#[test]
fn list_filters_by_priority_size_complexity_and_process() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(
        &sci,
        &[
            "add",
            "A",
            "-p",
            "0",
            "--size",
            "s",
            "--complexity",
            "low",
            "--process",
            "direct",
        ],
    ));
    let b = id_of(env.json(
        &sci,
        &[
            "add",
            "B",
            "-p",
            "1",
            "--size",
            "m",
            "--complexity",
            "mid",
            "--process",
            "planned",
        ],
    ));
    let c = id_of(env.json(&sci, &["add", "C", "-p", "2"]));

    assert_eq!(
        list_ids(&env.json(&sci, &["list", "-p", "0"])),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "-p", "0", "--priority", "1"])),
        [a.clone(), b.clone()],
        "repeats widen"
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--size", "m"])),
        std::slice::from_ref(&b)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--size", "none"])),
        std::slice::from_ref(&c)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--size", "s", "--size", "none"])),
        [a.clone(), c.clone()]
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--complexity", "mid"])),
        std::slice::from_ref(&b)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--complexity", "none"])),
        std::slice::from_ref(&c)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--process", "direct"])),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--process", "none"])),
        std::slice::from_ref(&c)
    );
    assert!(
        list_ids(&env.json(&sci, &["list", "-p", "0", "--size", "m"])).is_empty(),
        "different flags narrow"
    );
}

#[test]
fn list_complexity_filter_reads_the_escalated_rating() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let mid = id_of(env.json(&sci, &["add", "Mid", "--complexity", "mid"]));
    let bare = id_of(env.json(&sci, &["add", "Bare"]));
    let path = env.claim_store("sci");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!(
            "[escalations.\"{mid}\"]\nlevel = \"high\"\nat = \"2026-09-30T00:00:00Z\"\nsession = \"s:a\"\n\
             [escalations.\"{bare}\"]\nlevel = \"high\"\nat = \"2026-09-30T00:00:00Z\"\nsession = \"s:a\"\n"
        ),
    )
    .unwrap();

    // Equal priorities: list order falls to last activity, then id, so compare as sets.
    let mut high = list_ids(&env.json(&sci, &["list", "--complexity", "high"]));
    high.sort();
    let mut expected = vec![mid.clone(), bare.clone()];
    expected.sort();
    assert_eq!(high, expected);
    assert!(list_ids(&env.json(&sci, &["list", "--complexity", "mid"])).is_empty());
    assert!(
        list_ids(&env.json(&sci, &["list", "--complexity", "none"])).is_empty(),
        "an escalated record is not unassessed"
    );
}

#[test]
fn list_parent_filter_keeps_its_errors() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    assert_eq!(
        env.fail(&sci, &["list", "--parent", "not-an-id"]),
        "invalid_id"
    );
    assert_eq!(
        env.fail(&sci, &["list", "--parent", "sci-abcdef"]),
        "task_not_found"
    );
    assert_eq!(
        env.fail(&sci, &["list", "--parked", "--parent", "sci-abcdef"]),
        "task_not_found"
    );
}

#[test]
fn list_parent_none_routing_scope_and_under_conflict() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let goal = id_of(env.json(&sci, &["add", "Root goal"]));
    let root = id_of(env.json(&sci, &["add", "Root action"]));
    let child = id_of(env.json(&sci, &["add", "Root child", "--parent", &goal]));
    let foreign = id_of(env.json(&fam, &["add", "Root elsewhere"]));
    env.json(&sci, &["group", "set", "both", "sci", "fam"]);

    let mut roots = vec![goal.clone(), root.clone()];
    roots.sort();
    assert_eq!(
        search_ids(&env.json(&sci, &["list", "--parent", "none"])),
        roots
    );
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "Root", "--parent", "none"])),
        roots
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["ready", "--parent", "none"])),
        [root]
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parent", &goal])),
        [child]
    );

    let nowhere = env.home.path();
    let error = error_of(&env, nowhere, &["list", "--parent", "none"]);
    assert_eq!(error["error"]["kind"], "no_project");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(detail.contains("--all-projects") && detail.contains("--project <prefix>"));
    assert_eq!(
        search_ids(&env.json(nowhere, &["list", "--parent", "none", "--project", "sci"])),
        roots
    );
    roots.push(foreign);
    roots.sort();
    assert_eq!(
        search_ids(&env.json(nowhere, &["list", "--parent", "none", "--all-projects"])),
        roots
    );
    assert_eq!(
        search_ids(&env.json(nowhere, &["list", "--parent", "none", "--group", "both"])),
        roots
    );
    assert_eq!(
        search_ids(&env.json(
            nowhere,
            &[
                "search",
                "Root",
                "--parent",
                "none",
                "--projects",
                "sci,fam"
            ]
        )),
        roots
    );
    assert_eq!(env.fail(&sci, &["list", "--parent", "NONE"]), "invalid_id");
    for (cwd, args) in [
        (
            sci.as_path(),
            vec!["list", "--parent", "none", "--under", "zz-abcdef"],
        ),
        (
            nowhere,
            vec![
                "list",
                "--project",
                "sci",
                "--parent",
                "none",
                "--under",
                "zz-abcdef",
            ],
        ),
        (
            nowhere,
            vec![
                "search",
                "Root",
                "--projects",
                "sci,fam",
                "--parent",
                "none",
                "--under",
                "zz-abcdef",
            ],
        ),
    ] {
        let error = error_of(&env, cwd, &args);
        assert_eq!(error["error"]["kind"], "validation");
        assert!(
            error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("--parent none cannot be combined with --under")
        );
    }
}

#[test]
fn list_parent_none_selects_unparented_in_special_modes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    let root = id_of(env.json(&sci, &["add", "Root to park"]));
    let child = id_of(env.json(&sci, &["add", "Child to park", "--parent", &goal]));
    let worktree = sci.to_str().unwrap();
    for id in [root.as_str(), child.as_str(), "sci-ffffff"] {
        write_park(&env, "sci", id, "agent-a", "agent", worktree);
    }
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parked", "--parent", "none"])),
        std::slice::from_ref(&root)
    );

    for id in [&root, &child] {
        env.json(
            &sci,
            &[
                "decision", "open", id, "--kind", "question", "--origin", "workflow", "--text",
                "Proceed?",
            ],
        );
    }
    let pending = env.json(&sci, &["list", "--pending", "--parent", "none"]);
    let items = pending["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{pending}");
    assert_eq!(items[0]["task"]["id"], root);

    let periodic = id_of(env.json(&sci, &["add", "Root recurrence", "--every", "7d"]));
    env.json(
        &sci,
        &[
            "add",
            "Child recurrence",
            "--parent",
            &goal,
            "--every",
            "7d",
        ],
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--periodic", "--parent", "none"])),
        [periodic]
    );

    let deferred = id_of(env.json(&sci, &["add", "Root deferred", "--defer", "30d"]));
    env.json(
        &sci,
        &["add", "Child deferred", "--parent", &goal, "--defer", "30d"],
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--deferred", "--parent", "none"])),
        [deferred]
    );
}

#[test]
fn filtered_read_routes_by_full_id() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let goal = id_of(env.json(&fam, &["add", "Goal"]));
    let leaf = id_of(env.json(&fam, &["add", "Leaf", "--parent", &goal]));
    env.json(&sci, &["add", "Unrelated", "-p", "0"]);
    for cwd in [env.home.path(), sci.as_path()] {
        for command in [vec!["list"], vec!["search", "Leaf"], vec!["ready"]] {
            for flag in ["--parent", "--under"] {
                let mut args = command.clone();
                args.extend([flag, &goal]);
                assert_eq!(list_ids(&env.json(cwd, &args)), std::slice::from_ref(&leaf));
            }
        }
        assert_eq!(
            env.json(cwd, &["next", "--under", &goal])["next"]["task"]["id"],
            leaf
        );
    }
    as_agent(&env, &fam, "agent-a")
        .args(["park", &leaf, "resume"])
        .assert()
        .success();
    for flag in ["--parent", "--under"] {
        let out = env.json(env.home.path(), &["list", "--parked", flag, &goal]);
        assert_eq!(list_ids(&out), std::slice::from_ref(&leaf));
    }
}

#[test]
fn filtered_read_conflicts_and_explicit_scopes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let s = id_of(env.json(&sci, &["add", "S"]));
    let f = id_of(env.json(&fam, &["add", "F"]));
    let leaf = id_of(env.json(&fam, &["add", "Leaf", "--parent", &f]));
    env.json(&sci, &["group", "set", "both", "sci", "fam"]);
    env.json(&sci, &["group", "set", "one", "sci"]);
    for cwd in [env.home.path(), sci.as_path()] {
        for command in [vec!["list"], vec!["search", "Leaf"], vec!["ready"]] {
            let mut args = command;
            args.extend(["--parent", &s, "--under", &f]);
            let out = error_of(&env, cwd, &args);
            assert_eq!(out["error"]["kind"], "validation");
            let detail = out["error"]["detail"].as_str().unwrap();
            for token in ["--parent", "--under", "sci", "fam"] {
                assert!(detail.contains(token), "{out}");
            }
        }
        for scope in [vec!["--all-projects"], vec!["--group", "both"]] {
            let mut args = vec!["list", "--parent", &s, "--under", &f];
            args.extend(scope);
            assert!(list_ids(&env.json(cwd, &args)).is_empty());
        }
        for scope in [
            vec!["--project", "fam"],
            vec!["--group", "both"],
            vec!["--all-projects"],
        ] {
            let mut args = vec!["list", "--parent", &f, "--under", &f];
            args.extend(scope);
            assert_eq!(list_ids(&env.json(cwd, &args)), std::slice::from_ref(&leaf));
        }
        assert_eq!(
            env.fail(cwd, &["list", "--group", "one", "--under", &f]),
            "task_not_found"
        );
        assert_eq!(
            env.fail(cwd, &["list", "--project", "sci", "--parent", &f]),
            "task_not_found"
        );
        assert_eq!(
            env.fail(cwd, &["list", "--project", "zzz", "--parent", &f]),
            "config"
        );
    }
    std::fs::write(sci.join("tasks/.config.toml"), "broken = [").unwrap();
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--project", "fam", "--under", &f])),
        [leaf]
    );
}

#[test]
fn filtered_read_normalizes_ids() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let goal = id_of(env.json(&fam, &["add", "Goal"]));
    let leaf = id_of(env.json(&fam, &["add", "Leaf", "--parent", &goal]));
    alias_registry(&env, "old", "fam");
    let alias = goal.replacen("fam-", "old-", 1);
    let punctuated = format!("{alias}.,");
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parent", &punctuated, "--under", &goal])),
        [leaf]
    );
    let hex = local.split_once('-').unwrap().1;
    assert_eq!(
        env.fail(&sci, &["list", "--parent", hex, "--under", &goal]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["list", "--project", "fam", "--parent", hex]),
        "task_not_found"
    );
    for scope in [vec![], vec!["--project", "fam"], vec!["--all-projects"]] {
        let mut args = vec!["list", "--parent", hex];
        args.extend(scope);
        let out = error_of(&env, env.home.path(), &args);
        assert_eq!(out["error"]["kind"], "invalid_id");
        assert!(out["error"]["detail"].as_str().unwrap().contains("full id"));
    }
    for flag in ["--parent", "--under"] {
        assert_eq!(
            env.fail(&sci, &["list", flag, "zzz-000001"]),
            "unresolvable_id"
        );
        assert_eq!(
            env.fail(env.home.path(), &["list", flag, "fam-000001"]),
            "task_not_found"
        );
        assert_eq!(env.fail(&sci, &["list", flag, "not-an-id"]), "invalid_id");
    }
}

#[test]
fn filtered_read_source_stays_literal() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let goal = id_of(env.json(&fam, &["add", "Goal"]));
    alias_registry(&env, "old", "fam");
    for source in ["sci-000001", "sci-000001.", "old-000001", "zzz-000001"] {
        let one = id_of(env.json(
            &fam,
            &["add", source, "--parent", &goal, "--source", source],
        ));
        let two = id_of(env.json(&sci, &["add", source, "--source", source]));
        assert_eq!(
            list_ids(&env.json(
                env.home.path(),
                &["list", "--under", &goal, "--source", source]
            )),
            std::slice::from_ref(&one)
        );
        let mut got = list_ids(&env.json(
            env.home.path(),
            &["list", "--all-projects", "--source", source],
        ));
        got.sort();
        let mut expected = vec![one, two];
        expected.sort();
        assert_eq!(got, expected);
    }
    for args in [
        vec!["list"],
        vec!["list", "--source", "ops-2fe949", "--status", "todo"],
        vec!["search", "Leaf", "--source", "ops-2fe949"],
        vec!["ready", "--source", "ops-2fe949"],
        vec!["next"],
    ] {
        let out = error_of(&env, env.home.path(), &args);
        assert_eq!(out["error"]["kind"], "no_project");
        assert_eq!(out["error"].as_object().unwrap().len(), 2);
        for hint in ["--all-projects", "--project <prefix>"] {
            assert!(
                out["error"]["detail"].as_str().unwrap().contains(hint),
                "{out}"
            );
        }
    }
}

#[test]
fn filtered_read_lookup_order_and_errors() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let goal = id_of(env.json(&fam, &["add", "Goal"]));
    let config = sci.join("tasks/.config.toml");
    std::fs::write(&config, "broken = [").unwrap();
    let config_prefix = format!("{}:", config.display());
    let registry = env.home.path().join(".config/tasks/projects.toml");
    for corrupt_registry in [false, true] {
        if corrupt_registry {
            std::fs::write(&registry, "broken = [").unwrap();
        }
        for args in [
            vec!["list", "--parent", &goal],
            vec!["list", "--under", &goal],
            vec!["list", "--parent", &goal, "--under", &goal],
        ] {
            let out = error_of(&env, &sci, &args);
            assert_eq!(out["error"]["kind"], "config");
            assert!(
                out["error"]["detail"]
                    .as_str()
                    .unwrap()
                    .starts_with(&config_prefix),
                "{out}"
            );
        }
    }
    let out = error_of(&env, env.home.path(), &["list", "--source", "x"]);
    assert_eq!(out["error"]["kind"], "no_project");
    assert!(
        out["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--all-projects")
    );
}

#[test]
fn filtered_read_keeps_retirement_warning() {
    let mut env = TestEnv::new();
    let fam = env.init("fam");
    let goal = id_of(env.json(&fam, &["add", "Goal"]));
    env.json(&fam, &["drop", &goal, "finished"]);
    env.json(&fam, &["retire", "--reason", "finished"]);
    let out = env.json(env.home.path(), &["list", "--under", &goal]);
    assert!(list_ids(&out).is_empty());
    assert!(
        warnings_of(&out)
            .iter()
            .any(|w| w.contains("fam is retired"))
    );
}

#[test]
fn list_parent_filter_resolves_a_retired_prefix() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    let child = id_of(env.json(&sci, &["add", "Child", "--parent", &goal]));
    alias_registry(&env, "old", "sci");
    let retired = format!("old-{}", &goal["sci-".len()..]);
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parent", &retired])),
        [child]
    );
}

#[test]
fn list_filters_refuse_unknown_values() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let err = env.usage(&sci, &["list", "-p", "5"]);
    assert!(err.contains("--priority") && err.contains("5"), "{err}");
    let err = env.usage(&sci, &["list", "--size", "huge"]);
    assert!(err.contains("--size") && err.contains("huge"), "{err}");
    let err = env.usage(&sci, &["list", "--process", "maybe"]);
    assert!(err.contains("--process") && err.contains("maybe"), "{err}");
}

#[test]
fn ready_takes_the_list_filters() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "1"]));
    let child = id_of(env.json(
        &sci,
        &[
            "add", "Child", "-p", "0", "--size", "s", "--tag", "cli", "--parent", &goal,
        ],
    ));
    let loose = id_of(env.json(&sci, &["add", "Loose", "-p", "2"]));
    let medium = id_of(env.json(&sci, &["add", "Medium", "-p", "3", "--size", "m"]));

    let ids = |args: &[&str]| list_ids(&env.json(&sci, args));
    assert_eq!(ids(&["ready", "-p", "0"]), std::slice::from_ref(&child));
    assert_eq!(
        ids(&["ready", "--tag", "cli"]),
        std::slice::from_ref(&child)
    );
    assert_eq!(
        ids(&["ready", "--parent", &goal]),
        std::slice::from_ref(&child)
    );
    assert_eq!(
        ids(&["ready", "--size", "s", "--size", "none"]),
        [child.clone(), loose.clone()]
    );
    assert_eq!(
        ids(&["ready", "--size", "m"]),
        [medium],
        "one value, as before"
    );
    assert_eq!(
        env.fail(&sci, &["ready", "--parent", "not-an-id"]),
        "invalid_id"
    );
    assert_eq!(
        env.fail(&sci, &["ready", "--parent", "sci-abcdef"]),
        "task_not_found"
    );
}

#[test]
fn ready_warns_only_about_selected_tasks() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let small = id_of(env.json(&sci, &["add", "Small", "--size", "s"]));
    let claimed = id_of(env.json(&sci, &["add", "Claimed", "--size", "m"]));
    write_claim(&env, "sci", &claimed, "other-session", true);

    let v = env.json(&sci, &["ready"]);
    assert!(v["warnings"].to_string().contains(&claimed), "{v}");
    let v = env.json(&sci, &["ready", "--size", "s"]);
    assert_eq!(list_ids(&v), [small]);
    assert!(
        !v["warnings"].to_string().contains(&claimed),
        "a claimed task outside the selection is not reported: {v}"
    );
}

#[test]
fn ready_selection_and_cutoff_intersect() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let mid = id_of(env.json(&sci, &["add", "Mid", "--complexity", "mid"]));
    env.json(&sci, &["add", "High", "--complexity", "high"]);
    env.json(&sci, &["add", "Unassessed"]);

    let v = env.json(
        &sci,
        &["ready", "--complexity", "mid", "--max-complexity", "mid"],
    );
    assert_eq!(list_ids(&v), [mid]);
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");

    let v = env.json(
        &sci,
        &["ready", "--complexity", "high", "--max-complexity", "mid"],
    );
    assert!(list_ids(&v).is_empty());
    let warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert_eq!(warnings, vec!["max-complexity mid: 1 above cutoff hidden"]);
}

/// Two projects, `alpha` registered after `beta`; five `cli` tasks whose priorities fix
/// one global order a0 (P0), b1 (P1), a2 (P2), b3 (P3), a4 (P4), plus one untagged task.
struct ByProjectFixture {
    env: TestEnv,
    alpha: std::path::PathBuf,
    beta: std::path::PathBuf,
    nowhere: tempfile::TempDir,
    a0: String,
    b1: String,
    a2: String,
    b3: String,
    a4: String,
}

impl ByProjectFixture {
    fn new() -> Self {
        let mut env = TestEnv::new();
        let beta = env.init("beta");
        let alpha = env.init("alpha");
        let add = |env: &TestEnv, dir: &std::path::Path, title: &str, p: &str| {
            id_of(env.json(dir, &["add", title, "-p", p, "--tag", "cli"]))
        };
        let a0 = add(&env, &alpha, "Alpha match zero", "0");
        let b1 = add(&env, &beta, "Beta match one", "1");
        let a2 = add(&env, &alpha, "Alpha match two", "2");
        let b3 = add(&env, &beta, "Beta match three", "3");
        let a4 = add(&env, &alpha, "Alpha match four", "4");
        env.json(&alpha, &["add", "Untagged", "-p", "0"]);
        Self {
            env,
            alpha,
            beta,
            nowhere: tempfile::tempdir().unwrap(),
            a0,
            b1,
            a2,
            b3,
            a4,
        }
    }

    fn ids(&self) -> Vec<&str> {
        vec![&self.a0, &self.b1, &self.a2, &self.b3, &self.a4]
    }

    fn layout(&self, args: &[&str]) -> Vec<String> {
        let text = self.env.pretty(self.nowhere.path(), args);
        by_project_layout(&text, &self.ids())
    }
}

#[test]
fn list_and_search_by_project_conflicts_and_json_refusal() {
    let f = ByProjectFixture::new();
    let nowhere = f.nowhere.path();
    f.env
        .usage(nowhere, &["--pretty", "list", "--pending", "--by-project"]);
    f.env.usage(
        nowhere,
        &["--pretty", "search", "q", "--pending", "--by-project"],
    );

    let detail = "--by-project requires --pretty (or TASKS_FORMAT=pretty); JSON output stays flat";
    let outside = tempfile::tempdir().unwrap();
    let refusals: [(&[&str], Option<&str>); 6] = [
        (&["list", "--by-project"], None),
        (&["search", "q", "--by-project"], None),
        (&["--json", "list", "--by-project"], None),
        (&["--json", "search", "q", "--by-project"], None),
        (&["list", "--by-project"], Some("json")),
        (&["search", "q", "--by-project"], Some("json")),
    ];
    for (args, format) in refusals {
        let mut cmd = f.env.cmd(outside.path());
        if let Some(format) = format {
            cmd.env("TASKS_FORMAT", format);
        }
        let out = cmd.args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?} {format:?}");
        assert!(
            out.stdout.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert_eq!(err_kind(&out), "requires_pretty", "{args:?}");
        assert_eq!(err_detail(&out), detail, "{args:?}");
    }

    let out = f
        .env
        .cmd(nowhere)
        .env("TASKS_FORMAT", "pretty")
        .args(["list", "--tag", "cli", "--all-projects", "--by-project"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        by_project_layout(&text, &f.ids()),
        strings(&["alpha", &f.a0, &f.a2, &f.a4, "", "beta", &f.b1, &f.b3]),
        "{text}"
    );
}

#[test]
fn list_and_search_by_project_orders_sections_az_limits_globally_and_keeps_az_on_reverse() {
    let f = ByProjectFixture::new();
    let grouped = strings(&["alpha", &f.a0, &f.a2, &f.a4, "", "beta", &f.b1, &f.b3]);
    let list = ["list", "--tag", "cli", "--all-projects", "--by-project"];
    assert_eq!(f.layout(&list), grouped);
    // The flat listing keeps its global order.
    assert_eq!(
        f.layout(&["list", "--tag", "cli", "--all-projects"]),
        strings(&[&f.a0, &f.b1, &f.a2, &f.b3, &f.a4])
    );
    // -n cuts the global order before grouping.
    let mut limited = list.to_vec();
    limited.extend(["-n", "3"]);
    assert_eq!(
        f.layout(&limited),
        strings(&["alpha", &f.a0, &f.a2, "", "beta", &f.b1])
    );
    // --reverse reverses rows inside each section, never the sections.
    let mut reversed = list.to_vec();
    reversed.push("--reverse");
    assert_eq!(
        f.layout(&reversed),
        strings(&["alpha", &f.a4, &f.a2, &f.a0, "", "beta", &f.b3, &f.b1])
    );
    // search shares the switch; --projects order does not change section order.
    assert_eq!(
        f.layout(&["search", "match", "--all-projects", "--by-project"]),
        grouped
    );
    assert_eq!(
        f.layout(&[
            "search",
            "match",
            "--projects",
            "beta,alpha",
            "--by-project"
        ]),
        grouped
    );
    f.env
        .json(&f.beta, &["group", "set", "both", "beta", "alpha"]);
    assert_eq!(
        f.layout(&["list", "--tag", "cli", "--group", "both", "--by-project"]),
        grouped
    );
    // One project in scope still names its section.
    let single = f
        .env
        .pretty(&f.alpha, &["list", "--tag", "cli", "--by-project"]);
    assert_eq!(
        by_project_layout(&single, &f.ids()),
        strings(&["alpha", &f.a0, &f.a2, &f.a4])
    );

    // Headers repeat in each section.
    let mut headed = list.to_vec();
    headed.push("--headers");
    let layout = f.layout(&headed);
    assert_eq!(layout.len(), 10, "{layout:?}");
    assert_eq!(layout[0], "alpha");
    assert!(layout[1].starts_with("id"), "{layout:?}");
    assert_eq!(layout[5], "");
    assert_eq!(layout[6], "beta");
    assert!(layout[7].starts_with("id"), "{layout:?}");
    let mut unheaded = list.to_vec();
    unheaded.push("--no-headers");
    assert_eq!(f.layout(&unheaded), grouped);
    let out = f
        .env
        .cmd(f.nowhere.path())
        .env("TASKS_HEADERS", "true")
        .args(["--pretty"])
        .args(list)
        .output()
        .unwrap();
    assert_eq!(
        by_project_layout(&String::from_utf8_lossy(&out.stdout), &f.ids()),
        layout
    );

    // Fixed columns line up across sections: a doing row in alpha widens the status
    // column, and alpha's ids are already one cell wider than beta's, so widths sized per
    // section would start alpha's titles two cells right of beta's.
    f.env.json(&f.alpha, &["start", &f.a2]);
    let text = f.env.pretty(f.nowhere.path(), &list);
    let title_starts: Vec<usize> = text
        .lines()
        .filter(|line| line.contains(" match "))
        .map(|line| line.find("Alpha").or_else(|| line.find("Beta")).unwrap())
        .collect();
    assert_eq!(title_starts.len(), 5, "{text}");
    assert!(
        title_starts.windows(2).all(|pair| pair[0] == pair[1]),
        "titles misaligned across sections:\n{text}"
    );

    // --actions blocks follow the sections, in displayed order.
    let mut acting = list.to_vec();
    acting.push("--actions");
    let text = f.env.pretty(f.nowhere.path(), &acting);
    let blocks: Vec<&str> = text
        .lines()
        .filter(|line| f.ids().contains(&line.trim()))
        .map(str::trim)
        .collect();
    assert_eq!(
        blocks,
        vec![f.a0.as_str(), &f.a2, &f.a4, &f.b1, &f.b3],
        "{text}"
    );
}

#[test]
fn list_by_project_groups_periodic_and_deferred_and_keeps_warnings() {
    let mut env = TestEnv::new();
    let beta = env.init("beta");
    let alpha = env.init("alpha");
    let nowhere = tempfile::tempdir().unwrap();
    let ap = id_of(env.json(&alpha, &["add", "Alpha cadence", "--every", "7d"]));
    let bp = id_of(env.json(&beta, &["add", "Beta cadence", "--every", "7d"]));
    let ad = id_of(env.json(&alpha, &["add", "Alpha later", "--defer", "20d"]));
    let bd = id_of(env.json(&beta, &["add", "Beta later", "--defer", "10d"]));
    let ids = [ap.as_str(), &bp, &ad, &bd];
    let periodic = env.pretty(
        nowhere.path(),
        &["list", "--periodic", "--all-projects", "--by-project"],
    );
    assert_eq!(
        by_project_layout(&periodic, &ids),
        strings(&["alpha", &ap, "", "beta", &bp]),
        "{periodic}"
    );
    let deferred = env.pretty(
        nowhere.path(),
        &["list", "--deferred", "--all-projects", "--by-project"],
    );
    assert_eq!(
        by_project_layout(&deferred, &ids),
        strings(&["alpha", &ad, "", "beta", &bd]),
        "{deferred}"
    );
    // -n applies in the deferred order (soonest first) before grouping.
    let first = env.pretty(
        nowhere.path(),
        &[
            "list",
            "--deferred",
            "--all-projects",
            "--by-project",
            "-n",
            "1",
        ],
    );
    assert_eq!(
        by_project_layout(&first, &ids),
        strings(&["beta", &bd]),
        "{first}"
    );

    // Warnings are those of the flat listing.
    std::fs::remove_file(alpha.join(format!("tasks/{ad}.md"))).unwrap_or(());
    env.json(&beta, &["dep", &bd, "--on", &bp]);
    std::fs::remove_file(beta.join(format!("tasks/{bp}.md"))).unwrap();
    let stderr = |args: &[&str]| {
        let out = env.cmd(nowhere.path()).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stderr).into_owned()
    };
    let flat = stderr(&["--pretty", "list", "--all-projects"]);
    assert!(flat.contains("unreachable"), "{flat}");
    assert_eq!(
        stderr(&["--pretty", "list", "--all-projects", "--by-project"]),
        flat
    );
}

#[test]
fn list_display_flags_emit_empty_output_on_zero_matches() {
    let f = ByProjectFixture::new();
    for extra in [&[][..], &["--headers"][..]] {
        for base in [
            &["list", "--tag", "absent", "--all-projects", "--by-project"][..],
            &[
                "search",
                "nothing-like-this",
                "--all-projects",
                "--by-project",
            ][..],
            &["list", "--parked", "--all-projects", "--by-project"][..],
        ] {
            let mut args = base.to_vec();
            args.extend_from_slice(extra);
            let mut flat = args.clone();
            flat.retain(|arg| *arg != "--by-project");
            // Nothing but the final newline the flat listing prints: no section heading,
            // no column header.
            assert_eq!(f.env.pretty(f.nowhere.path(), &flat), "\n", "{flat:?}");
            assert_eq!(f.env.pretty(f.nowhere.path(), &args), "\n", "{args:?}");
        }
    }
}

#[test]
fn list_and_parked_json_unchanged() {
    let f = ByProjectFixture::new();
    let nowhere = f.nowhere.path();
    let list = f
        .env
        .json(nowhere, &["list", "--tag", "cli", "--all-projects"]);
    let keys: Vec<&str> = list
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["tasks", "warnings"], "{list}");
    let order: Vec<&str> = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(order, f.ids(), "JSON keeps the global order");
    let search = f.env.json(nowhere, &["search", "match", "--all-projects"]);
    assert_eq!(search["tasks"], list["tasks"]);
    f.env.json(&f.alpha, &["start", &f.a0]);
    f.env.json(&f.alpha, &["park", &f.a0, "resume"]);
    let parked = f.env.json(nowhere, &["list", "--parked", "--all-projects"]);
    let keys: Vec<&str> = parked
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, vec!["tasks", "warnings"], "{parked}");
    assert_eq!(parked["tasks"][0]["id"], f.a0.as_str());
}
