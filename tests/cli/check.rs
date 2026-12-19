//! End-to-end CLI tests for `check` diagnostics, scopes, and cross-project validation.

use crate::cli_env::{seed_anchor, write_project_color};
use crate::common;
use crate::common::{
    TestEnv, alias_registry, check_findings, findings_of, git, id_of, worktree_with_excluded_docs,
    write_doc,
};

#[test]
fn check_reports_parent_problems() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A"]));
    let b = id_of(env.json(&dir, &["add", "B", "--parent", &a]));
    let c = id_of(env.json(&dir, &["add", "C"]));
    let d = id_of(env.json(&dir, &["add", "D"]));
    let e = id_of(env.json(&dir, &["add", "E"]));
    let f = id_of(env.json(&dir, &["add", "F", "--parent", &a]));
    // a -> b loop with f as a tail into it, c dangling, d foreign, e its own parent;
    // written by hand to simulate drift
    let set_parent = |id: &str, parent: &str| {
        let raw = env.read(&dir, &format!("tasks/{id}.md"));
        std::fs::write(
            dir.join(format!("tasks/{id}.md")),
            raw.replace("depends: []\n", &format!("depends: []\nparent: {parent}\n")),
        )
        .unwrap();
    };
    set_parent(&a, &b);
    set_parent(&c, "sci-ffffff");
    set_parent(&d, "fam-000001");
    set_parent(&e, &e);
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<(String, String)> = check["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["kind"].as_str().unwrap().to_string(),
                f["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(
        kinds.contains(&("parent_cycle".into(), a.clone().min(b.clone()))),
        "{check}"
    );
    assert!(
        kinds.contains(&("dangling_parent".into(), c.clone())),
        "{check}"
    );
    assert!(
        kinds.contains(&("foreign_parent".into(), d.clone())),
        "{check}"
    );
    assert!(
        kinds.contains(&("parent_cycle".into(), e.clone())),
        "self-edge: {check}"
    );
    assert_eq!(
        kinds
            .iter()
            .filter(|(kind, _)| kind == "parent_cycle")
            .count(),
        2,
        "each cycle is reported once, at its lowest member, even with the tail f: {check}"
    );
    assert!(
        !kinds.iter().any(|(_, id)| id == &f),
        "the tail is not a cycle member: {check}"
    );
    assert!(
        !kinds.iter().any(|(kind, _)| kind == "parse"),
        "a self-edge is a hierarchy finding, not a parse error: {check}"
    );
}

#[test]
fn check_reports_deferred_goals_and_deferrals_on_the_wrong_status() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "--defer", "2099-01-02"]));
    let kid = id_of(env.json(&sci, &["add", "Kid"]));
    // Reachable only by hand: both writers refuse the pair.
    let path = sci.join(format!("tasks/{kid}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []\n", &format!("depends: []\nparent: {goal}\n")),
    )
    .unwrap();
    let closed = id_of(env.json(&sci, &["add", "Closed"]));
    env.json(&sci, &["done", &closed, "x"]);
    let path = sci.join(format!("tasks/{closed}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("priority: 2\n", "priority: 2\ndefer: 2099-01-02\n"),
    )
    .unwrap();

    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert!(!out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<(&str, &str)> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["kind"].as_str().unwrap(), e["id"].as_str().unwrap()))
        .collect();
    assert!(kinds.contains(&("deferred_goal", goal.as_str())), "{v}");
    assert!(kinds.contains(&("defer_status", closed.as_str())), "{v}");
    assert!(
        !kinds.iter().any(|(kind, _)| *kind == "parse"),
        "the status rule is not parsing's: {v}"
    );

    // Cadence/date status rules belong to check and writers, so the scan still succeeds.
    let both = id_of(env.json(&sci, &["add", "Both", "--every", "30d"]));
    let path = sci.join(format!("tasks/{both}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("every: 30d\n", "every: 30d\ndefer: 2099-01-02\n"),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "defer_periodic" && e["id"] == both),
        "{v}"
    );

    let malformed = id_of(env.json(&sci, &["add", "Malformed"]));
    let path = sci.join(format!("tasks/{malformed}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("priority: 2\n", "priority: 2\ndefer: not-a-date\n"),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "parse" && e["file"].as_str().unwrap().contains(&malformed)),
        "{v}"
    );
}

#[test]
fn check_reports_links_outside_the_configured_roots() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(&dir, "docs/specs/2026-09-03-ledger-design.md", "# Design\n");
    let id = env.json(&dir, &["add", "Bank", "--spec", "ledger"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    std::fs::write(
        dir.join("tasks/.config.toml"),
        "prefix = \"sci\"\nstage = \"experimental\"\nspec_dirs = [\"design\"]\n",
    )
    .unwrap();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let errors = check["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{check}");
    assert_eq!(errors[0]["file"], format!("tasks/{id}.md"));
    assert_eq!(errors[0]["kind"], "parse");
    assert!(
        errors[0]["detail"]
            .as_str()
            .unwrap()
            .contains("under design/"),
        "{check}"
    );
    assert_eq!(env.fail(&dir, &["show", &id]), "parse");
}

#[test]
fn check_reports_completed_stamp_on_an_open_record() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    write_project_color(&sci, "sci", "#2f9fb1");
    let id = id_of(env.json(&sci, &["add", "T", "--tldr", "T", "-p", "2"]));
    env.json(&sci, &["done", &id, "landed"]);
    let path = sci.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    // A hand edit of the status alone also leaves `closed`; drop it to isolate this finding.
    let text: String = text
        .lines()
        .filter(|line| !line.starts_with("closed: "))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&path, text.replace("status: done", "status: todo")).unwrap();
    let v = env.check(&sci);
    assert!(v["errors"].as_array().unwrap().is_empty(), "{v}");
    let warnings = v["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{v}");
    assert_eq!(warnings[0]["kind"], "completed_stamp_on_open_task");
    assert_eq!(warnings[0]["id"], id);

    let dropped = id_of(env.json(&sci, &["add", "Dropped", "--tldr", "Dropped", "-p", "2"]));
    env.json(&sci, &["done", &dropped, "landed"]);
    let path = sci.join(format!("tasks/{dropped}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("status: done", "status: dropped")).unwrap();
    let v = env.check(&sci);
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|warning| {
            warning["kind"] == "completed_stamp_on_open_task" && warning["id"] == dropped
        }),
        "{v}"
    );
}

#[test]
fn check_passes_clean_repo_and_reports_drift() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_project_color(&dir, "sci", "#2f9fb1");
    write_doc(&dir, "docs/plans/2026-08-29-p.md", "### Task 1: one\n");
    let a = env.json(
        &dir,
        &[
            "add",
            "A",
            "--tldr",
            "A",
            "--plan",
            "p",
            "--step",
            "Task 1: one",
            "--complexity",
            "low",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B", "--tldr", "B", "--depends", &a])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let v = env.check(&dir);
    assert_eq!(v["errors"], serde_json::json!([]));
    assert_eq!(v["warnings"], serde_json::json!([]));

    // drift: heading renamed; dangling dep; garbage file; foreign unreachable dep
    write_doc(&dir, "docs/plans/2026-08-29-p.md", "### Task 1: uno\n");
    let raw = env.read(&dir, &format!("tasks/{b}.md"));
    std::fs::write(
        dir.join(format!("tasks/{b}.md")),
        raw.replace(
            &format!("depends: [{a}]"),
            &format!("depends: [{a}, sci-ffffff, zzz-000001]"),
        ),
    )
    .unwrap();
    std::fs::write(dir.join("tasks/sci-bad.md"), "nope").unwrap();
    std::fs::write(
        dir.join("tasks/sci-abcdef.md"),
        "---\nnot: frontmatter\n---\n",
    )
    .unwrap();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"step_missing"), "{kinds:?}");
    assert!(kinds.contains(&"dangling_dep"), "{kinds:?}");
    assert_eq!(
        kinds.iter().filter(|k| **k == "parse").count(),
        2,
        "{kinds:?}"
    );
    let wkinds: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(wkinds.contains(&"unreachable_dep"), "{wkinds:?}");
    assert!(wkinds.contains(&"unlinked_step"), "{wkinds:?}");
}

#[test]
fn check_holds_only_open_records_to_their_doc_links() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(&dir, "docs/specs/2026-08-29-s.md", "# S\n");
    write_doc(
        &dir,
        "docs/plans/2026-08-29-p.md",
        "### Task 1: one\n### Task 2: two\n### Task 3: three\n",
    );
    let linked = |env: &TestEnv, title: &str, step: &str| {
        id_of(env.json(
            &dir,
            &[
                "add",
                title,
                "--spec",
                "s",
                "--plan",
                "p",
                "--step",
                step,
                "--complexity",
                "low",
            ],
        ))
    };
    let dropped = linked(&env, "Dropped", "Task 1: one");
    let done = linked(&env, "Done", "Task 2: two");
    let shelved = linked(&env, "Shelved", "Task 3: three");
    env.json(&dir, &["drop", &dropped, "merged away"]);
    env.json(&dir, &["done", &done, "landed"]);
    env.json(&dir, &["shelve", &shelved, "--defer", "30d", "later"]);

    // The plan revision merges every heading away and the spec is retired.
    write_doc(&dir, "docs/plans/2026-08-29-p.md", "### Task 1: all\n");
    std::fs::remove_file(dir.join("docs/specs/2026-08-29-s.md")).unwrap();

    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let flagged: Vec<(&str, &str)> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["id"].as_str().unwrap(), e["kind"].as_str().unwrap()))
        .collect();
    // Closed records are history; the shelved one is still open work.
    assert_eq!(
        flagged,
        vec![
            (shelved.as_str(), "doc_missing"),
            (shelved.as_str(), "step_missing"),
        ],
        "{flagged:?}"
    );
}

#[test]
fn check_prints_nothing_on_a_clean_repo_and_everything_otherwise() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_project_color(&dir, "sci", "#2f9fb1");
    let a = env.json(&dir, &["add", "A", "--tldr", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "{:?}", out.stdout);
    // pretty mode is for a person who cannot see the exit status
    let out = env.cmd(&dir).args(["--pretty", "check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ok");

    // warnings alone still exit 0, so they must print or they are lost
    write_doc(&dir, "docs/plans/2026-09-19-p.md", "### Task 1: nobody\n");
    env.json(
        &dir,
        &["edit", &a, "--plan", "p", "--step", "Task 1: nobody"],
    );
    write_doc(
        &dir,
        "docs/plans/2026-09-19-p.md",
        "### Task 1: nobody\n\n### Task 2: unlinked\n",
    );
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["errors"], serde_json::json!([]));
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "unlinked_step"),
        "{v}"
    );

    // errors print and fail
    std::fs::write(dir.join("tasks/sci-bad.md"), "nope").unwrap();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["errors"].as_array().unwrap().len(), 1, "{v}");
}

#[test]
fn check_warns_on_plan_headings_without_a_task() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_project_color(&dir, "sci", "#2f9fb1");
    write_doc(
        &dir,
        "docs/plans/2026-09-03-p.md",
        "# Plan\n\n## Overview\n\n### Task 1: one\n\n### Task 2: two\n\n### Notes on Task 3\n",
    );
    write_doc(
        &dir,
        "docs/plans/2026-09-03-unlinked.md",
        "### Task 1: nobody\n",
    );
    let a = env.json(
        &dir,
        &[
            "add",
            "A",
            "--tldr",
            "A",
            "--plan",
            "p",
            "--step",
            "Task 1: one",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let check = env.check(&dir);
    assert_eq!(check["errors"], serde_json::json!([]));
    let warnings = check["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{check}");

    // Verify the unlinked_step finding matches the original test's exact assertions
    let unlinked = warnings
        .iter()
        .find(|w| w["kind"] == "unlinked_step")
        .expect("unlinked_step warning missing");
    assert_eq!(unlinked["kind"], "unlinked_step");
    assert_eq!(unlinked["file"], "docs/plans/2026-09-03-p.md");
    assert_eq!(unlinked["id"], serde_json::Value::Null);
    assert!(unlinked["detail"].as_str().unwrap().contains("Task 2: two"));

    // Verify the unrated_step finding for the plan step task
    let unrated = warnings
        .iter()
        .find(|w| w["kind"] == "unrated_step")
        .expect("unrated_step warning missing");
    assert_eq!(unrated["kind"], "unrated_step");
    assert_eq!(unrated["id"], a);
}

#[test]
fn check_skips_heading_coverage_for_closed_stepless_plans() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_project_color(&dir, "sci", "#2f9fb1");
    let two = "### Task 1: one\n\n### Task 2: two\n";
    for plan in ["done", "dropped", "open", "stepped"] {
        write_doc(&dir, &format!("docs/plans/2026-12-14-{plan}.md"), two);
    }
    let add = |env: &mut TestEnv, plan: &str, step: Option<&str>| -> String {
        let mut args = vec!["add", "A", "--tldr", "A", "--plan", plan];
        if let Some(step) = step {
            args.extend(["--step", step, "--complexity", "low"]);
        }
        env.json(&dir, &args)["id"].as_str().unwrap().to_string()
    };
    // every linker closed and stepless: the plan ran inline, so no heading warns
    let done = add(&mut env, "done", None);
    env.json(&dir, &["done", &done]);
    let dropped = add(&mut env, "dropped", None);
    env.json(&dir, &["drop", &dropped, "superseded"]);
    // an open stepless linker keeps every heading visible
    let open_done = add(&mut env, "open", None);
    env.json(&dir, &["done", &open_done]);
    add(&mut env, "open", None);
    // a closed linker holding a step keeps the skipped heading visible
    let stepped = add(&mut env, "stepped", Some("Task 1: one"));
    env.json(&dir, &["done", &stepped]);
    let stepless = add(&mut env, "stepped", None);
    env.json(&dir, &["done", &stepless]);

    let check = env.check(&dir);
    let mut unlinked: Vec<String> = findings_of(&check, "warnings", "unlinked_step")
        .iter()
        .map(|w| {
            format!(
                "{} {}",
                w["file"].as_str().unwrap(),
                w["detail"].as_str().unwrap()
            )
        })
        .collect();
    unlinked.sort();
    assert_eq!(
        unlinked,
        [
            "docs/plans/2026-12-14-open.md heading \"Task 1: one\" has no task",
            "docs/plans/2026-12-14-open.md heading \"Task 2: two\" has no task",
            "docs/plans/2026-12-14-stepped.md heading \"Task 2: two\" has no task",
        ],
        "{check}"
    );
}

#[test]
fn check_reports_unparsable_foreign_dependency_as_warning() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let f = env.json(&fam, &["add", "F"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&sci, &["add", "S", "--depends", &f]);
    std::fs::write(fam.join(format!("tasks/{f}.md")), "garbage").unwrap();
    let v = env.check(&sci); // exit 0: warnings only
    assert_eq!(v["errors"], serde_json::json!([]));
    let wkinds: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(wkinds.contains(&"foreign_unparsable"), "{wkinds:?}");
    assert!(wkinds.contains(&"cycle_unverifiable"), "{wkinds:?}");
}

#[test]
fn check_nudges_a_depends_naming_a_retired_prefix() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    write_project_color(&sci, "sci", "#2f9fb1");
    let fam = env.init("fam");
    write_project_color(&fam, "fam", "#2f9fb1");
    let far = id_of(env.json(&fam, &["add", "Far", "--tldr", "Far", "-p", "2"]));
    let here = id_of(env.json(&sci, &["add", "Here", "--tldr", "Here", "-p", "2"]));
    env.json(&sci, &["dep", &here, "--on", &far]);
    alias_registry(&env, "old", "fam");

    let path = sci.join(format!("tasks/{here}.md"));
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("fam-", "old-");
    std::fs::write(&path, text).unwrap();

    let v = env.check(&sci);
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            w["kind"] == "retired_prefix" && w["detail"].as_str().unwrap().contains(&far)
        }),
        "{v}"
    );
    assert!(v["errors"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(env.check(&fam)["warnings"], serde_json::json!([]));
}

#[test]
fn check_does_not_call_an_existing_malformed_local_dependency_dangling() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dependency = env.json(&dir, &["add", "Dependency"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["add", "Dependent", "--depends", &dependency]);
    std::fs::write(dir.join(format!("tasks/{dependency}.md")), "malformed").unwrap();

    let out = env.cmd(&dir).args(["check"]).output().unwrap();

    assert_eq!(out.status.code(), Some(1));
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let errors = value["errors"].as_array().unwrap();
    assert!(errors.iter().any(|finding| finding["kind"] == "parse"));
    assert!(
        !errors
            .iter()
            .any(|finding| finding["kind"] == "dangling_dep")
    );
    assert!(
        value["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["kind"] == "cycle_unverifiable")
    );
}

#[test]
fn check_reports_cycles_once() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B", "--depends", &a])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let raw = env.read(&dir, &format!("tasks/{a}.md"));
    std::fs::write(
        dir.join(format!("tasks/{a}.md")),
        raw.replace("depends: []", &format!("depends: [{b}]")),
    )
    .unwrap();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let cycles: Vec<&serde_json::Value> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "cycle")
        .collect();
    assert_eq!(cycles.len(), 1, "{:?}", v["errors"]);
    // pretty mode lists findings one per line
    let out = env.cmd(&dir).args(["--pretty", "check"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("cycle"));
}

#[test]
fn check_finds_cycle_after_missing_dependency() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let raw = env.read(&dir, &format!("tasks/{a}.md"));
    std::fs::write(
        dir.join(format!("tasks/{a}.md")),
        raw.replace("depends: []", &format!("depends: [sci-ffffff, {b}]")),
    )
    .unwrap();
    let raw = env.read(&dir, &format!("tasks/{b}.md"));
    std::fs::write(
        dir.join(format!("tasks/{b}.md")),
        raw.replace("depends: []", &format!("depends: [{a}]")),
    )
    .unwrap();

    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let errors = value["errors"].as_array().unwrap();
    assert!(
        errors
            .iter()
            .any(|finding| finding["kind"] == "dangling_dep")
    );
    assert!(errors.iter().any(|finding| finding["kind"] == "cycle"));
    assert!(
        value["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|finding| finding["kind"] == "cycle_unverifiable")
    );
}

#[test]
fn check_reports_a_cycle_at_its_lowest_member() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let mut ids = [
        env.json(&dir, &["add", "A"])["id"]
            .as_str()
            .unwrap()
            .to_string(),
        env.json(&dir, &["add", "B"])["id"]
            .as_str()
            .unwrap()
            .to_string(),
        env.json(&dir, &["add", "C"])["id"]
            .as_str()
            .unwrap()
            .to_string(),
    ];
    ids.sort();
    for (id, dependency) in [(&ids[0], &ids[1]), (&ids[1], &ids[2]), (&ids[2], &ids[1])] {
        let raw = env.read(&dir, &format!("tasks/{id}.md"));
        std::fs::write(
            dir.join(format!("tasks/{id}.md")),
            raw.replace("depends: []", &format!("depends: [{dependency}]")),
        )
        .unwrap();
    }

    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let cycle = value["errors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|finding| finding["kind"] == "cycle")
        .unwrap();
    assert_eq!(cycle["id"], ids[1]);
}

#[test]
fn check_warns_on_open_child_of_closed_parent() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_project_color(&dir, "sci", "#2f9fb1");
    let a = id_of(env.json(&dir, &["add", "A", "--tldr", "A"]));
    let b = id_of(env.json(&dir, &["add", "B", "--tldr", "B", "--parent", &a]));
    env.json(&dir, &["done", &b]);
    env.json(&dir, &["done", &a]);
    env.json(&dir, &["edit", &b, "--status", "todo"]);
    let check = env.check(&dir);
    assert_eq!(check["errors"], serde_json::json!([]));
    let warnings = check["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{check}");
    let warning = &warnings[0];
    assert_eq!(warning["kind"], "open_child_of_closed_parent");
    assert_eq!(warning["id"], b);
}

#[test]
fn check_reports_what_parsing_cannot_see_about_cadences() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    // A periodic child reopened under a goal that has since closed is intentional, and
    // must not be warned about (docs/task-model.md).
    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    let sweep = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d", "--parent", &goal]));
    env.json(&sci, &["start", &sweep]);
    env.json(&sci, &["done", &sweep]);
    env.json(&sci, &["done", &goal]);
    env.json(&sci, &["start", &sweep]);
    let v = env.check(&sci);
    let kinds: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["kind"].as_str().unwrap())
        .collect();
    assert!(!kinds.contains(&"open_child_of_closed_parent"), "{v}");

    // An ordinary open child of a closed parent is still warned about.
    let plain = id_of(env.json(&sci, &["add", "Plain", "--parent", &goal]));
    let v = env.check(&sci);
    let warned: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "open_child_of_closed_parent")
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(warned, vec![plain.as_str()], "{v}");

    // A combination only a merge or a hand edit can produce: a cadence on a task that has
    // children. Both writes go straight to disk, bypassing write_task.
    let orphan = id_of(env.json(&sci, &["add", "Hand edited"]));
    let kid = id_of(env.json(&sci, &["add", "Kid"]));
    let path = sci.join(format!("tasks/{orphan}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("priority: 2\n", "priority: 2\nevery: 30d\n"),
    )
    .unwrap();
    let kid_path = sci.join(format!("tasks/{kid}.md"));
    let kid_text = std::fs::read_to_string(&kid_path).unwrap();
    std::fs::write(
        &kid_path,
        kid_text.replace("depends: []\n", &format!("depends: []\nparent: {orphan}\n")),
    )
    .unwrap();

    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "check exits 1 on errors");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let kinds: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"periodic_goal"), "{v}");

    // An anchor with no cadence does not load at all, so it arrives as a parse finding
    // rather than one of its own (docs/task-model.md).
    let bare = id_of(env.json(&sci, &["add", "Bare anchor"]));
    let bare_path = sci.join(format!("tasks/{bare}.md"));
    let bare_text = std::fs::read_to_string(&bare_path).unwrap();
    std::fs::write(
        &bare_path,
        bare_text.replace("updated: ", "last_done: 2026-01-01T00:00:00Z\nupdated: "),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let parse_findings: Vec<&str> = v["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "parse")
        .map(|e| e["file"].as_str().unwrap())
        .collect();
    assert!(
        parse_findings.iter().any(|file| file.contains(&bare)),
        "{v}"
    );
    // An unrepresentable anchor plus cadence also arrives through the parse channel.
    let overflow = id_of(env.json(&sci, &["add", "Overflow", "--every", "1d"]));
    seed_anchor(&sci, &overflow, "9999-12-31T00:00:00Z");
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "parse" && e["file"].as_str().unwrap().contains(&overflow)),
        "{v}"
    );
}

#[test]
fn check_warns_on_an_open_plan_step_without_a_rating() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    write_doc(&sci, "docs/plans/x.md", "# x\n\n### Task 1: do it\n");
    let step = id_of(env.json(
        &sci,
        &[
            "add",
            "Step",
            "-p",
            "2",
            "--plan",
            "x",
            "--step",
            "Task 1: do it",
        ],
    ));
    let plain = id_of(env.json(&sci, &["add", "Plain", "--tldr", "Plain", "-p", "2"]));
    let v = env.check(&sci);
    let warnings = v["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w["kind"] == "unrated_step" && w["id"] == step),
        "{v}"
    );
    assert!(
        !warnings.iter().any(|w| w["id"] == plain),
        "missing complexity elsewhere is not a finding"
    );
    env.json(&sci, &["edit", &step, "--complexity", "low"]);
    let v = env.check(&sci);
    assert!(
        !v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "unrated_step"),
        "{v}"
    );
    env.json(&sci, &["edit", &step, "--no-complexity"]);
    env.json(&sci, &["done", &step, "landed"]);
    let v = env.check(&sci);
    assert!(
        !v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "unrated_step"),
        "closed steps are silent: {v}"
    );
}

#[test]
fn process_missing_warns_only_while_doing() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let missing = |v: &serde_json::Value| {
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "process_missing")
    };
    assert!(!missing(&env.check(&dir)));
    env.json(&dir, &["start", &id]);
    assert!(missing(&env.check(&dir)));
    env.json(&dir, &["edit", &id, "--process", "direct"]);
    assert!(!missing(&env.check(&dir)));
    env.json(&dir, &["edit", &id, "--no-process"]);
    assert!(missing(&env.check(&dir)));
    env.json(&dir, &["done", &id]);
    assert!(!missing(&env.check(&dir)));

    let idea = id_of(env.json(&dir, &["add", "Idea", "--status", "idea"]));
    let shelved = id_of(env.json(&dir, &["add", "Shelf"]));
    env.json(&dir, &["shelve", &shelved, "--defer", "30d", "not now"]);
    let dropped = id_of(env.json(&dir, &["add", "Drop"]));
    env.json(&dir, &["drop", &dropped, "unneeded"]);
    assert!(!missing(&env.check(&dir)));
    assert_eq!(env.json(&dir, &["show", &idea])["task"]["status"], "idea");

    let goal = id_of(env.json(&dir, &["add", "Goal", "--process", "planned"]));
    write_doc(&dir, "docs/plans/x.md", "# x\n\n### Task 1: do it\n");
    let step = id_of(env.json(
        &dir,
        &[
            "add",
            "Step",
            "--parent",
            &goal,
            "--plan",
            "x",
            "--step",
            "Task 1: do it",
            "--complexity",
            "low",
        ],
    ));
    assert!(
        env.json(&dir, &["show", &step])["task"]
            .get("process")
            .is_none()
    );
    assert!(!missing(&env.check(&dir)));
    env.json(&dir, &["edit", &goal, "--no-process"]);
    for active in [&goal, &step] {
        env.json(&dir, &["start", active]);
    }
    let findings = env.check(&dir);
    let ids: Vec<_> = findings["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "process_missing")
        .map(|w| w["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&goal.as_str()) && ids.contains(&step.as_str()));
}

#[test]
fn check_in_a_worktree_reads_git_excluded_docs_from_the_main_checkout() {
    let mut env = TestEnv::new();
    let (main, side, id) = worktree_with_excluded_docs(&mut env);

    // Found in main: a warning naming it, never an error, and the plan's steps are read
    // from main's copy, so an unlinked heading there is still reported.
    let (code, v) = check_findings(&env, &side);
    assert_eq!(code, 0, "{v}");
    assert!(findings_of(&v, "errors", "doc_missing").is_empty(), "{v}");
    let found = findings_of(&v, "warnings", "doc_in_main_checkout");
    assert_eq!(found.len(), 2, "{v}");
    for finding in &found {
        assert_eq!(finding["id"], id.as_str());
        let detail = finding["detail"].as_str().unwrap();
        assert!(detail.contains(main.to_str().unwrap()), "{detail}");
    }
    let unlinked = findings_of(&v, "warnings", "unlinked_step");
    assert_eq!(unlinked.len(), 1, "{v}");
    assert!(
        unlinked[0]["detail"]
            .as_str()
            .unwrap()
            .contains("Task 2: B")
    );

    // The main checkout itself behaves as before: no finding about a checkout it is.
    let (code, v) = check_findings(&env, &main);
    assert_eq!(code, 0, "{v}");
    assert!(
        findings_of(&v, "warnings", "doc_in_main_checkout").is_empty(),
        "{v}"
    );

    // A step that main's plan no longer has is still an error from the worktree.
    write_doc(&main, "docs/plans/x.md", "# X plan\n\n### Task 2: B\n");
    let (code, v) = check_findings(&env, &side);
    assert_eq!(code, 1, "{v}");
    assert_eq!(findings_of(&v, "errors", "step_missing").len(), 1, "{v}");

    // Absent from both checkouts: the error it always was.
    std::fs::remove_file(main.join("docs/specs/x-design.md")).unwrap();
    let (code, v) = check_findings(&env, &side);
    assert_eq!(code, 1, "{v}");
    let missing = findings_of(&v, "errors", "doc_missing");
    assert_eq!(missing.len(), 1, "{v}");
    assert!(
        missing[0]["detail"]
            .as_str()
            .unwrap()
            .contains("docs/specs/x-design.md"),
        "{v}"
    );
}

#[test]
fn check_scope_flags_cover_intree_detached_and_unreachable_projects() {
    let mut env = TestEnv::new();
    let nowhere = tempfile::tempdir().unwrap();

    // 1. In-tree project `inp` with one clean task and one task carrying a warning + parse error.
    let inp = env.init("inp");
    common::configure_color(&inp);
    let inp_small = env.json(&inp, &["add", "Small in-tree task", "--tldr", "Small."])["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Create a dangling dependency error and a parse error file in `inp`.
    let inp_dangling = env.json(
        &inp,
        &[
            "add",
            "In-tree with dangling dep",
            "--tldr",
            "Will get dangling dep.",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let inp_dangling_path = inp.join(format!("tasks/{inp_dangling}.md"));
    let dangling_text = std::fs::read_to_string(&inp_dangling_path)
        .unwrap()
        .replace("depends: []", "depends: [inp-ffffff]");
    std::fs::write(&inp_dangling_path, dangling_text).unwrap();
    let bad_file = inp.join("tasks/inp-bad001.md");
    std::fs::write(&bad_file, "not valid frontmatter\n").unwrap();

    // 2. Detached project `det` with a larger body so it sorts first under `--growth`.
    let det_holder = tempfile::tempdir().unwrap();
    let det_code = det_holder.path().join("code");
    let det_records_root = det_holder.path().join("records");
    std::fs::create_dir(&det_code).unwrap();
    std::fs::create_dir(&det_records_root).unwrap();
    git(&det_code, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &det_code);
    git(&det_records_root, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &det_records_root);
    env.json(
        &det_code,
        &[
            "init",
            "--prefix",
            "det",
            "--records",
            det_records_root.to_str().unwrap(),
        ],
    );
    let det_records = det_records_root.join("det");
    common::configure_color(&det_records);
    let big_body = "x".repeat(400);
    let det_big = env.json(
        &det_code,
        &[
            "add",
            "Large detached task",
            "--tldr",
            "Larger body than inp.",
            "--body",
            &big_body,
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Give `det` a warning (missing tldr).
    let det_warn_id = env.json(&det_code, &["add", "Detached without tldr"])["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 3. Unreachable registered project `gone`.
    let gone = env.init("gone");
    std::fs::remove_dir_all(&gone).unwrap();

    // 4. Retired registered project `old`: omitted from wide reads, checked via `--project old`.
    let old = env.init("old");
    common::configure_color(&old);
    env.json(&old, &["retire", "--reason", "done"]);

    // 5. Groups for `--group`.
    env.json(nowhere.path(), &["group", "set", "both", "inp", "det"]);
    env.json(nowhere.path(), &["group", "set", "detgone", "det", "gone"]);

    // Unflagged local check stays byte-identical: no `project` field on findings or growth rows.
    let local_out = env
        .cmd(&det_code)
        .args(["check", "--growth"])
        .output()
        .unwrap();
    assert!(local_out.status.success());
    let local_json: serde_json::Value = serde_json::from_slice(&local_out.stdout).unwrap();
    for w in local_json["warnings"].as_array().unwrap() {
        assert!(
            w.get("project").is_none(),
            "local warning leaked project: {w}"
        );
    }
    for row in local_json["growth"].as_array().unwrap() {
        assert!(
            row.get("project").is_none(),
            "local growth row leaked project: {row}"
        );
    }

    // `--project det` from outside any project matches local single-project output.
    let proj_out = env
        .cmd(nowhere.path())
        .args(["check", "--project", "det", "--growth"])
        .output()
        .unwrap();
    assert!(proj_out.status.success());
    assert_eq!(proj_out.stdout, local_out.stdout);

    // `--project old` still checks a retired project cleanly (silent JSON, exit 0).
    env.cmd(nowhere.path())
        .args(["check", "--project", "old"])
        .assert()
        .success()
        .stdout("");

    // `--all-projects` with errors in `inp` (including a parse error), warning in `det`,
    // and unreachable `gone` exits 1 while covering every reachable active project.
    let wide_err = env
        .cmd(nowhere.path())
        .args(["check", "--all-projects", "--growth"])
        .output()
        .unwrap();
    assert!(
        !wide_err.status.success(),
        "errors in inp must exit non-zero"
    );
    let report: serde_json::Value = serde_json::from_slice(&wide_err.stdout).unwrap();
    let errors = report["errors"].as_array().unwrap();
    assert!(
        errors
            .iter()
            .any(|e| e["project"] == "inp" && e["kind"] == "dangling_dep"),
        "expected inp dangling_dep error: {report}"
    );
    assert!(
        errors
            .iter()
            .any(|e| e["project"] == "inp" && e["kind"] == "parse"),
        "expected inp parse error: {report}"
    );
    for e in errors {
        assert!(e["project"].is_string(), "wide error missing project: {e}");
    }
    let warnings = report["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w["project"] == "det"
            && w["id"] == det_warn_id.as_str()
            && w["kind"] == "tldr_missing"),
        "expected det tldr_missing warning: {report}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w["project"] == "gone" && w["kind"] == "project_unreachable"),
        "expected gone project_unreachable warning: {report}"
    );
    assert!(
        !warnings.iter().any(|w| w["project"] == "old")
            && !errors.iter().any(|e| e["project"] == "old"),
        "retired project should be omitted from --all-projects: {report}"
    );

    // Growth rows combine both projects, carry `project`, and sort by record_bytes desc then id asc.
    let growth = report["growth"].as_array().unwrap();
    assert_eq!(
        growth.len(),
        4,
        "expected 2 inp + 2 det valid records: {growth:?}"
    );
    assert_eq!(growth[0]["id"], det_big.as_str());
    assert_eq!(growth[0]["project"], "det");
    for row in growth {
        assert!(
            row["project"].is_string(),
            "wide growth row missing project: {row}"
        );
    }
    let mut sorted = growth.clone();
    sorted.sort_by(|a, b| {
        b["record_bytes"]
            .as_u64()
            .unwrap()
            .cmp(&a["record_bytes"].as_u64().unwrap())
            .then_with(|| a["id"].as_str().unwrap().cmp(b["id"].as_str().unwrap()))
    });
    assert_eq!(growth, &sorted, "growth rows must be sorted globally");

    // Pretty output shows project column for growth and prefixes errors/warnings with project.
    let wide_pretty = env
        .cmd(nowhere.path())
        .args(["--pretty", "check", "--all-projects", "--growth"])
        .output()
        .unwrap();
    assert!(!wide_pretty.status.success());
    let pretty_stdout = String::from_utf8_lossy(&wide_pretty.stdout);
    let pretty_stderr = String::from_utf8_lossy(&wide_pretty.stderr);
    assert!(pretty_stdout.contains("project"), "{pretty_stdout}");
    assert!(pretty_stdout.contains("error: inp:"), "{pretty_stdout}");
    assert!(pretty_stderr.contains("det:"), "{pretty_stderr}");
    assert!(pretty_stderr.contains("gone:"), "{pretty_stderr}");

    // `--group detgone` checks only `det` (no `inp` errors!) and warns about unreachable `gone`.
    let group_out = env
        .cmd(nowhere.path())
        .args(["check", "--group", "detgone"])
        .output()
        .unwrap();
    assert!(
        group_out.status.success(),
        "group without inp errors must exit 0: {}",
        String::from_utf8_lossy(&group_out.stdout)
    );
    let group_json: serde_json::Value = serde_json::from_slice(&group_out.stdout).unwrap();
    assert!(group_json["errors"].as_array().unwrap().is_empty());
    let group_warnings = group_json["warnings"].as_array().unwrap();
    assert!(
        group_warnings.iter().any(|w| w["project"] == "det"),
        "{group_json}"
    );
    assert!(
        group_warnings
            .iter()
            .any(|w| w["project"] == "gone" && w["kind"] == "project_unreachable"),
        "{group_json}"
    );
    assert!(
        !group_warnings.iter().any(|w| w["project"] == "inp"),
        "{group_json}"
    );

    // Fix errors in `inp` and warning in `det`; `--group both` is now completely clean -> silent JSON.
    std::fs::remove_file(&bad_file).unwrap();
    let fixed_text = std::fs::read_to_string(&inp_dangling_path)
        .unwrap()
        .replace("depends: [inp-ffffff]", "depends: []");
    std::fs::write(&inp_dangling_path, fixed_text).unwrap();
    env.json(&det_code, &["edit", &det_warn_id, "--tldr", "Now set."]);
    env.cmd(nowhere.path())
        .args(["check", "--group", "both"])
        .assert()
        .success()
        .stdout("");
    env.cmd(nowhere.path())
        .args(["--pretty", "check", "--group", "both"])
        .assert()
        .success()
        .stdout("ok\n\n")
        .stderr("");

    // Also verify `--all-projects` now exits 0 (only unreachable warning remains).
    let wide_warn_only = env
        .cmd(nowhere.path())
        .args(["check", "--all-projects"])
        .output()
        .unwrap();
    assert!(wide_warn_only.status.success());
    let wide_warn_json: serde_json::Value = serde_json::from_slice(&wide_warn_only.stdout).unwrap();
    assert!(wide_warn_json["errors"].as_array().unwrap().is_empty());
    assert_eq!(wide_warn_json["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(wide_warn_json["warnings"][0]["project"], "gone");
    let _ = inp_small;

    // Unknown group errors cleanly with `unknown_group`.
    assert_eq!(
        env.fail(nowhere.path(), &["check", "--group", "nope"]),
        "unknown_group"
    );

    // `--staged` conflicts with scope flags.
    for flag in [
        &["check", "--staged", "--all-projects"][..],
        &["check", "--staged", "--project", "inp"][..],
        &["check", "--staged", "--group", "both"][..],
    ] {
        env.cmd(&inp).args(flag).assert().failure();
    }
}

#[test]
fn check_all_projects_surfaces_registry_and_unregistered_warnings() {
    let env = TestEnv::new();
    let nowhere = tempfile::tempdir().unwrap();

    // Empty registry -> `registry_empty` warning, exit 0.
    let empty_out = env
        .cmd(nowhere.path())
        .args(["check", "--all-projects"])
        .output()
        .unwrap();
    assert!(empty_out.status.success());
    let empty_json: serde_json::Value = serde_json::from_slice(&empty_out.stdout).unwrap();
    assert!(empty_json["errors"].as_array().unwrap().is_empty());
    assert_eq!(empty_json["warnings"][0]["kind"], "registry_empty");
    assert!(empty_json["warnings"][0].get("project").is_none());

    // Unregistered local project -> `project_unregistered` warning naming its prefix.
    let unreg = tempfile::tempdir().unwrap();
    std::fs::create_dir(unreg.path().join("tasks")).unwrap();
    std::fs::write(
        unreg.path().join("tasks/.config.toml"),
        "prefix = \"unreg\"\nstage = \"experimental\"\n",
    )
    .unwrap();
    let unreg_out = env
        .cmd(unreg.path())
        .args(["check", "--all-projects"])
        .output()
        .unwrap();
    assert!(unreg_out.status.success());
    let unreg_json: serde_json::Value = serde_json::from_slice(&unreg_out.stdout).unwrap();
    let warnings = unreg_json["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w["kind"] == "project_unregistered" && w["project"] == "unreg"),
        "{unreg_json}"
    );
}
