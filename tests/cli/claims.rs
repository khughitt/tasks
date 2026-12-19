//! End-to-end CLI tests for claim lifecycle, takeover, locking, `claims`, and fenced starts.

use crate::cli_env::{
    GONE_PID, LEAK_HOST, LEAK_WORKTREE, hold_vocab, stamp, two_roots, write_detailed_claim,
};
use crate::common;
use crate::common::{
    REAP, TestEnv, as_agent, editor_script, err_detail, err_kind, git, hold_project_lock, id_of,
    reap, repo_with_worktree, set_pid_view, wait_bounded, warnings_of, write_claim,
};
use std::fs::File;
use std::time::{Duration, Instant};

#[test]
fn claim_appears_in_show_and_list_json() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    assert!(env.json(&sci, &["show", &id])["claim"].is_null());

    write_claim(&env, "sci", &id, "agent-a", true);
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["claim"]["session"], "agent-a");
    assert_eq!(v["claim"]["live"], true);
    assert_eq!(v["claim"]["worktree"], "/elsewhere");
    assert_eq!(v["claim"]["pid"], std::process::id());
    assert_eq!(
        env.json(&sci, &["list"])["tasks"][0]["claim"]["session"],
        "agent-a"
    );
}

#[test]
fn a_dead_claim_is_reported_as_not_live() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_claim(&env, "sci", &id, "ghost", false);
    assert_eq!(env.json(&sci, &["show", &id])["claim"]["live"], false);
}

#[test]
fn read_commands_do_not_take_the_mutation_lock() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let lock = env.claim_store("sci").with_file_name("sci.lock");
    // The setup add took the lock; reads must not create it again.
    std::fs::remove_file(&lock).unwrap();

    env.json(&sci, &["show", &id]);
    env.check(&sci);
    env.json(&sci, &["graph"]);
    assert!(!lock.exists(), "read commands must not create the lock");

    env.json(&sci, &["note", &id, "hello"]);
    assert!(lock.exists(), "a write command takes it");
}

#[test]
fn cleanup_retry_releases_only_entries_owned_by_this_checkout() {
    let mut env = TestEnv::new();
    for (pending, prefix) in [("claim", "sci"), ("park", "fam")] {
        let a = env.init(prefix);
        let b = env.init_forced(prefix);
        let id = id_of(env.json(&a, &["add", pending, "--every", "30d"]));
        as_agent(&env, &a, "same")
            .args(["start", &id])
            .assert()
            .success();
        as_agent(&env, &a, "same")
            .args(["done", &id])
            .assert()
            .success();
        std::fs::copy(
            a.join(format!("tasks/{id}.md")),
            b.join(format!("tasks/{id}.md")),
        )
        .unwrap();
        env.json(&a, &["edit", &id, "--status", "todo"]);
        as_agent(&env, &a, "same")
            .args(["start", &id])
            .assert()
            .success();
        if pending == "park" {
            as_agent(&env, &a, "same")
                .args(["park", &id, "continue"])
                .assert()
                .success();
        }
        let record_before = std::fs::read(b.join(format!("tasks/{id}.md"))).unwrap();
        let store_before = std::fs::read(env.claim_store(prefix)).unwrap();
        let out = as_agent(&env, &b, "same")
            .args(["done", &id])
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "validation");
        assert!(String::from_utf8_lossy(&out.stderr).contains(a.to_str().unwrap()));
        assert_eq!(
            std::fs::read(b.join(format!("tasks/{id}.md"))).unwrap(),
            record_before
        );
        assert_eq!(
            std::fs::read(env.claim_store(prefix)).unwrap(),
            store_before
        );
    }
}

#[test]
fn cleanup_retry_releases_this_checkouts_claim_without_a_second_occurrence() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    env.cmd(&sci)
        .env("CODEX_SESSION_ID", "native-a")
        .args(["start", &id])
        .assert()
        .success();
    let notes_before = env.json(&sci, &["show", &id])["task"]["notes"].clone();
    let path = sci.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("status: doing", "status: done")
            .replace("updated: ", "last_done: 2026-01-01T00:00:00Z\nupdated: "),
    )
    .unwrap();

    // The same Codex session retries: the thread id is its claim identity.
    let out = env
        .cmd(&sci)
        .env("CODEX_SESSION_ID", "native-a")
        .args(["done", &id, "landed"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        value["warnings"].to_string().contains("already completed"),
        "{value}"
    );
    assert!(
        !std::fs::read_to_string(env.claim_store("sci"))
            .unwrap()
            .contains(&id)
    );
    let file = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(file.contains("last_done: 2026-01-01T00:00:00Z"), "{file}");
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["notes"],
        notes_before
    );
    assert!(
        !file.contains("completed; next due") && !file.contains("landed"),
        "{file}"
    );
}

#[test]
fn a_live_claim_from_another_session_refuses_start() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", &id])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err_kind(&out), "claimed");
    assert!(err_detail(&out).contains("agent-a"), "{}", err_detail(&out));
}

#[test]
fn force_takeover_records_a_note_naming_the_displaced_session() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-b")
        .args(["start", "--force", &id])
        .assert()
        .success();

    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("agent-a"),
        "the takeover is recorded in the notes: {raw}"
    );
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-b"
    );
}

fn warnings_text(out: &std::process::Output) -> String {
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    warnings_of(&v).join("\n")
}

fn assert_no_machine_details(raw: &str, pid: u32) {
    for leak in [
        LEAK_HOST,
        LEAK_WORKTREE,
        &format!("pid {pid}"),
        "host ",
        "worktree ",
    ] {
        assert!(!raw.contains(leak), "the record carries {leak:?}: {raw}");
    }
}

#[test]
fn a_forced_takeover_note_names_the_session_without_machine_details() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_detailed_claim(&env, "sci", &id, "agent-a", true);

    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", "--force", &id])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = warnings_text(&out);
    let pid = std::process::id();
    for detail in [LEAK_HOST, LEAK_WORKTREE, &format!("pid {pid}")] {
        assert!(
            warnings.contains(detail),
            "the warning keeps {detail:?}: {warnings}"
        );
    }

    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("took over session agent-a (owner someone, live, forced)"),
        "{raw}"
    );
    assert_no_machine_details(&raw, pid);
    let claim = &env.json(&sci, &["show", &id])["claim"];
    assert_eq!(claim["session"], "agent-b");
    assert!(!claim["host"].as_str().unwrap().is_empty(), "{claim}");
    assert!(!claim["worktree"].as_str().unwrap().is_empty(), "{claim}");
}

#[test]
fn a_stale_takeover_note_names_the_session_without_machine_details() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_detailed_claim(&env, "sci", &id, "agent-a", false);

    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", &id])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = warnings_text(&out);
    let gone = format!("pid {GONE_PID} is gone");
    for detail in [LEAK_HOST, LEAK_WORKTREE, gone.as_str()] {
        assert!(
            warnings.contains(detail),
            "the warning keeps {detail:?}: {warnings}"
        );
    }

    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("took over session agent-a (owner someone, stale)"),
        "{raw}"
    );
    assert_no_machine_details(&raw, GONE_PID);
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-b"
    );
}

#[test]
fn unix_takeover_notes_omit_the_pid_while_warnings_keep_it() {
    for live in [true, false] {
        let mut env = TestEnv::new();
        let sci = env.init("sci");
        let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
        let pid = if live { std::process::id() } else { GONE_PID };
        let session = format!("sid:{pid}");
        write_detailed_claim(&env, "sci", &id, &session, live);

        let mut cmd = as_agent(&env, &sci, "agent-b");
        cmd.args(["start", &id]);
        if live {
            cmd.args(["--force", "--reason", "continue the work"]);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let warnings = warnings_text(&out);
        for detail in [&session, &format!("pid {pid}")] {
            assert!(warnings.contains(detail), "{warnings}");
        }

        let raw = env.read(&sci, &format!("tasks/{id}.md"));
        assert_no_machine_details(&raw, pid);
        let expected = if live {
            "took over Unix session (owner someone, live, forced); reason: continue the work"
        } else {
            "took over Unix session (owner someone, stale)"
        };
        assert!(raw.contains(expected), "{raw}");
        let shown = env.json(&sci, &["show", &id]);
        for note in shown["task"]["notes"].as_array().unwrap() {
            assert!(
                !note["text"].as_str().unwrap().contains(&pid.to_string()),
                "{note}"
            );
        }
        assert_eq!(shown["claim"]["session"], "agent-b");
    }
}

#[test]
fn a_park_over_a_stale_claim_keeps_machine_details_out_of_its_note() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_detailed_claim(&env, "sci", &id, "agent-a", false);

    let out = as_agent(&env, &sci, "agent-b")
        .args(["park", &id, "carry on"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = warnings_text(&out);
    for detail in [LEAK_HOST, LEAK_WORKTREE] {
        assert!(
            warnings.contains(detail),
            "the warning keeps {detail:?}: {warnings}"
        );
    }

    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(raw.contains("parked (waiting on agent): carry on"), "{raw}");
    assert!(!raw.contains("took over"), "{raw}");
    assert_no_machine_details(&raw, GONE_PID);
    let park = &env.json(&sci, &["show", &id])["park"];
    assert_eq!(park["session"], "agent-b");
    assert!(!park["host"].as_str().unwrap().is_empty(), "{park}");
    assert!(!park["worktree"].as_str().unwrap().is_empty(), "{park}");
}

#[test]
fn a_displaced_session_cannot_close_the_task_it_lost() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-b")
        .args(["start", "--force", &id])
        .assert()
        .success();

    for args in [
        vec!["done", &id, "landed"],
        vec!["drop", &id, "nope"],
        vec!["block", &id, "waiting"],
        vec!["edit", &id, "--status", "done"],
    ] {
        let out = as_agent(&env, &sci, "agent-a")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "A must not close via {args:?}");
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
    }
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-b"
    );
}

#[test]
fn one_checkouts_closed_copy_does_not_prune_a_live_claim() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();

    // Both branch states are established *before* the claim exists. Otherwise A's own close
    // is refused — correctly — and the test never reaches what it is about.
    env.json(&a, &["edit", &id, "--status", "done"]);
    as_agent(&env, &b, "agent-b")
        .args(["start", &id])
        .assert()
        .success();

    // `note` is the right probe from A: never refused, and it touches the store.
    as_agent(&env, &a, "agent-a")
        .args(["note", &id, "still here"])
        .assert()
        .success();

    assert_eq!(
        env.json(&b, &["show", &id])["claim"]["session"],
        "agent-b",
        "one checkout's view cannot establish that a shared claim is obsolete"
    );
}

#[test]
fn done_retries_a_failed_release_after_a_status_edit() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let store = env.claim_store("sci");

    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "continue here"])
        .assert()
        .success();
    use std::os::unix::fs::PermissionsExt;
    // The existing lock is writable, but a new atomic store temp file cannot be created.
    let state_dir = store.parent().unwrap();
    let original = std::fs::metadata(state_dir).unwrap().permissions();
    std::fs::set_permissions(state_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = as_agent(&env, &sci, "agent-a")
        .env("CODEX_SESSION_ID", "native-a")
        .args(["edit", &id, "--status", "done"])
        .output();
    std::fs::set_permissions(state_dir, original).unwrap();
    let out = out.unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        result["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&format!("run `tasks done {id}"))
        }),
        "{result}"
    );
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["status"], "done");
    assert_eq!(shown["park"]["next_step"], "continue here");
    let notes_before = shown["task"]["notes"].as_array().unwrap().clone();
    assert_eq!(notes_before.last().unwrap()["text"], "done");
    assert_eq!(
        notes_before.last().unwrap()["harness_session"],
        "codex:native-a"
    );

    // `start --force` cannot recover this: can_transition rejects done -> doing.
    let out = as_agent(&env, &sci, "agent-a")
        .args(["start", "--force", &id])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "invalid_transition");

    // The advertised status command retries the release even though the task is already done.
    as_agent(&env, &sci, "agent-a")
        .args(["done", &id, "landed"])
        .assert()
        .success();
    let shown = env.json(&sci, &["show", &id]);
    assert!(shown["claim"].is_null(), "{shown}");
    assert!(shown["park"].is_null(), "{shown}");
    assert_eq!(
        &shown["task"]["notes"].as_array().unwrap()[..notes_before.len()],
        notes_before
    );
    assert_eq!(
        shown["task"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["text"] == "done")
            .count(),
        1
    );
}

#[test]
fn a_stale_claim_is_taken_over_without_force_but_with_a_warning() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_claim(&env, "sci", &id, "dead-agent", false);

    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", &id])
        .output()
        .unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("dead-agent")),
        "taking over a stale claim names the displaced holder: {v}"
    );
}

#[test]
fn a_repeated_start_by_the_owner_keeps_the_claim() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-a"
    );
}

#[test]
fn note_fails_before_appending_when_identity_cannot_be_resolved() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let before = env.read(&sci, &format!("tasks/{id}.md"));

    // A corrupt store is the reachable version of "the heartbeat cannot proceed".
    let path = env.claim_store("sci");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "not valid toml = [").unwrap();

    let out = env.cmd(&sci).args(["note", &id, "hello"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        env.read(&sci, &format!("tasks/{id}.md")),
        before,
        "a note that reports failure must not have landed; a retry would duplicate it"
    );
}

#[test]
fn closure_force_never_authorizes_a_foreign_claim() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T"]));
    as_agent(&env, &dir, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let before = env.read(&dir, &format!("tasks/{id}.md"));
    for args in [
        vec!["done", "--force", &id],
        vec!["edit", &id, "--force", "--status", "done"],
        vec!["edit", &id, "--status", "doing"],
    ] {
        let out = as_agent(&env, &dir, "agent-b")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
    }
    let out = as_agent(&env, &dir, "agent-b")
        .args(["edit", &id, "--force", "--status", "doing"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "validation");
    let editor = editor_script(&dir, "sed -i 's/^status: doing$/status: done/' \"$1\"");
    let out = as_agent(&env, &dir, "agent-b")
        .env("EDITOR", editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), before);
    assert_eq!(
        env.json(&dir, &["show", &id])["claim"]["session"],
        "agent-a"
    );
}

#[test]
fn ordinary_locked_writes_prune_stale_claims_without_reviving_them() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let stale = id_of(env.json(&dir, &["add", "Stale"]));
    let other = id_of(env.json(&dir, &["add", "Other"]));
    for args in [
        vec!["note", stale.as_str(), "heartbeat"],
        vec!["note", other.as_str(), "unrelated"],
        vec!["edit", other.as_str(), "--title", "Edited"],
        vec!["dep", other.as_str(), "--on", stale.as_str()],
    ] {
        write_claim(&env, "sci", &stale, "dead-agent", false);
        as_agent(&env, &dir, "dead-agent")
            .args(&args)
            .assert()
            .success();
        assert!(
            env.json(&dir, &["show", &stale])["claim"].is_null(),
            "{args:?}"
        );
    }
}

#[test]
fn rejected_close_and_editor_do_not_persist_claim_intent() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dependency = id_of(env.json(&dir, &["add", "Dependency"]));
    let id = id_of(env.json(&dir, &["add", "T", "--depends", &dependency]));
    as_agent(&env, &dir, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let store = env.claim_store("sci");
    let before = std::fs::read_to_string(&store).unwrap();
    let out = as_agent(&env, &dir, "agent-a")
        .args(["done", &id])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "open_dependencies");
    assert_eq!(std::fs::read_to_string(&store).unwrap(), before);
    let editor = editor_script(
        &dir,
        &format!(
            "sed -i 's/^title: .*/title: Racer/' tasks/{dependency}.md\nsed -i 's/^status: todo$/status: doing/' \"$1\""
        ),
    );
    let out = as_agent(&env, &dir, "agent-a")
        .env("EDITOR", editor)
        .args(["edit", &dependency, "--editor"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "concurrent_modification");
    assert_eq!(std::fs::read_to_string(&store).unwrap(), before);
}

#[test]
fn closing_releases_and_unblock_does_not_acquire() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for close in ["done", "drop", "block"] {
        let id = id_of(env.json(&dir, &["add", "T"]));
        as_agent(&env, &dir, "agent-a")
            .args(["start", &id])
            .assert()
            .success();
        assert_eq!(
            env.json(&dir, &["show", &id])["claim"]["session"],
            "agent-a"
        );
        as_agent(&env, &dir, "agent-a")
            .args([close, &id])
            .assert()
            .success();
        assert!(env.json(&dir, &["show", &id])["claim"].is_null());
        if close == "block" {
            as_agent(&env, &dir, "agent-a")
                .args(["unblock", &id])
                .assert()
                .success();
            assert!(env.json(&dir, &["show", &id])["claim"].is_null());
        }
    }
}

#[test]
fn invalid_parent_does_not_persist_acquire_or_stale_pruning() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write_claim(&env, "sci", "sci-ffffff", "dead-agent", false);
    let store = env.claim_store("sci");
    let before = std::fs::read_to_string(&store).unwrap();
    let out = as_agent(&env, &dir, "agent-a")
        .args(["edit", &id, "--status", "doing", "--parent", "sci-ffffff"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "unresolvable_id");
    assert_eq!(std::fs::read_to_string(store).unwrap(), before);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "todo");
}

// Reap every child *before* asserting or unwrapping anything. A panic partway through
// leaves the children behind it running, which outlives the test and can wedge whatever
// runs next.

#[test]
fn a_write_command_waits_for_the_project_lock_and_a_read_command_does_not() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    let held = hold_project_lock(&env, "sci");

    let mut writer = env.raw(&sci);
    writer
        .args(["start", &id])
        .env("TASKS_SESSION", "agent-a")
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    let mut writing = writer.spawn().unwrap();

    // Spawned, not called synchronously: if a regression made reads take the lock, a
    // synchronous call here would deadlock against the lock this test is holding.
    let mut reader = env.raw(&sci);
    reader.args(["show", &id]);
    let mut reading = reader.spawn().unwrap();

    // Observations only — no assertions while the lock is held.
    let read_finished = wait_bounded(&mut reading, Duration::from_secs(10));
    // Timing-based, and deliberately so: this says the writer has not finished, which a
    // slow unlocked writer would also satisfy. It fails reliably against an implementation
    // that takes no lock, which is what it is for.
    let writer_still_blocked = !wait_bounded(&mut writing, Duration::from_millis(300));

    drop(held);

    let read = reap(reading, REAP);
    let wrote = reap(writing, REAP);

    assert!(
        read_finished,
        "read commands must not take the mutation lock"
    );
    assert!(
        read.expect("the read command never exited")
            .status
            .success()
    );
    let wrote = wrote.expect("the write command never exited after the lock was released");
    assert!(
        writer_still_blocked,
        "a write command must wait while the project lock is held"
    );
    assert!(
        wrote.status.success(),
        "{}",
        String::from_utf8_lossy(&wrote.stderr)
    );
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-a"
    );
}

#[test]
fn simultaneous_starts_produce_exactly_one_winner() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    // Spawn under the held lock to force contention; scheduling still determines
    // whether every child reaches acquisition before release.
    let held = hold_project_lock(&env, "sci");
    let children: Vec<_> = (0..6)
        .map(|n| {
            let mut cmd = env.raw(&sci);
            cmd.args(["start", &id])
                .env("TASKS_SESSION", format!("agent-{n}"))
                .env("TASKS_SESSION_PID", std::process::id().to_string());
            cmd.spawn().unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    drop(held);

    // Reap them all first: a panic inside the map would strand the children behind it.
    let reaped: Vec<_> = children.into_iter().map(|c| reap(c, REAP)).collect();
    assert!(
        reaped.iter().all(Option::is_some),
        "a queued start never exited"
    );
    let outs: Vec<_> = reaped.into_iter().flatten().collect();
    assert_eq!(
        outs.iter().filter(|o| o.status.success()).count(),
        1,
        "exactly one session may hold the claim"
    );
    for out in outs.iter().filter(|o| !o.status.success()) {
        assert_eq!(err_kind(out), "claimed");
    }
    assert_eq!(env.json(&sci, &["show", &id])["claim"]["live"], true);
}

#[test]
fn concurrent_claims_on_different_tasks_are_all_kept() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let ids: Vec<String> = (0..6)
        .map(|n| id_of(env.json(&sci, &["add", &format!("T{n}"), "-p", "2"])))
        .collect();

    let held = hold_project_lock(&env, "sci");
    let children: Vec<_> = ids
        .iter()
        .enumerate()
        .map(|(n, id)| {
            let mut cmd = env.raw(&sci);
            cmd.args(["start", id])
                .env("TASKS_SESSION", format!("agent-{n}"))
                .env("TASKS_SESSION_PID", std::process::id().to_string());
            cmd.spawn().unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    drop(held);

    let reaped: Vec<_> = children.into_iter().map(|c| reap(c, REAP)).collect();
    assert!(
        reaped.iter().all(Option::is_some),
        "a queued start never exited"
    );
    for out in reaped.into_iter().flatten() {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // The store is one whole file per prefix, so an unserialized writer drops the claims it
    // never read.
    for id in &ids {
        assert_eq!(
            env.json(&sci, &["show", id])["claim"]["live"],
            true,
            "{id} lost its claim to a concurrent write"
        );
    }
}

#[test]
fn concurrent_notes_and_a_status_change_lose_nothing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    let held = hold_project_lock(&env, "sci");
    let mut children: Vec<_> = (0..5)
        .map(|n| {
            let mut cmd = env.raw(&sci);
            cmd.args(["note", &id, &format!("line {n}")])
                .env("TASKS_SESSION", "agent-a")
                .env("TASKS_SESSION_PID", std::process::id().to_string());
            cmd.spawn().unwrap()
        })
        .collect();
    let mut status = env.raw(&sci);
    status
        .args(["start", &id])
        .env("TASKS_SESSION", "agent-a")
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    children.push(status.spawn().unwrap());
    std::thread::sleep(Duration::from_millis(300));
    drop(held);

    let reaped: Vec<_> = children.into_iter().map(|c| reap(c, REAP)).collect();
    assert!(
        reaped.iter().all(Option::is_some),
        "a queued write never exited"
    );
    for out in reaped.into_iter().flatten() {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    // `note` rewrites the whole markdown file, so an unserialized note clobbers whatever
    // landed between its read and its write.
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    for n in 0..5 {
        assert!(
            raw.contains(&format!("line {n}")),
            "note {n} was lost: {raw}"
        );
    }
    assert!(
        raw.contains("status: doing"),
        "the status change was lost: {raw}"
    );
}

#[test]
fn a_concurrent_edit_during_an_interactive_edit_is_rejected_and_leaks_no_claim() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    // A handshake, not a sleep: the editor announces that it is inside its unlocked window
    // and waits to be released, so the test never depends on how fast the machine is.
    let ready = sci.join("editor-ready");
    let go = sci.join("editor-go");
    let script = editor_script(
        &sci,
        &format!(
            "touch '{}'\nwhile [ ! -e '{}' ]; do sleep 0.02; done\nsed -i 's/^status: todo/status: doing/' \"$1\"",
            ready.display(),
            go.display()
        ),
    );

    let mut editing = env.raw(&sci);
    editing
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &script)
        .env("TASKS_SESSION", "agent-a")
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    let child = editing.spawn().unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready.exists() {
        if Instant::now() >= deadline {
            // Release and reap before failing, so a stuck editor cannot outlive the test.
            // Bounded, because writing `go` releases this test's handshake but cannot
            // guarantee the command exits.
            std::fs::write(&go, "").unwrap();
            reap(child, REAP);
            panic!("the editor never started");
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // The editor is holding no lock now, so this must succeed rather than block — but it is
    // spawned and bounded anyway, because if a regression made it block, a synchronous call
    // would hang here with the editor child still parked on its handshake.
    let mut noting = env.raw(&sci);
    noting
        .args(["note", &id, "landed first"])
        .env("TASKS_SESSION", "agent-b")
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    let mut noting = noting.spawn().unwrap();
    let note_finished = wait_bounded(&mut noting, REAP);

    // Release the editor whatever happened, so the child is always reaped. Bounded, because
    // the handshake is the only blocker this test controls: an editor path that kept the
    // lock and then tried to reacquire it would deadlock past the `go` file.
    std::fs::write(&go, "").unwrap();
    // Both children are reaped before anything can panic. An `expect` on the first would
    // abandon the second, leaving a live process behind for the rest of the suite.
    let edited = reap(child, REAP);
    let noted = reap(noting, REAP);

    assert!(
        note_finished,
        "the concurrent note blocked; the editor holds no lock here"
    );
    let out = edited.expect("the editor never exited after the handshake");
    let note_out = noted.expect("the concurrent note never exited");
    assert!(
        note_out.status.success(),
        "{}",
        String::from_utf8_lossy(&note_out.stderr)
    );
    assert_eq!(err_kind(&out), "concurrent_modification");
    // The editor's `transition` ran before the comparison. Because no claim is persisted
    // until `save`, the rejected edit must not have left one behind.
    assert!(
        env.json(&sci, &["show", &id])["claim"].is_null(),
        "a rejected edit acquired a claim"
    );
}

#[test]
fn a_failed_task_write_leaves_no_claim_behind() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let before = env.read(&sci, &format!("tasks/{id}.md"));

    // Read still works; `atomic_write` cannot create its temp file.
    let tasks_dir = sci.join("tasks");
    let original = std::fs::metadata(&tasks_dir).unwrap().permissions();
    std::fs::set_permissions(&tasks_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = as_agent(&env, &sci, "agent-a")
        .env("CODEX_SESSION_ID", "native-a")
        .args(["start", &id])
        .output();
    std::fs::set_permissions(&tasks_dir, original).unwrap();
    let out = out.unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), before);

    assert!(
        env.json(&sci, &["show", &id])["claim"].is_null(),
        "acquire is rolled back when the task write fails"
    );
}

#[test]
fn a_failed_takeover_restores_the_previous_owners_claim() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    let tasks_dir = sci.join("tasks");
    let original = std::fs::metadata(&tasks_dir).unwrap().permissions();
    std::fs::set_permissions(&tasks_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", "--force", &id])
        .output();
    std::fs::set_permissions(&tasks_dir, original).unwrap();
    let out = out.unwrap();
    assert_eq!(out.status.code(), Some(1));

    // Rollback restores what was there; a blanket removal would unclaim A's live work.
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "agent-a",
        "a failed takeover must not unclaim the previous holder"
    );
}

#[test]
fn a_failed_start_restores_the_displaced_park() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "continue here", "--waiting-on", "user"])
        .assert()
        .success();
    let before = std::fs::read(env.claim_store("sci")).unwrap();

    let tasks_dir = sci.join("tasks");
    let original = std::fs::metadata(&tasks_dir).unwrap().permissions();
    std::fs::set_permissions(&tasks_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = as_agent(&env, &sci, "agent-b")
        .args(["start", &id])
        .output();
    std::fs::set_permissions(&tasks_dir, original).unwrap();
    assert_eq!(out.unwrap().status.code(), Some(1));

    assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), before);
    let shown = env.json(&sci, &["show", &id]);
    assert!(shown["claim"].is_null(), "{shown}");
    assert_eq!(shown["park"]["next_step"], "continue here", "{shown}");
    assert_eq!(shown["park"]["waiting_on"], "user", "{shown}");
}

fn start_as(env: &TestEnv, dir: &std::path::Path, id: &str, session: &str) {
    env.cmd(dir)
        .env("TASKS_SESSION", session)
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["start", id])
        .assert()
        .success();
}

#[test]
fn claims_lists_a_claim_whose_task_file_the_registered_checkout_lacks() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let id = env.json(&root, &["add", "worktree only"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    start_as(&env, &root, &id, "probe-session");
    // A task created on a worktree branch has no file in the registered checkout.
    std::fs::remove_file(root.join(format!("tasks/{id}.md"))).unwrap();
    let prime = env.json(&root, &["prime", "--all-projects"]);
    assert!(prime["doing"].as_array().unwrap().is_empty());

    let out = env.json(&root, &["claims"]);
    let claims = out["claims"].as_array().unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0]["id"], id.as_str());
    assert_eq!(claims[0]["prefix"], "zz");
    assert_eq!(claims[0]["session"], "probe-session");
    assert_eq!(claims[0]["live"], true);
    assert!(claims[0]["host"].is_string());
    assert!(claims[0]["worktree"].is_string());
    assert!(out.get("warnings").is_none());
}

#[test]
fn claims_reads_the_store_of_a_project_whose_checkout_is_gone() {
    let mut env = TestEnv::new();
    let here = env.init("zz");
    let gone = env.init("yy");
    let id = env.json(&gone, &["add", "elsewhere"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    start_as(&env, &gone, &id, "probe-session");
    std::fs::remove_dir_all(&gone).unwrap();

    let out = env.json(&here, &["claims", "--all-projects"]);
    let claims = out["claims"].as_array().unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0]["id"], id.as_str());
    assert_eq!(claims[0]["prefix"], "yy");
}

#[test]
fn claims_fails_when_the_registry_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let dir = env.home.path().join(".config/tasks");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read_to_string(dir.join("projects.toml")).is_ok();
    let out = env.cmd(&root).args(["claims"]).output().unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        return;
    }
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn claims_is_empty_when_no_store_exists() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let out = env.json(&root, &["claims"]);
    assert_eq!(out, serde_json::json!({ "claims": [] }));
}

#[test]
fn claims_fails_on_a_corrupt_store() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let store = env.claim_store("zz");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "claims = [not toml").unwrap();
    assert_eq!(env.fail(&root, &["claims"]), "config");
}

#[test]
fn claims_reports_a_stale_claim_as_not_live() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let store = env.claim_store("zz");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    // No pid, seen long ago: the TTL path, stale.
    std::fs::write(
        &store,
        "[claims.\"zz-000001\"]\nowner = \"tester\"\nsession = \"old\"\nhost = \"h\"\n\
         worktree = \"/x\"\nstarted = \"2026-01-01T00:00:00Z\"\nseen = \"2026-01-01T00:00:00Z\"\n",
    )
    .unwrap();
    let out = env.json(&root, &["claims"]);
    assert_eq!(out["claims"][0]["id"], "zz-000001");
    assert_eq!(out["claims"][0]["live"], false);
}

#[test]
fn claims_agrees_with_prime_on_a_live_claim() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let id = env.json(&root, &["add", "both see it"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    start_as(&env, &root, &id, "probe-session");
    let prime = env.json(&root, &["prime", "--all-projects"]);
    let claims = env.json(&root, &["claims"]);
    assert_eq!(
        prime["doing"][0]["claim"]["live"],
        claims["claims"][0]["live"]
    );
    assert_eq!(
        prime["doing"][0]["claim"]["session"],
        claims["claims"][0]["session"]
    );
}

#[test]
fn park_foreign_claim_hints_same_worktree_continuation_and_unverifiable_release() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);

    // 1. Same-worktree foreign live claim: park refuses with `claimed` and names the
    //    explicit `start --force --reason "continued from session ..."` recovery route.
    as_agent(&env, &main, "claude-code:old-session")
        .args(["start", &id])
        .assert()
        .success();
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &id, "hand off"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_kind(&out), "claimed");
    let detail = err_detail(&out);
    let expected_takeover = format!(
        "tasks start --force {id} --reason \"continued from session claude-code:old-session\""
    );
    assert!(detail.contains(&expected_takeover), "{detail}");
    assert!(detail.contains("before retrying"), "{detail}");
    assert!(!detail.contains("before parking"), "{detail}");
    assert!(!detail.contains("tasks release"), "{detail}");

    // Running that exact takeover command followed by `park` succeeds.
    as_agent(&env, &main, "claude-code:bg-session")
        .args([
            "start",
            "--force",
            &id,
            "--reason",
            "continued from session claude-code:old-session",
        ])
        .assert()
        .success();
    as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &id, "hand off"])
        .assert()
        .success();
    let shown = env.json(&main, &["show", &id]);
    assert!(shown["claim"].is_null(), "{shown}");
    assert_eq!(
        shown["park"]["session"], "claude-code:bg-session",
        "{shown}"
    );
    assert!(
        shown["task"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["text"]
                .as_str()
                .unwrap_or_default()
                .contains("continued from session claude-code:old-session")),
        "{shown}"
    );

    // 2. Cross-worktree foreign live claim: park in `main` while `side` holds the claim
    //    emits neither the same-worktree continuation hint nor `tasks release`.
    let cross = id_of(env.json(&main, &["add", "Cross worktree", "-p", "2"]));
    std::fs::copy(
        main.join(format!("tasks/{cross}.md")),
        side.join(format!("tasks/{cross}.md")),
    )
    .unwrap();
    as_agent(&env, &side, "claude-code:other-wt")
        .args(["start", &cross])
        .assert()
        .success();
    stamp(
        &main,
        &cross,
        "2026-09-01T00:00:00Z",
        "2099-01-01T00:00:00Z",
    );
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &cross, "wrong wt"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed", "{out:?}");
    let detail = err_detail(&out);
    assert!(!detail.contains("continued from"), "{detail}");
    assert!(!detail.contains("tasks release"), "{detail}");

    // 3. Same-worktree Unix-session (`sid:<pid>`) claim: never suggests copying a raw PID
    //    into `--reason`.
    let unix = id_of(env.json(&main, &["add", "Unix holder", "-p", "2"]));
    as_agent(&env, &main, "sid:424242")
        .args(["start", &unix])
        .assert()
        .success();
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &unix, "after shell"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed", "{out:?}");
    let detail = err_detail(&out);
    assert!(
        detail.contains("--reason \"continued from Unix session\""),
        "{detail}"
    );
    assert!(
        !detail.contains("continued from session sid:424242"),
        "{detail}"
    );

    // 4. Foreign unverifiable claim: includes `tasks release` hint (plus continuation hint
    //    only when in the same worktree).
    set_pid_view(&env, "sci", &cross, "0:1");
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &cross, "unverifiable other wt"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed", "{out:?}");
    let detail = err_detail(&out);
    assert!(!detail.contains("continued from"), "{detail}");
    assert!(
        detail.contains(&format!("tasks release {cross} \"<why>\"")),
        "{detail}"
    );

    set_pid_view(&env, "sci", &unix, "0:1");
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["park", &unix, "unverifiable same wt"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed", "{out:?}");
    let detail = err_detail(&out);
    assert!(
        detail.contains("--reason \"continued from Unix session\""),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("tasks release {unix} \"<why>\"")),
        "{detail}"
    );
}

#[test]
fn foreign_claim_hints_cover_guarded_writes_start_and_ordinary_writes() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    hold_vocab(&main);
    hold_vocab(&side);

    // 1. Same-worktree foreign Live claim: non-acquisition guarded writes include the
    //    continuation hint (`before retrying`), omit `tasks release`, and leave state untouched.
    as_agent(&env, &main, "claude-code:old-session")
        .args(["start", &id])
        .assert()
        .success();
    let task_before = env.read(&main, &format!("tasks/{id}.md"));
    let claims_before = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    let expected_takeover = format!(
        "tasks start --force {id} --reason \"continued from session claude-code:old-session\""
    );

    for args in [
        vec!["done", id.as_str(), "ship it"],
        vec!["done", "--force", id.as_str(), "ship it"],
        vec!["drop", id.as_str(), "obsolete"],
        vec!["shelve", id.as_str(), "revisit", "--defer", "2030-01-01"],
        vec!["edit", id.as_str(), "--status", "done"],
        vec!["edit", id.as_str(), "--need", "quiet"],
    ] {
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
        let detail = err_detail(&out);
        assert!(detail.contains(&expected_takeover), "{args:?}: {detail}");
        assert!(detail.contains("before retrying"), "{args:?}: {detail}");
        assert!(!detail.contains("tasks release"), "{args:?}: {detail}");
    }

    for script in [
        "sed -i 's/^# /# Edited /' \"$1\"",
        "sed -i 's/^status: doing$/status: done/' \"$1\"",
    ] {
        let editor = editor_script(&main, script);
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .env("EDITOR", editor)
            .args(["edit", &id, "--editor"])
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{script}");
        let detail = err_detail(&out);
        assert!(detail.contains(&expected_takeover), "{script}: {detail}");
        assert!(detail.contains("before retrying"), "{script}: {detail}");
        assert!(detail.contains("(edit kept at "), "{script}: {detail}");
        assert!(!detail.contains("tasks release"), "{script}: {detail}");
    }

    assert_eq!(env.read(&main, &format!("tasks/{id}.md")), task_before);
    assert_eq!(
        std::fs::read_to_string(env.claim_store("sci")).unwrap(),
        claims_before
    );

    // 2. Refused transitions to Doing (`start` without `--force`, `edit --status doing` on
    //    doing or todo, and `--editor` changing todo -> doing) omit the non-start continuation
    //    hint and include `tasks release` only when the foreign claim is Unverifiable.
    for args in [
        vec!["start", id.as_str()],
        vec!["edit", id.as_str(), "--status", "doing"],
    ] {
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
        let detail = err_detail(&out);
        assert!(!detail.contains("continued from"), "{args:?}: {detail}");
        assert!(!detail.contains("tasks release"), "{args:?}: {detail}");
    }

    let todo_held = id_of(env.json(&main, &["add", "Held while todo", "-p", "2"]));
    as_agent(&env, &main, "claude-code:old-session")
        .args(["start", &todo_held])
        .assert()
        .success();
    let raw = env
        .read(&main, &format!("tasks/{todo_held}.md"))
        .replace("status: doing", "status: todo");
    std::fs::write(main.join(format!("tasks/{todo_held}.md")), raw).unwrap();

    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["edit", &todo_held, "--status", "doing"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    let detail = err_detail(&out);
    assert!(!detail.contains("continued from"), "{detail}");
    assert!(!detail.contains("tasks release"), "{detail}");

    let to_doing_editor = editor_script(&main, "sed -i 's/^status: todo$/status: doing/' \"$1\"");
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .env("EDITOR", &to_doing_editor)
        .args(["edit", &todo_held, "--editor"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    let detail = err_detail(&out);
    assert!(!detail.contains("continued from"), "{detail}");
    assert!(!detail.contains("tasks release"), "{detail}");

    set_pid_view(&env, "sci", &todo_held, "0:1");
    for (label, out) in [
        (
            "start",
            as_agent(&env, &main, "claude-code:bg-session")
                .args(["start", &todo_held])
                .output()
                .unwrap(),
        ),
        (
            "edit-status-doing-from-todo",
            as_agent(&env, &main, "claude-code:bg-session")
                .args(["edit", &todo_held, "--status", "doing"])
                .output()
                .unwrap(),
        ),
        (
            "editor-doing-from-todo",
            as_agent(&env, &main, "claude-code:bg-session")
                .env("EDITOR", &to_doing_editor)
                .args(["edit", &todo_held, "--editor"])
                .output()
                .unwrap(),
        ),
    ] {
        assert_eq!(err_kind(&out), "claimed", "{label}");
        let detail = err_detail(&out);
        assert!(!detail.contains("continued from"), "{label}: {detail}");
        assert!(
            detail.contains(&format!("tasks release {todo_held} \"<why>\"")),
            "{label}: {detail}"
        );
    }

    // Also check `edit --status doing` on an already-doing task with an Unverifiable claim.
    set_pid_view(&env, "sci", &id, "0:1");
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["edit", &id, "--status", "doing"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    let detail = err_detail(&out);
    assert!(!detail.contains("continued from"), "{detail}");
    assert!(
        detail.contains(&format!("tasks release {id} \"<why>\"")),
        "{detail}"
    );

    // Restore `id` to a Live claim for permitted ordinary writes + takeover check.
    as_agent(&env, &main, "claude-code:old-session")
        .args(["start", &id])
        .assert()
        .success();
    let claim_before_ordinary = env.json(&main, &["show", &id])["claim"].clone();

    // 3. Permitted ordinary edits and attachment writes succeed under a foreign claim
    //    without taking over or refreshing the foreign holder's claim.
    as_agent(&env, &main, "claude-code:bg-session")
        .args([
            "edit",
            &id,
            "--title",
            "Retitled while foreign claim active",
        ])
        .assert()
        .success();
    let sample = main.join("sample.txt");
    std::fs::write(&sample, "attachment payload\n").unwrap();
    as_agent(&env, &main, "claude-code:bg-session")
        .args([
            "attach",
            &id,
            sample.to_str().unwrap(),
            "--caption",
            "diagnostic log",
        ])
        .assert()
        .success();
    as_agent(&env, &main, "claude-code:bg-session")
        .args(["detach", &id, "sample.txt", "no longer needed"])
        .assert()
        .success();
    let shown_after_ordinary = env.json(&main, &["show", &id]);
    assert_eq!(
        shown_after_ordinary["task"]["title"],
        "Retitled while foreign claim active"
    );
    assert_eq!(shown_after_ordinary["claim"], claim_before_ordinary);

    // 4. Explicit takeover followed by retry of `done` succeeds and records the reason.
    as_agent(&env, &main, "claude-code:bg-session")
        .args([
            "start",
            "--force",
            &id,
            "--reason",
            "continued from session claude-code:old-session",
        ])
        .assert()
        .success();
    as_agent(&env, &main, "claude-code:bg-session")
        .args(["done", &id, "completed after continuation"])
        .assert()
        .success();
    let closed = env.json(&main, &["show", &id]);
    assert!(closed["claim"].is_null(), "{closed}");
    assert_eq!(closed["task"]["status"], "done", "{closed}");
    assert!(
        closed["task"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["text"]
                .as_str()
                .unwrap_or_default()
                .contains("continued from session claude-code:old-session")),
        "{closed}"
    );

    // 5. Cross-worktree foreign Live vs Unverifiable on `done` and `edit --need`:
    //    omits `continued from`, includes `tasks release` only when Unverifiable.
    let cross = id_of(env.json(&main, &["add", "Cross wt close", "-p", "2"]));
    std::fs::copy(
        main.join(format!("tasks/{cross}.md")),
        side.join(format!("tasks/{cross}.md")),
    )
    .unwrap();
    as_agent(&env, &side, "claude-code:other-wt")
        .args(["start", &cross])
        .assert()
        .success();
    stamp(
        &main,
        &cross,
        "2026-09-01T00:00:00Z",
        "2099-01-01T00:00:00Z",
    );
    for args in [
        vec!["done", cross.as_str(), "wrong wt"],
        vec!["edit", cross.as_str(), "--need", "quiet"],
    ] {
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
        let detail = err_detail(&out);
        assert!(!detail.contains("continued from"), "{args:?}: {detail}");
        assert!(!detail.contains("tasks release"), "{args:?}: {detail}");
    }
    set_pid_view(&env, "sci", &cross, "0:1");
    for args in [
        vec!["done", cross.as_str(), "wrong wt"],
        vec!["edit", cross.as_str(), "--need", "quiet"],
    ] {
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
        let detail = err_detail(&out);
        assert!(!detail.contains("continued from"), "{args:?}: {detail}");
        assert!(
            detail.contains(&format!("tasks release {cross} \"<why>\"")),
            "{args:?}: {detail}"
        );
    }

    // 6. Unix-session (`sid:<pid>`) holder in same worktree: never suggests raw PID in `--reason`.
    let unix = id_of(env.json(&main, &["add", "Unix close", "-p", "2"]));
    as_agent(&env, &main, "sid:424242")
        .args(["start", &unix])
        .assert()
        .success();
    for args in [
        vec!["done", unix.as_str(), "after shell"],
        vec!["edit", unix.as_str(), "--need", "quiet"],
    ] {
        let out = as_agent(&env, &main, "claude-code:bg-session")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed", "{args:?}");
        let detail = err_detail(&out);
        assert!(
            detail.contains("--reason \"continued from Unix session\""),
            "{args:?}: {detail}"
        );
        assert!(
            !detail.contains("continued from session sid:424242"),
            "{args:?}: {detail}"
        );
        assert!(!detail.contains("tasks release"), "{args:?}: {detail}");
    }
    set_pid_view(&env, "sci", &unix, "0:1");
    let out = as_agent(&env, &main, "claude-code:bg-session")
        .args(["done", &unix, "unverifiable unix"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    let detail = err_detail(&out);
    assert!(
        detail.contains("--reason \"continued from Unix session\""),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("tasks release {unix} \"<why>\"")),
        "{detail}"
    );
}

#[test]
fn fenced_start_validates_handoff_and_reports_only_confirmed_publication() {
    use sha2::{Digest, Sha256};
    use std::os::fd::AsRawFd;
    use std::os::unix::{
        fs::{MetadataExt, PermissionsExt},
        process::CommandExt,
    };
    let mut env = TestEnv::new();
    let root = env.init("sci");
    git(&root, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &root);
    let lock_path = env.home.path().join("item.lock");
    let lock = File::create(&lock_path).unwrap();
    let meta = lock.metadata().unwrap();
    let add = || id_of(env.json(&root, &["add", "test fenced writer"]));
    let manual = add();
    assert!(
        env.json(&root, &["start", &manual])
            .get("claim_fence_v1")
            .is_none()
    );
    let id = add();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "fixture"]);
    let record = |id: &str| root.join(format!("tasks/{id}.md"));
    let binding = |id: &str| {
        serde_json::json!({
            "task": id, "session": "band:fixture", "record": record(id),
            "before_sha256": format!("{:x}", Sha256::digest(std::fs::read(record(id)).unwrap())),
            "dev": meta.dev().to_string(), "ino": meta.ino().to_string()
        })
    };
    let run = |id: &str, handoff: &serde_json::Value| {
        let mut cmd = env.raw(&root);
        cmd.env("TASKS_SESSION", "band:fixture")
            .env("TASKS_SESSION_PID", std::process::id().to_string())
            .args(["start", id, "--claim-fence-v1", &handoff.to_string()]);
        let fd = lock.as_raw_fd();
        unsafe {
            cmd.pre_exec(move || {
                if libc::dup2(fd, 3) < 0 || libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd.output().unwrap()
    };
    let good = binding(&id);
    assert!(!run(&id, &good).status.success());
    lock.try_lock().unwrap();
    for field in ["task", "dev", "ino", "record", "session", "before_sha256"] {
        let mut bad = good.clone();
        bad[field] = "mismatch".into();
        let refused = run(&id, &bad);
        assert!(!refused.status.success(), "{field}");
        let error: serde_json::Value = serde_json::from_slice(&refused.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "claim_fence_refused", "{field}");
        assert_eq!(binding(&id), good);
        assert!(env.json(&root, &["show", &id])["claim"].is_null());
    }
    let deferred = run(&id, &good);
    assert!(deferred.status.success(), "{deferred:?}");
    let receipt = |out: &[u8]| {
        serde_json::from_slice::<serde_json::Value>(out).unwrap()["claim_fence_v1"].clone()
    };
    assert_eq!(receipt(&deferred.stdout)["outcome"], "unknown");

    let cfg = root.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    if text.contains("[git]") {
        text = text.replace("commit = false", "commit = true");
    } else {
        text.push_str("\n[git]\ncommit = true\n");
    }
    std::fs::write(cfg, text).unwrap();
    let second = add();
    let hook = root.join(".git/hooks/pre-commit");
    git(&root, &["config", "core.hooksPath", ".git/hooks"]);
    git(&root, &["config", "hook.pre-commit.enabled", "true"]);
    std::fs::write(
        &hook,
        "#!/bin/sh\n/bin/ls -l /proc/self/fd > \"$HOME/fds\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o700)).unwrap();
    let expected = binding(&second);
    let out = run(&second, &expected);
    assert!(out.status.success(), "{out:?}");
    let published = receipt(&out.stdout);
    assert_eq!(published["outcome"], "committed", "{out:?}");
    assert_eq!(published["binding"], expected);
    let committed = common::git_fixture::command(env.home.path(), &root)
        .args([
            "show",
            &format!(
                "{}:tasks/{second}.md",
                published["commit"].as_str().unwrap()
            ),
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    assert_eq!(committed.stdout, std::fs::read(record(&second)).unwrap());
    assert!(
        !std::fs::read_to_string(env.home.path().join("fds"))
            .unwrap()
            .contains(lock_path.to_str().unwrap())
    );
    let filtered = add();
    std::fs::write(root.join(".gitattributes"), "tasks/*.md filter=fixture\n").unwrap();
    git(
        &root,
        &[
            "config",
            "filter.fixture.clean",
            "sed s/doing/changed-by-filter/g",
        ],
    );
    let transformed = run(&filtered, &binding(&filtered));
    assert!(transformed.status.success(), "{transformed:?}");
    assert_eq!(receipt(&transformed.stdout)["outcome"], "unknown");
    std::fs::remove_file(root.join(".gitattributes")).unwrap();
    let third = add();
    std::fs::write(hook, "#!/bin/sh\nexit 1\n").unwrap();
    let failed = run(&third, &binding(&third));
    assert!(failed.status.success());
    assert_eq!(receipt(&failed.stdout)["outcome"], "unknown");
}
