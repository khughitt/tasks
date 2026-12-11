//! `tasks revive`: a decayed task back to the status it decayed from, with the decayed
//! ancestors and prerequisites it needs, the whole set checked before any write (§7 of
//! the task lifetimes design, Ruling 3).

use super::projects::*;
use crate::common::decayed::{DECAYED_AT, receipt};
use crate::common::{TestEnv, git, git_fixture};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Plants a record decayed from `was` and commits it.
fn decayed(dir: &Path, id: &str, was: &str, frontmatter: &str) {
    crate::common::decayed::plant_decayed(dir, id, was, frontmatter);
    git(dir, &["add", "tasks"]);
    git(dir, &["commit", "-qm", &format!("plant {id}")]);
}

fn revive(env: &TestEnv, dir: &Path, ids: &[&str]) -> Value {
    let mut all = vec!["revive"];
    all.extend_from_slice(ids);
    env.json(dir, &all)
}

/// The run's error on stderr, with exit 1.
fn refused(env: &TestEnv, dir: &Path, ids: &[&str]) -> Value {
    let mut all = vec!["revive"];
    all.extend_from_slice(ids);
    let out = env.cmd(dir).args(&all).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].clone()
}

fn rows(report: &Value) -> Vec<(String, String, String)> {
    report["revived"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["id"].as_str().unwrap().to_string(),
                row["status"].as_str().unwrap().to_string(),
                row["reason"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn row(id: &str, status: &str, reason: &str) -> (String, String, String) {
    (id.into(), status.into(), reason.into())
}

fn task(env: &TestEnv, dir: &Path, id: &str) -> Value {
    env.json(dir, &["show", id])["task"].clone()
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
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

fn warns(report: &Value, needle: &str) -> bool {
    report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|w| w.as_str().unwrap().contains(needle))
}

#[test]
fn decay_then_revive_returns_each_status_with_its_notes_kept() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    for (id, status) in [
        ("aa-000001", "idea"),
        ("aa-000002", "todo"),
        ("aa-000003", "blocked"),
    ] {
        plant(&aa, id, status, &[], "", &[(PLANTED, "Earlier thought")]);
    }
    let before: Vec<usize> = ["aa-000001", "aa-000002", "aa-000003"]
        .iter()
        .map(|id| task(&env, &aa, id)["notes"].as_array().unwrap().len())
        .collect();
    let decay = env.json(&aa, &["decay", "--apply"]);
    assert_eq!(decay["tasks"].as_array().unwrap().len(), 3, "{decay}");

    let report = revive(&env, &aa, &["aa-000001", "aa-000002", "aa-000003"]);
    assert_eq!(
        rows(&report),
        [
            row("aa-000001", "idea", "requested"),
            row("aa-000002", "todo", "requested"),
            row("aa-000003", "blocked", "requested"),
        ]
    );
    assert_eq!(report["left_decayed"], json!([]));
    for (n, (id, status)) in [
        ("aa-000001", "idea"),
        ("aa-000002", "todo"),
        ("aa-000003", "blocked"),
    ]
    .into_iter()
    .enumerate()
    {
        let shown = task(&env, &aa, id);
        assert_eq!(shown["status"], status, "{shown}");
        assert!(shown.get("closed").is_none(), "{shown}");
        assert!(
            !shown["tags"]
                .as_array()
                .is_some_and(|t| t.contains(&json!("decayed")))
        );
        let notes = shown["notes"].as_array().unwrap();
        assert_eq!(notes.len(), before[n] + 2, "{shown}");
        assert!(notes.iter().any(|note| note["text"] == "Earlier thought"));
        assert_eq!(notes.last().unwrap()["text"], "revived");
    }
    assert_eq!(task(&env, &aa, "aa-000001")["reviewed"], json!(false));
    assert_eq!(git_out(&aa, &["status", "--porcelain"]), "");
    assert!(git_out(&aa, &["log", "-1", "--format=%s"]).starts_with("chore(tasks): revive"));
}

#[test]
fn blocked_task_revives_to_blocked_after_a_planted_todo_receipt() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(&aa, "aa-000001", "blocked", &[], "", &[]);
    env.json(&aa, &["decay", "--apply"]);
    let forged = receipt("todo");
    let kind = env.fail(&aa, &["note", "aa-000001", &forged]);
    assert_eq!(kind, "reserved_note");
    // Planted by hand with another stamp, it is not a standing receipt.
    let path = aa.join("tasks/aa-000001.md");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("- 2026-11-02T00:00:00Z (hand): {forged}\n"));
    std::fs::write(&path, text).unwrap();
    git(&aa, &["commit", "-qam", "hand edit"]);
    let report = revive(&env, &aa, &["aa-000001"]);
    assert_eq!(rows(&report), [row("aa-000001", "blocked", "requested")]);
}

#[test]
fn revive_refuses_two_standing_receipts_and_writes_nothing() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(
        &aa,
        "aa-000001",
        "dropped",
        &["decayed"],
        "",
        &[
            (DECAYED_AT, &receipt("todo")),
            (DECAYED_AT, &receipt("blocked")),
        ],
    );
    let before = files(&aa.join("tasks"));
    let error = refused(&env, &aa, &["aa-000001"]);
    assert_eq!(error["kind"], "validation");
    let message = error["message"].as_str().unwrap_or_default().to_string() + &error.to_string();
    assert!(message.contains("2 standing receipts"), "{error}");
    assert!(
        message.contains("tasks edit aa-000001 --rm-tag decayed"),
        "{error}"
    );
    assert_eq!(files(&aa.join("tasks")), before);
}

#[test]
fn a_decayed_task_with_its_receipt_removed_refuses() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(&aa, "aa-000001", "dropped", &["decayed"], "", &[]);
    let error = refused(&env, &aa, &["aa-000001"]);
    assert!(error.to_string().contains("no standing receipt"), "{error}");
    assert_eq!(task(&env, &aa, "aa-000001")["status"], "dropped");
}

#[test]
fn a_done_id_refuses_and_points_to_a_reopen() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(&aa, "aa-000001", "done", &[], "", &[]);
    let error = refused(&env, &aa, &["aa-000001"]);
    assert!(
        error
            .to_string()
            .contains("tasks edit aa-000001 --status todo"),
        "{error}"
    );
}

#[test]
fn a_child_revives_with_its_decayed_parent_and_grandparent() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &[], "parent: aa-000001\n");
    stale(&aa, "aa-000003", &[], "parent: aa-000002\n");
    stale(&aa, "aa-000004", &[], "parent: aa-000002\n");
    env.json(&aa, &["decay", "--apply"]);
    let report = revive(&env, &aa, &["aa-000003"]);
    assert_eq!(
        rows(&report),
        [
            row("aa-000001", "todo", "ancestor"),
            row("aa-000002", "todo", "ancestor"),
            row("aa-000003", "todo", "requested"),
        ]
    );
    assert_eq!(
        report["left_decayed"],
        json!([{"id": "aa-000004", "parent": "aa-000002"}])
    );
}

#[test]
fn a_task_revives_with_its_decayed_prerequisite_in_another_project_and_that_ones_parent() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    decayed(&aa, "aa-000001", "todo", "depends: [bb-000002]\n");
    decayed(&bb, "bb-000001", "todo", "");
    decayed(&bb, "bb-000002", "blocked", "parent: bb-000001\n");
    let report = revive(&env, &aa, &["aa-000001"]);
    assert_eq!(
        rows(&report),
        [
            row("aa-000001", "todo", "requested"),
            row("bb-000001", "todo", "ancestor"),
            row("bb-000002", "blocked", "prerequisite"),
        ]
    );
    assert_eq!(git_out(&bb, &["status", "--porcelain"]), "");
}

#[test]
fn a_named_open_id_is_passed_over_with_a_warning() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    decayed(&aa, "aa-000001", "todo", "");
    plant(&aa, "aa-000002", "todo", &[], "parent: aa-000001\n", &[]);
    let report = revive(&env, &aa, &["aa-000002"]);
    assert_eq!(rows(&report), [row("aa-000001", "todo", "ancestor")]);
    assert!(warns(&report, "aa-000002 is already open"), "{report}");
}

#[test]
fn a_force_completed_parent_stays_done_with_a_warning() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    plant(&aa, "aa-000001", "done", &[], "", &[]);
    decayed(&aa, "aa-000002", "todo", "parent: aa-000001\n");
    let report = revive(&env, &aa, &["aa-000002"]);
    assert_eq!(rows(&report), [row("aa-000002", "todo", "requested")]);
    assert!(
        warns(&report, "aa-000001 is closed and not decayed"),
        "{report}"
    );
    assert_eq!(task(&env, &aa, "aa-000001")["status"], "done");
    let check = env.check(&aa);
    let kinds: Vec<&str> = check["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"open_child_of_closed_parent"), "{check}");
}

#[test]
fn a_goal_revived_alone_lists_its_decayed_children_and_cannot_complete_over_them() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    decayed(&aa, "aa-000001", "todo", "");
    decayed(&aa, "aa-000002", "todo", "parent: aa-000001\n");
    let report = revive(&env, &aa, &["aa-000001"]);
    assert_eq!(rows(&report), [row("aa-000001", "todo", "requested")]);
    assert_eq!(
        report["left_decayed"],
        json!([{"id": "aa-000002", "parent": "aa-000001"}])
    );
    let out = env
        .cmd(&aa)
        .args(["done", "aa-000001", "Finished"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(task(&env, &aa, "aa-000001")["status"], "todo");
}

#[test]
fn a_member_in_a_retired_project_refuses_the_whole_call() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    decayed(&aa, "aa-000001", "todo", "depends: [bb-000001]\n");
    decayed(&bb, "bb-000001", "todo", "");
    env.json(&bb, &["retire", "--reason", "paused"]);
    let before = files(&aa.join("tasks"));
    let error = refused(&env, &aa, &["aa-000001"]);
    assert!(error.to_string().contains("tasks unretire"), "{error}");
    assert_eq!(files(&aa.join("tasks")), before);
}

#[test]
fn a_goal_that_depends_on_its_own_child_restores_goal_then_child() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    decayed(&aa, "aa-000002", "todo", "depends: [aa-000001]\n");
    decayed(&aa, "aa-000001", "todo", "parent: aa-000002\n");
    let report = revive(&env, &aa, &["aa-000002"]);
    assert_eq!(
        rows(&report),
        [
            row("aa-000002", "todo", "requested"),
            row("aa-000001", "todo", "prerequisite"),
        ]
    );
    let body = git_out(&aa, &["log", "-1", "--format=%s"]);
    assert!(body.contains("aa-000002"), "{body}");
}

/// Leaves `prefix`'s rename to `target` unfinished after its inventory, which freezes the
/// project's writes; returns the inventory to remove.
fn freeze(env: &TestEnv, dir: &Path, prefix: &str, target: &str) -> PathBuf {
    let stopped = env
        .raw(dir)
        .env("TASKS_RENAME_STOP_AFTER", "inventory")
        .args(["rename", prefix, target])
        .output()
        .unwrap();
    assert!(stopped.status.success(), "{stopped:?}");
    env.home
        .path()
        .join(format!(".local/state/tasks/rename/{prefix}.toml"))
}

#[test]
fn a_failed_second_write_names_both_ids_and_the_rerun_finishes() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    decayed(&aa, "aa-000001", "todo", "depends: [bb-000001]\n");
    decayed(&bb, "bb-000001", "todo", "");
    let inventory = freeze(&env, &bb, "bb", "bc");
    let error = refused(&env, &aa, &["aa-000001"]);
    let text = error.to_string();
    assert!(text.contains("bb-000001 was not revived"), "{error}");
    assert!(text.contains("already revived: aa-000001;"), "{error}");
    assert_eq!(task(&env, &aa, "aa-000001")["status"], "todo");
    assert_eq!(git_out(&aa, &["status", "--porcelain"]), "");
    assert_eq!(task(&env, &bb, "bb-000001")["status"], "dropped");

    std::fs::remove_file(inventory).unwrap();
    let report = revive(&env, &aa, &["aa-000001"]);
    assert_eq!(rows(&report), [row("bb-000001", "todo", "prerequisite")]);
    assert!(warns(&report, "aa-000001 is already open"), "{report}");
}

#[test]
fn a_failed_revive_keeps_its_warnings_and_claims_no_commit_it_did_not_make() {
    let (env, _ws, root) = workspace();
    let aa = git_project_committing(&env, &root, "aa", false);
    let bb = git_project(&env, &root, "bb");
    decayed(&aa, "aa-000001", "todo", "depends: [bb-000001]\n");
    plant(&aa, "aa-000002", "todo", &[], "", &[]);
    decayed(&bb, "bb-000001", "todo", "");
    let _inventory = freeze(&env, &bb, "bb", "bc");
    let error = refused(&env, &aa, &["aa-000001", "aa-000002"]);
    let text = error.to_string();
    assert!(text.contains("bb-000001 was not revived"), "{error}");
    assert!(text.contains("already revived: aa-000001;"), "{error}");
    assert!(!text.contains("committed"), "{error}");
    assert!(
        text.contains("warnings: aa-000002 is already open; it was not written"),
        "{error}"
    );
    assert_eq!(task(&env, &aa, "aa-000001")["status"], "todo");
    assert!(
        git_out(&aa, &["status", "--porcelain"]).contains("aa-000001"),
        "the record stays uncommitted where commits are off"
    );
}

#[test]
fn second_revive_restores_the_rest_of_a_chain() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let zz = git_project(&env, &root, "zz");
    decayed(&aa, "aa-000001", "todo", "depends: [aa-000002]\n");
    decayed(&aa, "aa-000002", "todo", "depends: [zz-000001]\n");
    decayed(&zz, "zz-000001", "blocked", "");
    let inventory = freeze(&env, &zz, "zz", "zy");
    let error = refused(&env, &aa, &["aa-000001"]);
    let text = error.to_string();
    assert!(text.contains("zz-000001 was not revived"), "{error}");
    assert!(
        text.contains("already revived: aa-000001, aa-000002;"),
        "{error}"
    );

    std::fs::remove_file(inventory).unwrap();
    let report = revive(&env, &aa, &["aa-000001"]);
    assert_eq!(rows(&report), [row("zz-000001", "blocked", "prerequisite")]);
    assert!(warns(&report, "aa-000001 is already open"), "{report}");
}

#[test]
fn a_revived_tasks_clock_restarts_and_the_trend_keeps_both_events() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    env.json(&aa, &["decay", "--apply"]);
    revive(&env, &aa, &["aa-000001"]);
    let dry = env.json(&aa, &["decay"]);
    assert_eq!(dry["tasks"], json!([]), "{dry}");
    let week = dry["trend"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (week["decayed"].clone(), week["revived"].clone()),
        (json!(1), json!(1)),
        "{dry}"
    );
}
