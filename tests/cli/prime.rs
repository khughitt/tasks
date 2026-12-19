//! End-to-end CLI tests for `prime`, `--summary`, roadmap, closeout, and warnings.

use crate::cli_env::{declare_needs, hold_vocab, overview_value, two_roots, write_detailed_claim};
use crate::common;
use crate::common::{
    TestEnv, as_agent, editor_script, err_detail, err_kind, git, id_of, shim_env, warnings_of,
    write_claim, write_claim_in_view, write_doc, write_park,
};

/// Full `prime` rows as `prime --summary` prints them: without the activity score.
fn without_activity(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .filter(|(key, _)| *key != "activity")
            .map(|(key, inner)| (key.clone(), without_activity(inner)))
            .collect::<serde_json::Map<_, _>>()
            .into(),
        serde_json::Value::Array(items) => items.iter().map(without_activity).collect(),
        other => other.clone(),
    }
}

#[test]
fn prime_summary_empty_project() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let out = env
        .cmd(&dir)
        .args(["--json", "prime", "--summary"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.len() <= 12_288);
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["summary"]["byte_limit"], 12_288);
    assert_eq!(summary["summary"]["complete"], true);
    for section in [
        "parked", "doing", "ready", "closeout", "lanes", "roadmap", "recent",
    ] {
        assert_eq!(summary[section], serde_json::json!([]));
        let meta = &summary["summary"]["sections"][section];
        assert_eq!(meta["total"], 0);
        assert_eq!(meta["shown"], 0);
        assert_eq!(meta["omitted"], 0);
        assert!(meta.get("first_omitted").is_none());
    }
    assert_eq!(
        summary["summary"]["sections"]["roadmap"]["descendants_omitted"],
        0
    );
    let full = env.json(&dir, &["prime"]);
    assert!(full.get("summary").is_none());
    for key in ["counts", "periodic", "deferred", "projects", "warnings"] {
        assert_eq!(summary[key], full[key]);
    }
}

#[test]
fn prime_summary_caps_and_recovery() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for _ in 0..80 {
        env.json(&dir, &["add", "Work"]);
    }
    let full = env.json(&dir, &["prime"]);
    let out = env
        .cmd(&dir)
        .args(["--json", "prime", "--summary"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.len() <= 12_288);
    let summary: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(summary["summary"]["complete"], false);
    for name in ["ready", "roadmap"] {
        assert_eq!(
            summary[name].as_array().unwrap().as_slice(),
            &without_activity(&full[name]).as_array().unwrap()[..5]
        );
        let meta = &summary["summary"]["sections"][name];
        assert_eq!(meta["total"], 80);
        assert_eq!(meta["shown"], 5);
        assert_eq!(meta["omitted"], 75);
        assert_eq!(meta["first_omitted"], full[name][5]["id"]);
    }
    let args: Vec<&str> = summary["summary"]["full"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    let mut recovery = env.raw(&dir);
    assert_eq!(
        std::fs::canonicalize(recovery.get_program()).unwrap(),
        std::path::Path::new(args[0])
    );
    let replay = recovery.args(&args[1..]).output().unwrap();
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&replay.stdout).unwrap(),
        full
    );
}

#[test]
fn prime_summary_format_and_errors() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let pretty = env
        .cmd(&dir)
        .args(["--pretty", "prime", "--summary"])
        .output()
        .unwrap();
    assert_eq!(pretty.status.code(), Some(1));
    assert!(pretty.stdout.is_empty());
    assert_eq!(err_kind(&pretty), "summary_requires_json");
    assert_eq!(
        err_detail(&pretty),
        "prime --summary requires JSON; use tasks --json prime --summary"
    );
    let env_pretty = env
        .cmd(&dir)
        .env("TASKS_FORMAT", "pretty")
        .args(["prime", "--summary"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&env_pretty), "summary_requires_json");
    env.cmd(&dir)
        .env("TASKS_FORMAT", "pretty")
        .args(["--json", "prime", "--summary"])
        .assert()
        .success();
    let invalid = env
        .cmd(&dir)
        .env("TASKS_FORMAT", "invalid")
        .args(["prime", "--summary"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&invalid), "config");
    let unknown = env
        .cmd(&dir)
        .args(["prime", "--summary", "--group", "unknown"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&unknown), "unknown_group");
    for _ in 0..6 {
        env.json(&dir, &["add", "Normal"]);
    }
    std::fs::write(dir.join("tasks/sci-ffffff.md"), "broken record").unwrap();
    let malformed = env.cmd(&dir).args(["prime", "--summary"]).output().unwrap();
    assert_eq!(err_kind(&malformed), "parse");
    assert!(malformed.stdout.is_empty());
}

#[test]
fn prime_summary_scopes_and_recovery() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let fam = env.init("fam");
    env.json(&dir, &["add", "S"]);
    env.json(&fam, &["add", "F"]);
    let config = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[needs.quiet]\nmeaning = \"Idle host\"\n[needs.gpu]\nmeaning = \"GPU\"\n");
    std::fs::write(config, text).unwrap();
    env.json(&dir, &["group", "set", "batch", "sci", "fam"]);
    let caller = tempfile::tempdir().unwrap();
    let alias = caller.path().join("alias root");
    symlink(&dir, &alias).unwrap();
    let fake_bin = caller.path().join("bin");
    std::fs::create_dir(&fake_bin).unwrap();
    let fake = fake_bin.join("tasks");
    std::fs::write(&fake, "#!/bin/sh\nexit 99\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(fake_bin).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    for scope in [
        vec![],
        vec!["--project", "sci"],
        vec!["--group", "batch"],
        vec!["--all-projects"],
    ] {
        let mut args = vec![
            "--json",
            "-C",
            "alias root",
            "prime",
            "--summary",
            "--closed",
            "--without",
            "quiet",
            "--without",
            "gpu",
        ];
        args.extend(scope.iter().copied());
        let out = env
            .cmd(caller.path())
            .env("PATH", &path)
            .args(&args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.len() <= 12_288);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let full: Vec<&str> = v["summary"]["full"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        assert_eq!(full[3], alias.to_str().unwrap());
        assert!(!full.contains(&"--summary"));
        assert_eq!(&full[5..5 + scope.len()], scope.as_slice());
        assert_eq!(
            &full[full.len() - 5..],
            ["--closed", "--without", "quiet", "--without", "gpu"]
        );
        let mut replay = env.raw(caller.path());
        assert_eq!(
            std::fs::canonicalize(replay.get_program()).unwrap(),
            std::path::Path::new(full[0])
        );
        let replay = replay.env("PATH", &path).args(&full[1..]).output().unwrap();
        assert!(
            replay.status.success(),
            "{}",
            String::from_utf8_lossy(&replay.stderr)
        );
        let raw: serde_json::Value = serde_json::from_slice(&replay.stdout).unwrap();
        assert!(raw.get("summary").is_none());
        for key in ["prefix", "group", "projects", "counts", "warnings", "ready"] {
            assert_eq!(v[key], without_activity(&raw[key]));
        }
    }
    std::fs::remove_file(dir.join("tasks/.config.toml")).unwrap();
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    let empty = env.json(caller.path(), &["prime", "--summary", "--group", "batch"]);
    assert_eq!(empty["prefix"], serde_json::Value::Null);
    assert_eq!(empty["projects"], serde_json::json!([]));
    assert_eq!(empty["summary"]["complete"], true);
    assert!(!empty["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn prime_summary_large_roadmap() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for _ in 0..10 {
        let goal = id_of(env.json(&dir, &["add", "Goal"]));
        for _ in 0..20 {
            env.json(&dir, &["add", "Leaf", "--parent", &goal]);
        }
    }
    let full = env.json(&dir, &["prime"]);
    let v = env.json(&dir, &["prime", "--summary"]);
    assert_eq!(v["summary"]["sections"]["roadmap"]["total"], 10);
    assert_eq!(
        v["summary"]["sections"]["roadmap"]["descendants_omitted"],
        200
    );
    let roots = v["roadmap"].as_array().unwrap();
    assert!(roots.len() <= 5);
    for (at, root) in roots.iter().enumerate() {
        let mut expected = without_activity(&full["roadmap"][at]);
        expected.as_object_mut().unwrap().remove("children");
        assert_eq!(*root, expected);
        assert_eq!(root["child_count"], 20);
        assert_eq!(root["open_descendant_count"], 20);
    }
    assert_eq!(
        v["ready"].as_array().unwrap().as_slice(),
        &without_activity(&full["ready"]).as_array().unwrap()[..5]
    );
}

#[test]
fn prime_summary_overflow_and_compatibility() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "Work"]);
    assert_eq!(
        env.json(&dir, &["prime"]),
        env.json(&dir, &["prime", "--closed"])
    );
    let mut registry = format!("[projects]\nsci = {:?}\n", dir.to_str().unwrap());
    let missing = dir.join("missing").join("segment/".repeat(450));
    for n in 0..4 {
        registry.push_str(&format!("absent{n} = {:?}\n", missing.to_str().unwrap()));
    }
    std::fs::write(
        env.home.path().join(".config/tasks/projects.toml"),
        registry,
    )
    .unwrap();
    let full = env.json(&dir, &["prime", "--all-projects"]);
    assert!(full["warnings"].as_array().unwrap().len() >= 4);
    let out = env
        .cmd(&dir)
        .args(["prime", "--summary", "--all-projects"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(err_kind(&out), "summary_too_large");
    assert!(out.stderr.len() < 512);
    assert!(!err_detail(&out).contains("segment"));
}

#[test]
fn prime_summary_claims_and_parks() {
    let mut env = TestEnv::new();
    let (side, main) = two_roots(&mut env);
    let elsewhere = id_of(env.json(&side, &["add", "Elsewhere", "-p", "0"]));
    as_agent(&env, &side, "worker")
        .args(["start", &elsewhere])
        .assert()
        .success();
    let copied = id_of(env.json(&side, &["add", "Stale copy", "-p", "1"]));
    std::fs::copy(
        side.join(format!("tasks/{copied}.md")),
        main.join(format!("tasks/{copied}.md")),
    )
    .unwrap();
    as_agent(&env, &side, "worker")
        .args(["start", &copied])
        .assert()
        .success();
    for _ in 0..5 {
        let id = id_of(env.json(&main, &["add", "Unverifiable"]));
        write_claim_in_view(&env, "sci", &id, "unverified", "pidns:[0]");
    }
    let stale = id_of(env.json(&main, &["add", "Stale claim"]));
    write_claim(&env, "sci", &stale, "stale", false);
    for _ in 0..4 {
        let id = id_of(env.json(&main, &["add", "Resume"]));
        write_park(
            &env,
            "sci",
            &id,
            "parked-worker",
            "agent",
            main.to_str().unwrap(),
        );
    }
    write_park(
        &env,
        "sci",
        "bad-park",
        "parked-worker",
        "agent",
        "/unavailable",
    );
    let full = env.json(&main, &["prime"]);
    let v = env.json(&main, &["prime", "--summary"]);
    assert_eq!(v["summary"]["sections"]["doing"]["total"], 7);
    assert_eq!(v["summary"]["sections"]["doing"]["shown"], 5);
    assert_eq!(v["summary"]["sections"]["parked"]["total"], 5);
    assert_eq!(v["summary"]["sections"]["parked"]["shown"], 3);
    for name in ["doing", "parked"] {
        let shown = v[name].as_array().unwrap().len();
        assert_eq!(
            v[name].as_array().unwrap().as_slice(),
            &without_activity(&full[name]).as_array().unwrap()[..shown]
        );
        assert_eq!(
            v["summary"]["sections"][name]["first_omitted"],
            full[name][shown]["id"]
        );
    }
    assert_eq!(v["doing"][0]["id"], elsewhere);
    assert_eq!(v["doing"][0]["claim"]["worktree"], side.to_str().unwrap());
    assert!(
        v["doing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["claim"].get("unverified").is_some())
    );
    assert_eq!(v["parked"][0]["id"], "bad-park");
    assert!(v["parked"][0].get("status").is_none());
    assert_eq!(v["warnings"], full["warnings"]);
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("stale claim"))
    );
}

#[test]
fn prime_summary_warnings_and_closeout() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for _ in 0..4 {
        let goal = id_of(env.json(&dir, &["add", "Close goal"]));
        let child = id_of(env.json(&dir, &["add", "Finish child", "--parent", &goal]));
        env.json(&dir, &["done", &child]);
    }
    let full = env.json(&dir, &["prime"]);
    let v = env.json(&dir, &["prime", "--summary"]);
    assert_eq!(v["summary"]["sections"]["closeout"]["total"], 4);
    assert_eq!(v["summary"]["sections"]["closeout"]["shown"], 3);
    assert_eq!(v["summary"]["sections"]["closeout"]["omitted"], 1);
    assert_eq!(
        v["summary"]["sections"]["closeout"]["first_omitted"],
        full["closeout"][3]["id"]
    );
    let args: Vec<&str> = v["summary"]["full"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    let mut replay = env.raw(&dir);
    assert_eq!(
        std::fs::canonicalize(replay.get_program()).unwrap(),
        std::path::Path::new(args[0])
    );
    let replay = replay.args(&args[1..]).output().unwrap();
    assert!(replay.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&replay.stdout).unwrap()["closeout"],
        full["closeout"]
    );
}

#[test]
fn prime_summary_lane_states_and_selection() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    declare_needs(&dir, &[("quiet", "Idle host", true)]);
    let first = id_of(env.json(&dir, &["add", "First", "--lane", "-p", "0"]));
    let second = id_of(env.json(&dir, &["add", "Second", "--lane", "-p", "1"]));
    for parent in [&first, &second] {
        env.json(
            &dir,
            &[
                "add",
                "Exclusive",
                "--parent",
                parent,
                "--need",
                "quiet",
                "--complexity",
                "low",
            ],
        );
    }
    let waiting = id_of(env.json(&dir, &["add", "Waiting", "--lane", "-p", "2"]));
    let blocked = id_of(env.json(&dir, &["add", "Blocked", "--parent", &waiting]));
    env.json(&dir, &["block", &blocked, "Dependency"]);
    let paused = id_of(env.json(&dir, &["add", "Paused", "--lane", "-p", "3"]));
    env.json(
        &dir,
        &[
            "add",
            "Paused child",
            "--parent",
            &paused,
            "--complexity",
            "low",
        ],
    );
    env.json(&dir, &["block", &paused, "Paused"]);
    env.json(&dir, &["add", "Empty", "--lane", "-p", "4"]);
    for _ in 0..2 {
        let lane = id_of(env.json(&dir, &["add", "Other lane", "--lane", "-p", "4"]));
        env.json(
            &dir,
            &[
                "add",
                "High work",
                "--parent",
                &lane,
                "--complexity",
                "high",
            ],
        );
    }
    let future = id_of(env.json(
        &dir,
        &[
            "add",
            "Future",
            "--defer",
            "2099-01-01",
            "--complexity",
            "low",
        ],
    ));
    let due = id_of(env.json(
        &dir,
        &["add", "Recurring", "--every", "7d", "--complexity", "low"],
    ));
    let read = |summary: bool, setting: Option<(&str, &str)>| {
        let mut cmd = env.cmd(&dir);
        cmd.arg("prime");
        if summary {
            cmd.arg("--summary");
        }
        if let Some((key, value)) = setting {
            cmd.env(key, value);
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        if summary {
            assert!(out.stdout.len() <= 12_288);
        }
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let initial = read(false, None);
    let states: std::collections::HashSet<&str> = initial["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["state"].as_str().unwrap())
        .collect();
    assert_eq!(
        states,
        ["ready", "held", "waiting", "paused", "empty"].into()
    );
    for setting in [
        None,
        Some(("TASKS_MAX_COMPLEXITY", "low")),
        Some(("TASKS_WITHOUT", "quiet")),
    ] {
        let full = read(false, setting);
        let v = read(true, setting);
        assert_eq!(v["summary"]["sections"]["lanes"]["total"], 7);
        for name in ["ready", "lanes", "closeout"] {
            let count = v[name].as_array().unwrap().len();
            assert_eq!(
                v[name].as_array().unwrap().as_slice(),
                &without_activity(&full[name]).as_array().unwrap()[..count]
            );
        }
        assert!(
            full["ready"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["id"] == due)
        );
        assert!(
            !full["ready"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["id"] == future)
        );
        assert_eq!(v["warnings"], full["warnings"]);
    }
    let halt = id_of(env.json(&dir, &["add", "Halt", "--tag", "halt", "-p", "0"]));
    let full = read(false, None);
    let v = read(true, None);
    assert_eq!(v["halts"], full["halts"]);
    assert_eq!(v["halts"][0]["id"], halt);
    assert_eq!(v["warnings"], full["warnings"]);
}

#[test]
fn prime_all_projects_reports_scope_and_per_project_uncommitted_files() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    git(&fam, &["init", "-q"]);
    let s = id_of(env.json(&sci, &["add", "S"]));
    let f = id_of(env.json(&fam, &["add", "F"]));
    env.json(&sci, &["start", &s]);

    let local = env.json(&sci, &["prime"]);
    assert_eq!(local["prefix"], "sci");
    assert_eq!(local["projects"], serde_json::json!(["sci"]));

    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["prime", "--all-projects"]);
    assert_eq!(v["prefix"], serde_json::Value::Null);
    assert_eq!(v["projects"], serde_json::json!(["fam", "sci"]));
    assert_eq!(v["counts"]["todo"], 1);
    assert_eq!(v["counts"]["doing"], 1);
    assert_eq!(v["ready"][0]["id"], f);
    assert_eq!(v["doing"][0]["id"], s);
    assert_eq!(v["roadmap"].as_array().unwrap().len(), 2);
    assert_eq!(
        v["warnings"],
        serde_json::json!([format!(
            "fam: uncommitted task files: tasks/.config.toml, tasks/{f}.md"
        )])
    );
    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "prime", "--all-projects"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("projects fam, sci\n"), "{text}");
}

#[test]
fn prime_reports_counts_ready_and_doing() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["add", "B"]);
    env.json(&dir, &["start", &a]);
    let v = env.json(&dir, &["prime"]);
    assert_eq!(v["prefix"], "sci");
    assert_eq!(v["counts"]["todo"], 1);
    assert_eq!(v["counts"]["doing"], 1);
    assert_eq!(v["counts"]["done"], 0);
    assert_eq!(v["ready"].as_array().unwrap().len(), 1);
    assert_eq!(v["doing"][0]["id"], a);
    assert_eq!(v["doing"][0]["owner"], "tester");
    let out = env.cmd(&dir).args(["--pretty", "prime"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("sci") && text.contains(&a), "{text}");
}

#[test]
fn prime_shows_roadmap_and_closeout() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // goal gets an explicit priority so it sorts before loner deterministically: both are
    // otherwise tied on priority/size/created (same second) and the id tie-break is random hex.
    let goal = id_of(env.json(&dir, &["add", "Goal", "-p", "1"]));
    let leaf = id_of(env.json(&dir, &["add", "Leaf", "--parent", &goal]));
    let loner = id_of(env.json(&dir, &["add", "Loner"]));
    env.json(&dir, &["start", &goal]);

    let prime = env.json(&dir, &["prime"]);
    assert_eq!(prime["closeout"], serde_json::json!([]));
    let roadmap = prime["roadmap"].as_array().unwrap();
    assert_eq!(roadmap.len(), 2, "{prime}");
    assert_eq!(roadmap[0]["id"], goal);
    assert_eq!(roadmap[0]["children"][0]["id"], leaf);
    assert_eq!(roadmap[1]["id"], loner);
    let ready: Vec<&str> = prime["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(!ready.contains(&goal.as_str()));

    env.json(&dir, &["done", &leaf]);
    let prime = env.json(&dir, &["prime"]);
    assert_eq!(
        prime["closeout"][0]["id"], goal,
        "a doing parent surfaces: {prime}"
    );
    assert!(
        prime["ready"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"] != goal)
    );

    let parked = id_of(env.json(&dir, &["add", "Parked", "--status", "idea"]));
    let kid = id_of(env.json(&dir, &["add", "Kid", "--parent", &parked]));
    env.json(&dir, &["done", &kid]);
    let prime = env.json(&dir, &["prime"]);
    assert!(
        prime["closeout"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"] != parked),
        "an idea is never a close-out candidate: {prime}"
    );

    let stuck = id_of(env.json(&dir, &["add", "Stuck"]));
    env.json(&dir, &["block", &stuck, "waiting"]);
    let out = env.cmd(&dir).args(["--pretty", "prime"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("\ncloseout:\n"), "{text}");
    let roadmap = text
        .split("\nroadmap:\n")
        .nth(1)
        .unwrap()
        .split("\nready:\n")
        .next()
        .unwrap();
    assert!(
        roadmap.contains(&goal),
        "roots with children print as subtrees: {roadmap}"
    );
    assert!(
        roadmap.contains(&parked),
        "an idea with children is still a subtree: {roadmap}"
    );
    assert!(
        roadmap.contains(&stuck),
        "a childless root absent from ready is printed: {roadmap}"
    );
    assert!(
        !roadmap.contains(&loner),
        "a childless root present in ready is only counted: {roadmap}"
    );
    let colored = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "prime"])
        .output()
        .unwrap();
    let colored = String::from_utf8_lossy(&colored.stdout);
    for header in ["closeout:", "roadmap:", "ready:", "doing:"] {
        assert!(
            colored.contains(&format!("\n\x1b[1m{header}\x1b[0m\n")),
            "{header} must be emphasised with the newlines outside the span: {colored:?}"
        );
    }

    assert!(
        roadmap.contains("1 childless root(s) are listed under ready"),
        "{roadmap}"
    );
}

#[test]
pub(crate) fn prime_warns_about_uncommitted_task_files_only_in_a_git_checkout() {
    let mut env = TestEnv::new();
    let plain = env.init("sci");
    env.json(&plain, &["add", "Loose"]);
    assert_eq!(
        env.json(&plain, &["prime"])["warnings"],
        serde_json::json!([])
    );

    let repo = env.init("fam");
    git(&repo, &["init", "-q"]);
    let id = id_of(env.json(&repo, &["add", "Unfiled"]));
    let text = env.json(&repo, &["prime"])["warnings"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        text,
        format!("uncommitted task files: tasks/.config.toml, tasks/{id}.md"),
        "the config counts too; it is a changed file under tasks/"
    );

    // a project nested inside a larger repository reports project-relative paths
    let outer = tempfile::tempdir().unwrap();
    git(outer.path(), &["init", "-q"]);
    // the directory name has a space: without -z git would quote the whole path
    std::fs::create_dir_all(outer.path().join("sub space")).unwrap();
    let nested = outer.path().join("sub space").canonicalize().unwrap();
    env.json(&nested, &["init", "--prefix", "nst"]);
    let id = id_of(env.json(&nested, &["add", "Deep"]));
    let text = env.json(&nested, &["prime"])["warnings"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        text,
        format!("uncommitted task files: tasks/.config.toml, tasks/{id}.md"),
        "project-relative, unquoted: not \"sub space/tasks/…\""
    );

    // A staged rename reports both paths. The file
    // renamed is a dotfile, which the task scanner skips, because renaming a task file
    // would break id == filename and fail prime's scan before the warning is built
    std::fs::write(nested.join("tasks/.keep"), "").unwrap();
    git(&nested, &["add", "-A"]);
    git(&nested, &["commit", "-q", "-m", "seed"]);
    git(&nested, &["mv", "tasks/.keep", "tasks/.kept"]);
    let text = env.json(&nested, &["prime"])["warnings"][0]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        text, "uncommitted task files: tasks/.keep, tasks/.kept",
        "{text}"
    );

    // a broken repository is an error, not a silent skip: a corrupt index makes
    // `git status` fail after discovery succeeded
    std::fs::write(outer.path().join(".git/index"), "garbage").unwrap();
    assert_eq!(env.fail(&nested, &["prime"]), "io");
}

#[test]
fn prime_counts_line_uses_the_same_columns_as_projects() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "Open"]);
    let a = id_of(env.json(&sci, &["add", "A"]));
    env.json(&sci, &["done", &a]);

    // prime is a single row, so it keeps label-value pairs rather than a header - but the
    // columns, their order, and the closed-by-default rule come from one definition.
    let text = env.pretty(&sci, &["prime"]);
    assert_eq!(
        text.lines().nth(1).unwrap(),
        "idea 0  todo 1  doing 0  blocked 0  shelved 0  total 2"
    );

    let opened = env.pretty(&sci, &["prime", "--closed"]);
    assert_eq!(
        opened.lines().nth(1).unwrap(),
        "idea 0  todo 1  doing 0  blocked 0  shelved 0  done 1  dropped 0  moved 0  total 2"
    );
}

fn parked_ids(v: &serde_json::Value) -> Vec<String> {
    v["parked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn prime_warns_about_a_park_left_on_a_record_closed_elsewhere() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let done = id_of(env.json(&sci, &["add", "D", "-p", "2"]));
    let dropped = id_of(env.json(&sci, &["add", "X", "-p", "2"]));
    for id in [&done, &dropped] {
        env.json(&sci, &["start", id]);
        env.json(&sci, &["park", id, "next"]);
    }
    // Another host, with its own claim store, closes both records.
    let host_b = |args: &[&str]| {
        env.cmd(&sci)
            .env("XDG_STATE_HOME", env.home.path().join("host-b"))
            .args(args)
            .assert()
            .success();
    };
    host_b(&["done", &done]);
    host_b(&["drop", &dropped, "not needed"]);

    let v = env.json(&sci, &["prime"]);
    assert_eq!(parked_ids(&v), Vec::<String>::new(), "{v}");
    let warnings = warnings_of(&v);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains(&done) && w.contains(&format!("`tasks done {done}`"))),
        "{v}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains(&dropped) && w.contains(&format!("`tasks drop {dropped} "))),
        "{v}"
    );
    // list --parked keeps its own rule: closed parks only under a status filter.
    let listed = env.json(&sci, &["list", "--parked", "--status", "done"]);
    assert_eq!(listed["tasks"][0]["id"], done.as_str(), "{listed}");

    env.json(&sci, &["done", &done]);
    let v = env.json(&sci, &["prime"]);
    assert!(
        !warnings_of(&v).iter().any(|w| w.contains(&done)),
        "the advised command clears it: {v}"
    );
}

#[test]
fn prime_keeps_a_parked_next_occurrence_of_a_done_recurring_task() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "R", "-p", "2", "--every", "7d"]));
    env.json(&main, &["start", &id]);
    env.json(&main, &["done", &id]);
    // The previous occurrence closed well before the next one was parked.
    let path = main.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let text: String = text
        .lines()
        .map(|line| match line.split_once(": ") {
            Some(("completed" | "last_done", _)) => {
                format!(
                    "{}: 2026-01-01T00:00:00Z\n",
                    line.split_once(':').unwrap().0
                )
            }
            _ => format!("{line}\n"),
        })
        .collect();
    std::fs::write(&path, text).unwrap();
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    env.json(&side, &["start", &id]);
    env.json(&side, &["park", &id, "next"]);

    let v = env.json(&main, &["prime"]);
    assert_eq!(parked_ids(&v), vec![id.clone()], "{v}");
    assert!(!warnings_of(&v).iter().any(|w| w.contains(&id)), "{v}");
}

#[test]
fn prime_names_the_closing_command_for_a_stale_claim_on_a_closed_record() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let done = id_of(env.json(&sci, &["add", "D", "-p", "2"]));
    let dropped = id_of(env.json(&sci, &["add", "X", "-p", "2"]));
    let recurring = id_of(env.json(&sci, &["add", "R", "-p", "2", "--every", "7d"]));
    env.json(&sci, &["done", &done]);
    env.json(&sci, &["drop", &dropped, "not needed"]);
    env.json(&sci, &["start", &recurring]);
    env.json(&sci, &["done", &recurring]);
    for id in [&done, &dropped, &recurring] {
        write_detailed_claim(&env, "sci", id, "agent-a", false);
    }

    let warnings = warnings_of(&env.json(&sci, &["prime"]));
    let about = |id: &str| {
        warnings
            .iter()
            .find(|w| w.contains(id) && w.contains("stale claim"))
            .unwrap_or_else(|| panic!("no stale-claim warning for {id}: {warnings:?}"))
            .clone()
    };
    assert!(about(&done).contains(&format!("`tasks done {done}`")));
    assert!(about(&dropped).contains(&format!("`tasks drop {dropped} ")));
    // A recurring record reopens with start, so a takeover is still the way in.
    assert!(about(&recurring).contains(&format!("`tasks start --force {recurring}`")));
}

#[test]
fn prime_lists_parked_before_ready_and_ready_omits_user_parked_work() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    write_doc(&sci, "docs/specs/x-design.md", "# x\n");
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(
        &sci,
        &["add", "B", "-p", "1", "--spec", "docs/specs/x-design.md"],
    ));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &b, "decide the shape", "--waiting-on", "user"])
        .assert()
        .success();
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["parked"].as_array().unwrap().len(), 1);
    assert_eq!(prime["parked"][0]["id"], b);
    assert_eq!(prime["parked"][0]["phase"], "planning");
    assert_eq!(prime["parked"][0]["status"], "todo");
    assert_eq!(prime["parked"][0]["park"]["waiting_on"], "user");
    let ready: Vec<&str> = prime["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ready, vec![a.as_str()], "B waits on the user");
    let warnings = prime["warnings"].to_string();
    assert!(
        warnings.contains(&format!(
            "{b} omitted: parked waiting on the user: decide the shape"
        )),
        "{warnings}"
    );
    assert_eq!(env.json(&sci, &["next"])["next"]["task"]["id"], a);
    let text = env.pretty(&sci, &["prime"]);
    assert!(
        text.find("parked:").unwrap() < text.find("ready:").unwrap(),
        "{text}"
    );
    assert!(
        text.contains("planning") && text.contains("decide the shape"),
        "{text}"
    );
}

#[test]
fn prime_shows_a_claim_made_in_another_root_and_warns_about_divergence() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();

    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    let v = env.json(&b, &["prime"]);
    assert!(
        v["doing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == id.as_str()),
        "a claim made in another worktree shows as doing here: {v}"
    );
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&id) && w.contains("conflict")
        }),
        "the divergent copies are called out: {v}"
    );
}

#[test]
fn prime_warns_about_a_stale_claim_over_a_local_todo() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_claim(&env, "sci", &id, "dead-agent", false);

    let v = env.json(&sci, &["prime"]);
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains("dead-agent") && w.contains(&id)
        }),
        "{v}"
    );
}

#[test]
fn one_prime_never_contradicts_itself_about_a_claim() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2", "--size", "s"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    let v = env.json(&b, &["prime"]);
    let row = v["doing"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id.as_str())
        .unwrap();
    assert_eq!(row["claim"]["live"], true, "{v}");
    assert!(
        !v["ready"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == id.as_str()),
        "and the ready list agrees: {v}"
    );
}

#[test]
fn prime_keeps_a_live_claim_on_a_locally_closed_task() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    env.cmd(&b)
        .args(["done", &id, "closed here"])
        .assert()
        .success();
    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    let v = env.json(&b, &["prime"]);
    let row = v["doing"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id.as_str())
        .unwrap();
    assert_eq!(row["status"], "done", "{v}");
    assert_eq!(row["claim"]["live"], true, "{v}");
}

#[test]
fn prime_aligns_the_type_column_across_all_its_blocks() {
    // Like the `||` column, the decision to reserve the type column is made once for all
    // of prime's blocks, so a recurrence in `ready` does not shift dates in `doing`.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let sweep = id_of(env.json(&dir, &["add", "Sweep", "--every", "30d"]));
    let plain = id_of(env.json(&dir, &["add", "Plain"]));
    env.json(&dir, &["start", &plain]);

    let out = env.cmd(&dir).args(["--pretty", "prime"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();

    let ready_block = text
        .split("\nready:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no ready section:\n{text}"))
        .split("\ndoing:\n")
        .next()
        .unwrap();
    let doing_block = text
        .split("\ndoing:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no doing section:\n{text}"));

    let ready_line = ready_block
        .lines()
        .find(|line| line.contains(&sweep))
        .unwrap_or_else(|| panic!("recurring task missing from ready:\n{text}"));
    let doing_line = doing_block
        .lines()
        .find(|line| line.contains(&plain))
        .unwrap_or_else(|| panic!("plain task missing from doing:\n{text}"));

    assert!(ready_line.contains(" p "), "{ready_line}");
    assert!(!doing_line.contains(" p "), "{doing_line}");

    let v = env.json(&dir, &["prime"]);
    let ready_date = &v["ready"][0]["updated"].as_str().unwrap()[..10];
    let doing_date = &v["doing"][0]["updated"].as_str().unwrap()[..10];
    assert_eq!(
        ready_line.find(ready_date),
        doing_line.find(doing_date),
        "dates must start in the same column across prime's blocks:\n{text}"
    );
}

#[test]
fn prime_aligns_the_parallel_column_across_all_its_blocks() {
    // prime's ready and doing blocks are rendered by separate `table` calls, but the
    // decision to reserve the `||` column is made once for all of prime's blocks together
    // (src/output.rs, the `Output::Prime` arm) so a mark in one block doesn't shift dates
    // out of alignment with an unmarked row in another block.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let marked = id_of(env.json(&dir, &["add", "Marked", "--parallel"]));
    let plain = id_of(env.json(&dir, &["add", "Plain"]));
    env.json(&dir, &["start", &plain]);

    let out = env.cmd(&dir).args(["--pretty", "prime"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();

    let ready_block = text
        .split("\nready:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no ready section:\n{text}"))
        .split("\ndoing:\n")
        .next()
        .unwrap();
    let doing_block = text
        .split("\ndoing:\n")
        .nth(1)
        .unwrap_or_else(|| panic!("no doing section:\n{text}"));

    let ready_line = ready_block
        .lines()
        .find(|line| line.contains(&marked))
        .unwrap_or_else(|| panic!("marked task missing from ready:\n{text}"));
    let doing_line = doing_block
        .lines()
        .find(|line| line.contains(&plain))
        .unwrap_or_else(|| panic!("plain task missing from doing:\n{text}"));

    assert!(ready_line.contains("|| "), "{ready_line}");
    assert!(!doing_line.contains("||"), "{doing_line}");

    // Each row's own date (the first 10 chars of its `updated` timestamp) must start in
    // the same column in both blocks.
    let v = env.json(&dir, &["prime"]);
    let ready_date = &v["ready"][0]["updated"].as_str().unwrap()[..10];
    let doing_date = &v["doing"][0]["updated"].as_str().unwrap()[..10];
    assert_eq!(
        ready_line.find(ready_date),
        doing_line.find(doing_date),
        "dates must start in the same column across prime's blocks:\n{text}"
    );
}

#[test]
fn closeout_omits_a_goal_its_dependencies_still_hold_and_says_why() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal", "-p", "2"]));
    let child = id_of(env.json(&dir, &["add", "Child", "-p", "2", "--parent", &goal]));
    let blocker = id_of(env.json(&dir, &["add", "Blocker", "-p", "2"]));
    env.json(&dir, &["dep", &goal, "--on", &blocker]);
    env.json(&dir, &["done", &child, "done"]);

    // closeout means "done will accept this". While the dependency is open it will not:
    // `done` answers open_dependencies, so an invitation here is one the tool refuses.
    let v = env.json(&dir, &["prime"]);
    let closeout: Vec<&str> = v["closeout"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(closeout.is_empty(), "{closeout:?}");
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&goal) && w.contains(&blocker)
        }),
        "the goal must not go silent: {v}"
    );
    assert_eq!(env.fail(&dir, &["done", &goal, "x"]), "open_dependencies");

    // Once the dependency closes the goal is genuinely closeable, and the notice goes away.
    env.json(&dir, &["done", &blocker, "done"]);
    let v = env.json(&dir, &["prime"]);
    let closeout: Vec<&str> = v["closeout"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(closeout, [goal.as_str()], "{v}");
    assert!(
        !v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains(&goal)),
        "{v}"
    );
    env.json(&dir, &["done", &goal, "met"]);
}

#[test]
fn prime_counts_what_is_scheduled_but_not_yet_due() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let empty = env.json(&sci, &["prime"]);
    assert_eq!(empty["periodic"]["scheduled"], 0);
    assert!(empty["periodic"]["next_due"].is_null());
    assert!(!env.pretty(&sci, &["prime"]).contains("periodic:"));

    let soon = id_of(env.json(&sci, &["add", "Soon", "--every", "7d"]));
    env.json(&sci, &["start", &soon]);
    env.json(&sci, &["done", &soon]);
    let later = id_of(env.json(&sci, &["add", "Later", "--every", "90d"]));
    env.json(&sci, &["start", &later]);
    env.json(&sci, &["done", &later]);
    // A due record is work, not schedule: it is in ready, and out of the count.
    let due = id_of(env.json(&sci, &["add", "Overdue"]));
    env.json(&sci, &["done", &due]);
    env.json(&sci, &["edit", &due, "--every", "30d"]);

    let v = env.json(&sci, &["prime"]);
    assert_eq!(v["periodic"]["scheduled"], 2);
    let next = v["periodic"]["next_due"].as_str().unwrap().to_string();
    let soon_due = env.json(&sci, &["show", &soon])["periodic"]["due"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(next, soon_due, "the earliest of the scheduled");
    assert!(v["periodic"].get("in_days").is_none(), "pretty-only: {v}");

    let text = env.pretty(&sci, &["prime"]);
    assert!(text.contains("periodic: 2 scheduled, next due "), "{text}");
    // The figure itself is pinned by the unit test above; here only its presence and form.
    assert!(text.contains("(in ") && text.contains("d)"), "{text}");
    assert!(text.is_ascii(), "{text}");
}

#[test]
fn prime_closeout_is_filtered_by_the_goals_own_rating() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "2", "-b", "committed"]));
    let child = id_of(env.json(&sci, &["add", "Child", "--parent", &goal]));
    env.json(&sci, &["done", &child, "landed"]);
    let v = env.json(&sci, &["prime"]);
    assert_eq!(v["closeout"][0]["id"], goal);
    let out = env
        .cmd(&sci)
        .env("TASKS_MAX_COMPLEXITY", "mid")
        .arg("prime")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["closeout"].as_array().unwrap().is_empty(),
        "unrated goal hidden: {v}"
    );
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "max-complexity mid: 1 unassessed hidden"),
        "{v}"
    );
    env.json(&sci, &["edit", &goal, "--complexity", "low"]);
    let out = env
        .cmd(&sci)
        .env("TASKS_MAX_COMPLEXITY", "mid")
        .arg("prime")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["closeout"][0]["id"], goal);
}

#[test]
fn prime_carries_the_deferred_line_and_aggregate() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let empty = env.json(&sci, &["prime"]);
    assert_eq!(empty["deferred"]["waiting"], 0);
    assert_eq!(empty["deferred"]["due"], 0);
    assert!(empty["deferred"]["next"].is_null());
    assert!(!env.pretty(&sci, &["prime"]).contains("deferred:"));

    let later = id_of(env.json(&sci, &["add", "Later", "--defer", "2099-06-01"]));
    let idea = id_of(env.json(
        &sci,
        &["add", "Soon", "--status", "idea", "--defer", "2099-01-02"],
    ));
    let v = env.json(&sci, &["prime"]);
    assert_eq!(v["deferred"]["waiting"], 2);
    assert_eq!(v["deferred"]["next"], "2099-01-02");
    assert!(v["deferred"]["in_days"].as_i64().unwrap() > 0, "{v}");
    assert_eq!(v["deferred"]["due"], 0);
    let pretty = env.pretty(&sci, &["prime"]);
    let line = pretty
        .lines()
        .find(|l| l.starts_with("deferred:"))
        .unwrap_or_else(|| panic!("{pretty}"));
    assert!(
        line.starts_with("deferred: 2 waiting, next 2099-01-02 (in "),
        "{line}"
    );
    assert!(!line.contains("due"), "{line}");
    assert!(
        pretty.contains("defer 2099-01-02"),
        "roadmap rows carry the marker: {pretty}"
    );

    let editor = editor_script(
        &sci,
        "sed -i 's/^defer: 2099-01-02$/defer: 2026-01-01/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &idea, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    let v = env.json(&sci, &["prime"]);
    assert_eq!(v["deferred"]["waiting"], 1);
    assert_eq!(v["deferred"]["next"], "2099-06-01");
    assert_eq!(v["deferred"]["due"], 1);
    let pretty = env.pretty(&sci, &["prime"]);
    let line = pretty.lines().find(|l| l.starts_with("deferred:")).unwrap();
    assert!(line.ends_with("; 1 due"), "{line}");
    assert!(pretty.contains("due 2026-01-01"), "{pretty}");

    env.json(&sci, &["edit", &later, "--no-defer"]);
    let v = env.json(&sci, &["prime"]);
    assert_eq!(v["deferred"]["waiting"], 0);
    assert!(v["deferred"]["next"].is_null());
    assert!(v["deferred"]["in_days"].is_null());
    assert_eq!(v["deferred"]["due"], 1);
    let pretty = env.pretty(&sci, &["prime"]);
    let line = pretty.lines().find(|l| l.starts_with("deferred:")).unwrap();
    assert_eq!(line, "deferred: 0 waiting; 1 due");
    assert!(!line.contains("next"), "{line}");

    let show = env.pretty(&sci, &["show", &idea]);
    assert!(
        overview_value(&show, "deferred").as_deref() == Some("until 2026-01-01 (due)"),
        "{show}"
    );
}

#[test]
fn prime_always_carries_lanes_and_prints_them_before_the_roadmap() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "Loose"]);
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(
        prime["lanes"],
        serde_json::json!([]),
        "present and empty: {prime}"
    );
    assert!(!env.pretty(&sci, &["prime"]).contains("lanes:"));

    let lane = id_of(env.json(
        &sci,
        &["add", "Captures", "--lane", "-p", "1", "-b", "## Captures"],
    ));
    let step = id_of(env.json(&sci, &["add", "Take one", "--parent", &lane]));
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["lanes"][0]["lane"]["id"], lane);
    assert_eq!(prime["lanes"][0]["state"], "ready");
    assert_eq!(prime["lanes"][0]["pick"]["id"], step);
    assert_eq!(
        prime["lanes"][0]["guidance"],
        serde_json::Value::Null,
        "a body that is only a heading has no guidance"
    );

    let text = env.pretty(&sci, &["prime"]);
    let lanes_at = text.find("\nlanes:\n").unwrap_or_else(|| panic!("{text}"));
    assert!(lanes_at < text.find("\nroadmap:\n").unwrap(), "{text}");
    assert!(text.contains(&format!("ready → {step} Take one")), "{text}");

    let all = env.json(&sci, &["prime", "--all-projects"]);
    assert_eq!(all["lanes"][0]["lane"]["id"], lane, "{all}");
}

#[test]
fn prime_and_lanes_never_read_the_dependencies_of_closed_or_shelved_lane_work() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let far = id_of(env.json(&fam, &["add", "Far"]));
    env.json(&fam, &["done", &far, "landed"]);
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "1"]));
    let step = id_of(env.json(&sci, &["add", "Take one", "--parent", &lane]));
    let closed = id_of(env.json(
        &sci,
        &["add", "Closed", "--parent", &lane, "--depends", &far],
    ));
    env.json(&sci, &["done", &closed, "landed"]);
    let shelved = id_of(env.json(
        &sci,
        &[
            "add",
            "Shelved",
            "--parent",
            &lane,
            "--status",
            "idea",
            "--depends",
            &far,
        ],
    ));
    env.json(&sci, &["shelve", &shelved, "--defer", "30d", "later"]);
    // Garble the one record both depend on: resolving it is now a parse error, so any
    // read of these two records' dependencies fails the command.
    std::fs::write(fam.join(format!("tasks/{far}.md")), "garbage").unwrap();

    let prime = env.json(&sci, &["prime"]);
    let row = &prime["lanes"][0];
    assert_eq!(row["lane"]["id"], lane, "{prime}");
    assert_eq!(row["state"], "ready", "{row}");
    assert_eq!(row["pick"]["id"], step);
    assert_eq!(row["steps"], 0);
    assert!(
        row.get("causes").is_none() && row.get("held").is_none(),
        "a closed child and a shelved child are not live: {row}"
    );
    let view = env.json(&sci, &["lanes"]);
    assert_eq!(view["lanes"][0]["pick"]["id"], step, "{view}");
}

#[test]
fn prime_warns_once_about_unknown_hold_state_with_lanes_present() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let _fam = env.init("fam");
    hold_vocab(&sci);
    let lane = id_of(env.json(&sci, &["add", "Lane", "--lane"]));
    env.json(
        &sci,
        &[
            "add", "Capture", "-p", "2", "--need", "quiet", "--parent", &lane,
        ],
    );
    let store = env.claim_store("fam");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "claims = [not toml").unwrap();

    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["lanes"][0]["lane"]["id"], lane, "{prime}");
    let unknown = warnings_of(&prime)
        .iter()
        .filter(|w| w.starts_with("hold state unknown for fam"))
        .count();
    assert_eq!(unknown, 1, "{prime}");
}

#[test]
fn prime_warns_once_when_identity_cannot_resolve_with_lanes_present() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    hold_vocab(&dir);
    let lane = id_of(env.json(&dir, &["add", "Lane", "--lane"]));
    let first = id_of(env.json(
        &dir,
        &[
            "add", "Capture", "-p", "2", "--need", "quiet", "--parent", &lane,
        ],
    ));
    env.frozen_relay();
    let state = env.home.path().join("relay-state");
    let script = format!(
        "set -e\n{}\nwrite_registry\n\
         CLAUDE_CODE_SESSION_ID=c1 CLAUDE_PID=$$ \"$TASKS_BIN\" start {first}\n\
         mkdir -p \"$HOME/.config/tasks\"\n\
         printf '[identity]\\nrelay = true\\n' > \"$HOME/.config/tasks/config.toml\"\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" prime > \"$HOME/prime.json\"\n",
        shim_env(&state, "claude-code", "c1"),
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prime: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(env.home.path().join("prime.json")).unwrap())
            .unwrap();
    assert_eq!(prime["lanes"][0]["lane"]["id"], lane, "{prime}");
    let unresolved = warnings_of(&prime)
        .iter()
        .filter(|w| w.starts_with("session identity unresolved ("))
        .count();
    assert_eq!(unresolved, 1, "{prime}");
}
