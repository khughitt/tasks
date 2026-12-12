//! `tasks decay --apply`: each task decided again under its project's lock, written in
//! order, committed once per working tree, and reported with what it skipped (§7 of the
//! task lifetimes design).

use super::projects::*;
use crate::common::observer::{Observation, Running, event, finish, listener};
use crate::common::{TestEnv, git, git_fixture, write_claim};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;

fn apply(env: &TestEnv, dir: &Path, args: &[&str]) -> Value {
    let mut all = vec!["decay", "--apply"];
    all.extend_from_slice(args);
    env.json(dir, &all)
}

/// A decay run paused at `decay_scanned`, after its scan and selection and before its
/// first lock.
struct Paused {
    listener: UnixListener,
    child: Running,
    barrier: Observation,
}

fn paused(env: &TestEnv, dir: &Path, args: &[&str]) -> Paused {
    paused_with(env, dir, args, |_| {})
}

fn paused_with(
    env: &TestEnv,
    dir: &Path,
    args: &[&str],
    configure: impl FnOnce(&mut Command),
) -> Paused {
    let socket = dir.parent().unwrap().join("observer.sock");
    let listener = listener(&socket);
    let mut command = env.raw(dir);
    command
        .env("TASKS_RETAINED_TEST_SOCKET", &socket)
        .args(["decay", "--apply"])
        .args(args);
    configure(&mut command);
    let mut child = Running(Some(command.spawn().unwrap()));
    let barrier = event(&listener, &mut child, "decay_scanned");
    Paused {
        listener,
        child,
        barrier,
    }
}

impl Paused {
    fn resume(self) -> Value {
        self.barrier.resume();
        let out = finish(&self.listener, self.child);
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

fn git_out(dir: &Path, args: &[&str]) -> String {
    let home = tempfile::tempdir().unwrap();
    let out = git_fixture::command(home.path(), dir)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn skipped(report: &Value) -> Vec<(String, String, String)> {
    report["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap().to_string(),
                row["reason"].as_str().unwrap().to_string(),
                row["detail"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn status(env: &TestEnv, dir: &Path, id: &str) -> Value {
    env.json(dir, &["show", id])["task"]["status"].clone()
}

fn record(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("tasks/{id}.md"))
}

#[test]
fn apply_writes_the_decayed_state_and_reports_the_status_before() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(&aa, "aa-000001", "blocked", &[], "", &[]);
    let report = apply(&env, &aa, &[]);
    assert_eq!(report["applied"], true, "{report}");
    assert_eq!(ids(&report["tasks"]), ["aa-000001"]);
    assert_eq!(report["tasks"][0]["status"], "blocked");
    assert_eq!(report["skipped"], json!([]));
    let shown = env.json(&aa, &["show", "aa-000001"]);
    let task = &shown["task"];
    assert_eq!(task["status"], "dropped", "{shown}");
    assert!(task["tags"].as_array().unwrap().contains(&json!("decayed")));
    let notes = task["notes"].as_array().unwrap();
    let receipt = notes.last().unwrap();
    assert!(
        receipt["text"]
            .as_str()
            .unwrap()
            .starts_with("decayed: was blocked; class default; lifetime "),
        "{receipt}"
    );
    assert_eq!(receipt["at"], task["closed"]);
    assert!(notes.iter().all(|note| note["text"] != "dropped"));
}

#[test]
fn apply_writes_members_before_goals_and_dependents_before_prerequisites() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "parent: aa-000001\n");
    stale(&aa, "aa-000003", &[], "");
    stale(&aa, "aa-000004", &[], "depends: [aa-000003]\n");
    let report = apply(&env, &aa, &[]);
    assert_eq!(report["skipped"], json!([]), "{report}");
    let message = git_out(&aa, &["log", "-1", "--format=%B"]);
    let mut lines = message.lines();
    assert_eq!(lines.next(), Some("chore(tasks): decay 4 tasks"));
    assert_eq!(lines.next(), Some(""));
    let body: Vec<&str> = lines.flat_map(|line| line.split_whitespace()).collect();
    assert_eq!(body, ["aa-000002", "aa-000001", "aa-000004", "aa-000003"]);
}

#[test]
fn apply_commits_once_per_working_tree_and_not_where_commit_is_off() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project_committing(&env, &root, "bb", false);
    for id in ["aa-000001", "aa-000002", "aa-000003"] {
        stale(&aa, id, &[], "");
    }
    stale(&bb, "bb-000001", &[], "");
    let aa_before = git_out(&aa, &["rev-list", "--count", "HEAD"]);
    let bb_head = git_out(&bb, &["rev-parse", "HEAD"]);
    let report = apply(&env, &aa, &["--all-projects"]);
    assert_eq!(
        ids(&report["tasks"]),
        ["aa-000001", "aa-000002", "aa-000003", "bb-000001"],
        "{report}"
    );
    let aa_after = git_out(&aa, &["rev-list", "--count", "HEAD"]);
    assert_eq!(
        aa_after.trim().parse::<u32>().unwrap(),
        aa_before.trim().parse::<u32>().unwrap() + 1
    );
    assert_eq!(
        git_out(&aa, &["log", "-1", "--format=%B"]).trim_end(),
        "chore(tasks): decay 3 tasks\n\naa-000001 aa-000002 aa-000003"
    );
    assert_eq!(git_out(&aa, &["status", "--porcelain"]), "");
    assert_eq!(git_out(&bb, &["rev-parse", "HEAD"]), bb_head);
    assert_eq!(status(&env, &bb, "bb-000001"), "dropped");
}

#[test]
fn a_second_apply_right_after_writes_nothing() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    assert_eq!(ids(&apply(&env, &aa, &[])["tasks"]), ["aa-000001"]);
    let head = git_out(&aa, &["rev-parse", "HEAD"]);
    let again = apply(&env, &aa, &[]);
    assert_eq!(again["tasks"], json!([]), "{again}");
    assert_eq!(again["skipped"], json!([]));
    assert_eq!(git_out(&aa, &["rev-parse", "HEAD"]), head);
}

#[test]
fn apply_refuses_with_an_unreachable_project() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let gone = git_project(&env, &root, "gone");
    stale(&aa, "aa-000001", &[], "");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    let before = std::fs::read(record(&aa, "aa-000001")).unwrap();
    let out = env.cmd(&aa).args(["decay", "--apply"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "validation", "{error}");
    assert!(error["error"].to_string().contains("gone"), "{error}");
    assert_eq!(std::fs::read(record(&aa, "aa-000001")).unwrap(), before);
}

#[test]
fn apply_commits_and_reports_when_one_project_cannot_be_written() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    stale(&aa, "aa-000001", &[], "");
    stale(&bb, "bb-000001", &[], "");
    let stopped = env
        .raw(&bb)
        .env("TASKS_RENAME_STOP_AFTER", "inventory")
        .args(["rename", "bb", "bc"])
        .output()
        .unwrap();
    assert!(stopped.status.success(), "{stopped:?}");
    let before = std::fs::read(record(&bb, "bb-000001")).unwrap();
    let out = env
        .cmd(&aa)
        .args(["decay", "--apply", "--all-projects"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ids(&report["tasks"]), ["aa-000001"], "{report}");
    let skips = skipped(&report);
    assert_eq!(skips.len(), 1, "{report}");
    assert_eq!(
        (skips[0].0.as_str(), skips[0].1.as_str()),
        ("bb-000001", "refused")
    );
    assert!(skips[0].2.contains("unfinished"), "{report}");
    assert_eq!(status(&env, &aa, "aa-000001"), "dropped");
    assert_eq!(git_out(&aa, &["status", "--porcelain"]), "");
    assert_eq!(std::fs::read(record(&bb, "bb-000001")).unwrap(), before);
}

#[test]
fn apply_leaves_a_task_with_a_staged_only_handoff_untouched() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    let holder = crate::common::id_of(env.json(&sci, &["add", "Holder", "--tldr", "Holds"]));
    let holder = record(&sci, &holder);
    let clean = std::fs::read_to_string(&holder).unwrap();
    let staged = format!(
        "{clean}- 2026-11-18T00:00:01Z (fixture): retained: {}\n",
        kept(".worktrees/staged-only", "task:sci-000001")
    );
    std::fs::write(&holder, &staged).unwrap();
    git(&sci, &["add", "tasks"]);
    std::fs::write(&holder, &clean).unwrap();
    let before = std::fs::read(record(&sci, "sci-000001")).unwrap();

    let report = apply(&env, &sci, &[]);
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        report["exempt"],
        json!([{"id": "sci-000001", "reason": "retained"}])
    );
    assert_eq!(std::fs::read(record(&sci, "sci-000001")).unwrap(), before);
}

#[test]
fn apply_skips_a_task_whose_handoff_is_committed_after_the_scan() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    stale(&sci, "sci-000002", &[], "");
    let run = paused(&env, &sci, &[]);
    let handoff = format!("retained: {}", kept(".worktrees/late", "task:sci-000001"));
    plant(&sci, "sci-000003", "done", &[], "", &[(PLANTED, &handoff)]);
    let report = run.resume();
    assert_eq!(ids(&report["tasks"]), ["sci-000002"], "{report}");
    assert_eq!(
        skipped(&report),
        [(
            "sci-000001".to_string(),
            "changed".to_string(),
            "exempt: retained".to_string()
        )]
    );
    assert_eq!(status(&env, &sci, "sci-000001"), "todo");
}

#[test]
fn apply_shares_committed_discovery_and_rechecks_a_late_staged_handoff() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    stale(&sci, "sci-000002", &[], "");
    let holder = crate::common::id_of(env.json(&sci, &["add", "Holder", "--tldr", "Holds"]));
    let holder = record(&sci, &holder);
    let clean = std::fs::read_to_string(&holder).unwrap();

    let socket = root.join("observer.sock");
    let listener = listener(&socket);
    let mut child = Running(Some(
        env.raw(&sci)
            .env("TASKS_RETAINED_TEST_SOCKET", &socket)
            .args(["decay", "--apply"])
            .spawn()
            .unwrap(),
    ));
    let first = event(&listener, &mut child, "decay_scanned");
    let staged = format!(
        "{clean}- 2026-11-18T00:00:01Z (fixture): retained: {}\n",
        kept(".worktrees/late-index", "task:sci-000002")
    );
    std::fs::write(&holder, staged).unwrap();
    git(&sci, &["add", "tasks"]);
    std::fs::write(&holder, clean).unwrap();
    first.resume();

    let mut discovery_reads = 0;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !child.finished() {
        match listener.accept() {
            Ok((stream, _)) => {
                let frame = crate::common::observer::read(stream);
                if frame.value["event"] == "git_start"
                    && frame.value["phase"]
                        .as_str()
                        .unwrap()
                        .contains("\"source\":\"stream\"")
                {
                    discovery_reads += 1;
                }
                frame.resume();
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(std::time::Instant::now() < deadline, "apply timed out");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(err) => panic!("observer: {err}"),
        }
    }
    let out = child.output();
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(ids(&report["tasks"]), ["sci-000001"], "{report}");
    assert_eq!(skipped(&report)[0].0, "sci-000002");
    assert_eq!(skipped(&report)[0].2, "exempt: retained");
    assert_eq!(
        discovery_reads, 2,
        "only live scans should need readers after selection"
    );
}

#[test]
fn apply_skips_if_git_replacements_appear_during_cached_custody() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    let holder = crate::common::id_of(env.json(&sci, &["add", "Holder", "--tldr", "Holds"]));
    let holder = record(&sci, &holder);
    let clean = std::fs::read_to_string(&holder).unwrap();
    let replacement = root.join("replacement");
    std::fs::write(
        &replacement,
        format!(
            "{clean}- 2026-11-18T00:00:01Z (fixture): retained: {}\n",
            kept(".worktrees/replacement", "task:sci-000001")
        ),
    )
    .unwrap();
    let original = git_out(&sci, &["hash-object", holder.to_str().unwrap()]);
    let replacement = git_out(&sci, &["hash-object", "-w", replacement.to_str().unwrap()]);
    let armed = root.join("armed");
    let git_wrapper = env.fake_bin().join("git");
    std::fs::write(
        &git_wrapper,
        r#"#!/bin/sh
set -eu
if [ "$*" = '--literal-pathspecs for-each-ref --format=%(refname) refs/replace/' ] &&
   [ -f "$TEST_CUSTODY_ARMED" ]; then
    PATH="$TEST_CUSTODY_SYSTEM_PATH" git "$@"
    PATH="$TEST_CUSTODY_SYSTEM_PATH" git replace "$TEST_CUSTODY_ORIGINAL" "$TEST_CUSTODY_REPLACEMENT"
    rm "$TEST_CUSTODY_ARMED"
    exit
fi
PATH="$TEST_CUSTODY_SYSTEM_PATH" exec git "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&git_wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = paused_with(&env, &sci, &[], |command| {
        let wrapped_path = command
            .get_envs()
            .find_map(|(name, value)| (name == "PATH").then(|| value.unwrap().to_owned()))
            .unwrap();
        let system_path = std::env::join_paths(
            std::env::split_paths(&wrapped_path).filter(|path| path != &env.fake_bin()),
        )
        .unwrap();
        command
            .env("TEST_CUSTODY_SYSTEM_PATH", system_path)
            .env("TEST_CUSTODY_ORIGINAL", original.trim())
            .env("TEST_CUSTODY_REPLACEMENT", replacement.trim())
            .env("TEST_CUSTODY_ARMED", &armed);
    });
    std::fs::write(&armed, "").unwrap();
    let report = run.resume();
    assert!(
        !armed.exists(),
        "the Git probe did not install the replacement"
    );
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        skipped(&report),
        [(
            "sci-000001".into(),
            "changed".into(),
            "exempt: retained".into(),
        )]
    );
    std::fs::remove_file(git_wrapper).unwrap();
    assert_eq!(status(&env, &sci, "sci-000001"), "todo");
}

#[test]
fn apply_skips_a_task_noted_after_the_scan() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "");
    let run = paused(&env, &aa, &[]);
    env.json(&aa, &["note", "aa-000001", "Still wanted"]);
    let report = run.resume();
    assert_eq!(ids(&report["tasks"]), ["aa-000002"], "{report}");
    assert_eq!(
        skipped(&report),
        [(
            "aa-000001".to_string(),
            "changed".to_string(),
            "within its lifetime".to_string()
        )]
    );
    assert_eq!(status(&env, &aa, "aa-000001"), "todo");
}

#[test]
fn apply_skips_a_task_whose_parent_was_noted_after_the_scan() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "parent: aa-000001\n");
    let run = paused(&env, &aa, &[]);
    env.json(&aa, &["note", "aa-000001", "Still wanted"]);
    let report = run.resume();
    assert_eq!(report["tasks"], json!([]), "{report}");
    let skips = skipped(&report);
    assert_eq!(
        skips[0],
        (
            "aa-000001".to_string(),
            "member_skipped".to_string(),
            "member aa-000002 was skipped".to_string()
        ),
        "{report}"
    );
    assert_eq!(
        (
            skips[1].0.as_str(),
            skips[1].1.as_str(),
            skips[1].2.as_str()
        ),
        ("aa-000002", "changed", "within its lifetime")
    );
}

#[test]
fn apply_rereads_a_prerequisite_in_another_project_noted_after_the_scan() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    stale(&aa, "aa-000001", &[], "depends: [bb-000001]\n");
    stale(&bb, "bb-000001", &[], "");
    let run = paused(&env, &aa, &[]);
    env.json(&bb, &["note", "bb-000001", "Still wanted"]);
    let report = run.resume();
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        skipped(&report),
        [(
            "aa-000001".to_string(),
            "changed".to_string(),
            "within its lifetime".to_string()
        )]
    );
}

#[test]
fn apply_holds_a_prerequisite_whose_dependent_was_skipped() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "depends: [aa-000001]\n");
    let run = paused(&env, &aa, &[]);
    env.json(&aa, &["edit", "aa-000002", "--tag", "keep"]);
    let report = run.resume();
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        skipped(&report),
        [
            (
                "aa-000001".to_string(),
                "changed".to_string(),
                "held by dependent aa-000002".to_string()
            ),
            (
                "aa-000002".to_string(),
                "changed".to_string(),
                "exempt: keep".to_string()
            ),
        ]
    );
}

#[test]
fn apply_skips_a_goal_whose_member_was_skipped() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "parent: aa-000001\n");
    stale(&aa, "aa-000003", &[], "parent: aa-000001\n");
    let run = paused(&env, &aa, &[]);
    env.json(&aa, &["edit", "aa-000003", "--tag", "keep"]);
    let report = run.resume();
    assert_eq!(ids(&report["tasks"]), ["aa-000002"], "{report}");
    assert_eq!(
        skipped(&report),
        [
            (
                "aa-000001".to_string(),
                "member_skipped".to_string(),
                "member aa-000003 was skipped".to_string()
            ),
            (
                "aa-000003".to_string(),
                "changed".to_string(),
                "exempt: keep".to_string()
            ),
        ]
    );
    assert_eq!(status(&env, &aa, "aa-000001"), "todo");
}

#[test]
fn apply_refuses_a_task_claimed_after_the_scan() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "");
    let run = paused(&env, &aa, &[]);
    write_claim(&env, "aa", "aa-000001", "elsewhere", true);
    let report = run.resume();
    assert_eq!(ids(&report["tasks"]), ["aa-000002"], "{report}");
    let skips = skipped(&report);
    assert_eq!(skips.len(), 1, "{report}");
    assert_eq!(
        (skips[0].0.as_str(), skips[0].1.as_str()),
        ("aa-000001", "refused")
    );
    assert_eq!(status(&env, &aa, "aa-000001"), "todo");
}

#[test]
fn a_decayed_task_leaves_the_working_views_and_lists_as_decayed() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &["keep"], "");
    let seen = |args: &[&str]| -> bool {
        let out = env.json(&aa, args);
        let rows = if out["tasks"].is_array() {
            out["tasks"].clone()
        } else {
            json!([out["task"].clone()])
        };
        rows.as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "aa-000001")
    };
    assert!(seen(&["ready"]));
    assert!(seen(&["list"]));
    apply(&env, &aa, &[]);
    assert!(!seen(&["ready"]));
    assert!(!seen(&["next"]));
    assert!(!seen(&["sample"]));
    assert!(!seen(&["list", "--needs-review"]));
    assert!(!seen(&["list"]));
    assert!(seen(&["list", "--status", "dropped", "--tag", "decayed"]));
}
