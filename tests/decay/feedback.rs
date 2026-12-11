//! `tasks feedback` on a report that recurs after its task decayed: the decayed task is
//! revived and the recurrence lands on it (§7 of the task lifetimes design).

use crate::common::decayed::{DECAYED_AT, receipt};
use crate::common::{TestEnv, feedback_env, id_of};
use serde_json::Value;
use std::path::Path;

const SUMMARY: &str = "The listing is slow on big projects";

/// Writes a feedback record titled `title` with `status`; a decayed one carries the tag
/// and a receipt stamped at its `closed`.
fn feedback_record(dir: &Path, id: &str, status: &str, decayed: bool, title: &str) {
    let closed = if matches!(status, "done" | "dropped") {
        format!("closed: {DECAYED_AT}\n")
    } else {
        String::new()
    };
    let tags = if decayed {
        "feedback, decayed"
    } else {
        "feedback"
    };
    let mut text = format!(
        "---\nid: {id}\ntitle: {title}\nstatus: {status}\npriority: 2\n\
created: 2026-09-01T00:00:00Z\nupdated: {DECAYED_AT}\n{closed}depends: []\ntags: [{tags}]\n---\n\n\
## Notes\n\n- 2026-09-01T00:00:00Z (add): created\n"
    );
    if decayed {
        text.push_str(&format!("- {DECAYED_AT} (decay): {}\n", receipt("todo")));
    }
    std::fs::write(dir.join(format!("tasks/{id}.md")), text).unwrap();
}

fn report(env: &TestEnv, reporter: &Path, extra: &[&str]) -> Value {
    let mut args = vec![
        "feedback",
        "--project",
        "tasks",
        SUMMARY,
        "--category",
        "friction",
    ];
    args.extend_from_slice(extra);
    env.json(reporter, &args)
}

fn report_error(env: &TestEnv, reporter: &Path, extra: &[&str]) -> Value {
    let mut args = vec![
        "feedback",
        "--project",
        "tasks",
        SUMMARY,
        "--category",
        "friction",
    ];
    args.extend_from_slice(extra);
    let out = env.cmd(reporter).args(&args).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].clone()
}

fn show(env: &TestEnv, dir: &Path, id: &str) -> Value {
    env.json(dir, &["show", id])["task"].clone()
}

fn open_ids(env: &TestEnv, dir: &Path) -> Vec<String> {
    env.json(dir, &["list"])["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_matching_report_revives_a_decayed_feedback_task_and_records_the_recurrence() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", true, SUMMARY);
    let out = report(&env, &reporter, &[]);
    assert_eq!(out["action"], "recurred", "{out}");
    assert_eq!(id_of(out.clone()), "tasks-000001");
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("revived tasks-000001")),
        "{out}"
    );
    let task = show(&env, &target, "tasks-000001");
    assert_eq!(task["status"], "todo", "{task}");
    let texts: Vec<&str> = task["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().unwrap())
        .collect();
    let revived = texts.iter().position(|t| *t == "revived").unwrap();
    let recurred = texts
        .iter()
        .position(|t| t.starts_with("feedback from sci:"))
        .unwrap();
    assert!(revived < recurred, "{texts:?}");
    assert_eq!(open_ids(&env, &target), ["tasks-000001"]);
}

#[test]
fn an_open_match_still_wins_over_a_decayed_one() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", true, SUMMARY);
    feedback_record(&target, "tasks-000002", "todo", false, SUMMARY);
    let out = report(&env, &reporter, &[]);
    assert_eq!(out["action"], "recurred", "{out}");
    assert_eq!(id_of(out), "tasks-000002");
    assert_eq!(show(&env, &target, "tasks-000001")["status"], "dropped");
}

#[test]
fn two_decayed_matches_are_ambiguous() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", true, SUMMARY);
    feedback_record(&target, "tasks-000002", "dropped", true, SUMMARY);
    let error = report_error(&env, &reporter, &[]);
    assert_eq!(error["kind"], "ambiguous", "{error}");
    assert_eq!(show(&env, &target, "tasks-000001")["status"], "dropped");
    assert_eq!(show(&env, &target, "tasks-000002")["status"], "dropped");
}

#[test]
fn recur_on_a_decayed_task_revives_it() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", true, "An older wording");
    let out = report(&env, &reporter, &["--recur", "tasks-000001"]);
    assert_eq!(out["action"], "recurred", "{out}");
    assert_eq!(show(&env, &target, "tasks-000001")["status"], "todo");
}

#[test]
fn recur_on_a_deliberately_dropped_task_still_refuses() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", false, SUMMARY);
    let error = report_error(&env, &reporter, &["--recur", "tasks-000001"]);
    assert_eq!(error["kind"], "validation", "{error}");
    assert_eq!(show(&env, &target, "tasks-000001")["status"], "dropped");
}

#[test]
fn new_files_a_new_task_beside_a_decayed_match() {
    let (env, target, reporter) = feedback_env();
    feedback_record(&target, "tasks-000001", "dropped", true, SUMMARY);
    let out = report(&env, &reporter, &["--new"]);
    assert_eq!(out["action"], "created", "{out}");
    assert_ne!(id_of(out), "tasks-000001");
    assert_eq!(show(&env, &target, "tasks-000001")["status"], "dropped");
}

#[test]
fn a_recurrence_that_also_revives_its_parent_is_one_commit_not_titled_by_the_parent() {
    use crate::common::decayed::plant;
    use crate::common::{accept_feedback, git};
    let (env, _ws, root) = super::projects::workspace();
    let aa = super::projects::git_project(&env, &root, "aa");
    accept_feedback(&aa, "The aa tool.");
    plant(
        &aa,
        "aa-000001",
        "dropped",
        &["decayed"],
        "",
        &[(DECAYED_AT, &receipt("todo"))],
    );
    plant(
        &aa,
        "aa-0000f3",
        "dropped",
        &["feedback", "decayed"],
        "parent: aa-000001\n",
        &[(DECAYED_AT, &receipt("todo"))],
    );
    git(&aa, &["add", "."]);
    git(
        &aa,
        &[
            "commit",
            "-qm",
            "plant a decayed report under a decayed goal",
        ],
    );
    let log = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .current_dir(&aa)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", env.home.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .args(args)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let before = log(&["rev-list", "--count", "HEAD"]);
    let out = env.json(
        &aa,
        &[
            "feedback",
            "--project",
            "aa",
            SUMMARY,
            "--category",
            "friction",
            "--recur",
            "aa-0000f3",
        ],
    );
    assert_eq!(out["action"], "recurred", "{out}");
    let after = log(&["rev-list", "--count", "HEAD"]);
    assert_eq!(
        after.trim().parse::<u32>().unwrap(),
        before.trim().parse::<u32>().unwrap() + 1,
        "{out}"
    );
    let subject = log(&["log", "-1", "--format=%s"]);
    assert!(
        subject.contains("aa-000001") && subject.contains("aa-0000f3"),
        "{subject}"
    );
    assert!(!subject.contains("Planted aa-000001"), "{subject}");
    assert_eq!(log(&["status", "--porcelain"]), "");
}
