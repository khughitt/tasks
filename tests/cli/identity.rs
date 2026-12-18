//! End-to-end CLI tests for harness/relay identity, provenance, delegated ownership, and PID views.

use crate::cli_env::{hold_vocab, shown_task, stale_detail, stamp, stored_claim};
use crate::common;
use crate::common::{
    TestEnv, as_agent, editor_script, err_detail, err_kind, id_of, own_pid_view, relay_on,
    repo_with_worktree, set_pid_view, shim_env, warnings_of, write_claim_in_view,
};

#[test]
fn lifecycle_provenance_survives_claim_and_park_release() {
    for (source, key) in [
        ("CLAUDE_CODE_SESSION_ID", "claude-code:native-a"),
        ("CODEX_SESSION_ID", "codex:native-a"),
        ("CODEX_THREAD_ID", "codex:native-a"),
    ] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let id = id_of(env.json(&dir, &["add", "Provenance"]));
        let run = |args: &[&str]| {
            let out = env
                .cmd(&dir)
                .env(source, "native-a")
                .env("CLAUDE_PID", std::process::id().to_string())
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["start", &id]);
        let first = env.json(&dir, &["show", &id]);
        let claim = &first["claim"];
        assert_eq!(claim["live"], true);
        assert_eq!(
            claim["session"], "native-a",
            "{source} is a claim identity level"
        );
        assert_eq!(first["task"]["notes"][1]["text"], "started");
        run(&["start", &id]);
        let refreshed = env.json(&dir, &["show", &id]);
        assert_eq!(refreshed["task"]["started"], first["task"]["started"]);
        assert_eq!(refreshed["claim"]["started"], claim["started"]);
        run(&["park", &id, "continue here"]);
        let parked = env.json(&dir, &["show", &id]);
        assert!(parked["claim"].is_null());
        assert!(!parked["park"].is_null());
        let earlier = parked["task"]["notes"].as_array().unwrap().clone();
        run(&["start", &id]);
        run(&["done", &id, "landed"]);
        let closed = env.json(&dir, &["show", &id]);
        assert!(closed["claim"].is_null() && closed["park"].is_null());
        let notes = closed["task"]["notes"].as_array().unwrap();
        assert_eq!(&notes[..earlier.len()], earlier);
        assert_eq!(
            notes
                .iter()
                .map(|n| n["text"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "created",
                "started",
                "resumed",
                "parked (waiting on agent): continue here",
                "resumed",
                "done",
                "landed"
            ]
        );
        for note in &notes[1..] {
            assert_eq!(note["harness_session"], key);
            assert_eq!(note["harness_session_source"], source);
        }
        run(&["done", &id]);
        assert_eq!(
            env.json(&dir, &["show", &id])["task"]["notes"],
            closed["task"]["notes"]
        );
    }
}

#[test]
fn a_codex_claim_outlives_the_command_that_made_it() {
    // Codex runs each command as its own session leader, so a `sid:<pid>` claim would be
    // dead the moment `start` returned. The thread id is the session instead, and the
    // claim lives by the TTL: `show` here is a later command, and so is the rival start.
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let as_codex = |thread: &str| {
        let mut cmd = env.cmd(&sci);
        cmd.env("CODEX_SESSION_ID", thread)
            .env("CODEX_THREAD_ID", thread);
        cmd
    };

    as_codex("thread-a").args(["start", &id]).assert().success();
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["claim"]["session"], "thread-a");
    assert_eq!(shown["claim"]["live"], true);
    assert!(shown["claim"]["pid"].is_null(), "{}", shown["claim"]);
    assert_eq!(
        shown["task"]["notes"][1]["harness_session"], "codex:thread-a",
        "provenance and the claim name the same thread"
    );

    let out = as_codex("thread-b").args(["start", &id]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err_kind(&out), "claimed");
    assert!(
        err_detail(&out).contains("thread-a"),
        "{}",
        err_detail(&out)
    );

    as_codex("thread-a")
        .args(["park", &id, "continue here"])
        .assert()
        .success();
    let parked = env.json(&sci, &["show", &id]);
    assert_eq!(
        parked["park"]["session"], "codex:thread-a",
        "the park entry carries the provenance scheme"
    );

    let out = as_codex("thread-a")
        .env("CODEX_THREAD_ID", "thread-z")
        .args(["start", &id])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["warnings"].as_array().unwrap().is_empty());
    assert_eq!(
        env.json(&sci, &["show", &id])["claim"]["session"],
        "thread-z"
    );
}

#[test]
fn agy_start_claims_by_conversation_without_a_pid() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let as_agy = |conv: &str| {
        let mut cmd = env.cmd(&sci);
        cmd.env("ANTIGRAVITY_CONVERSATION_ID", conv);
        cmd
    };

    as_agy("conv-1").args(["start", &id]).assert().success();
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["claim"]["session"], "agy:conv-1");
    assert_eq!(shown["claim"]["live"], true);
    assert!(shown["claim"]["pid"].is_null(), "{}", shown["claim"]);

    let out = as_agy("conv-2").args(["start", &id]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err_kind(&out), "claimed");
    assert!(
        err_detail(&out).contains("agy:conv-1"),
        "{}",
        err_detail(&out)
    );

    as_agy("conv-1").args(["start", &id]).assert().success();
}

#[test]
fn lifecycle_provenance_covers_editor_and_flag_transitions() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Edited", "--status", "todo"]));
    let editor = editor_script(&dir, "sed -i 's/status: todo/status: doing/' \"$1\"");
    env.cmd(&dir)
        .env("CODEX_SESSION_ID", "native-a")
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    env.cmd(&dir)
        .env("CODEX_SESSION_ID", "native-a")
        .args(["park", &id, "continue here"])
        .assert()
        .success();
    let parked = env.json(&dir, &["show", &id]);
    env.cmd(&dir)
        .env("CODEX_SESSION_ID", "native-a")
        .args(["edit", &id, "--status", "doing"])
        .assert()
        .success();
    let same = env.json(&dir, &["show", &id]);
    assert_eq!(same["park"], parked["park"]);
    assert_eq!(same["task"]["notes"], parked["task"]["notes"]);
    env.cmd(&dir)
        .env("CODEX_SESSION_ID", "native-a")
        .args(["edit", &id, "--status", "done"])
        .assert()
        .success();
    let shown = env.json(&dir, &["show", &id]);
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 4);
    assert_eq!(notes[0]["text"], "created");
    assert_eq!(notes[1]["text"], "started");
    assert_eq!(notes[3]["text"], "done");
    assert!(
        notes[1..]
            .iter()
            .all(|n| n["harness_session"] == "codex:native-a")
    );

    for (close, marker, every) in [
        ("drop", "dropped", false),
        ("done", "done", false),
        ("done", "completed; next due ", true),
    ] {
        let id = id_of(env.json(&dir, &["add", "Close"]));
        if every {
            env.json(&dir, &["edit", &id, "--every", "30d"]);
        }
        env.cmd(&dir)
            .env("CODEX_SESSION_ID", "native-a")
            .args([close, &id])
            .assert()
            .success();
        let shown = env.json(&dir, &["show", &id]);
        let notes = shown["task"]["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2);
        assert!(notes[1]["text"].as_str().unwrap().starts_with(marker));
        assert_eq!(notes[1]["harness_session"], "codex:native-a");
    }
}

#[test]
fn lifecycle_provenance_conflicts_warn_without_becoming_notes() {
    for pretty in [false, true] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let id = id_of(env.json(&dir, &["add", "Conflict"]));
        let mut cmd = env.cmd(&dir);
        cmd.env("CODEX_SESSION_ID", "secret-a")
            .env("CODEX_THREAD_ID", "secret-b")
            .env("TASKS_SESSION", "codex:secret-a");
        if pretty {
            cmd.arg("--pretty");
        }
        let out = cmd.args(["start", &id]).output().unwrap();
        assert!(out.status.success());
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains("unknown harness provenance"),
            "{combined}"
        );
        assert!(!combined.contains("secret-a") && !combined.contains("secret-b"));
        let shown = env.json(&dir, &["show", &id]);
        let notes = shown["task"]["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[1]["text"], "started");
        assert!(notes[1].get("harness_session").is_none());
        env.cmd(&dir)
            .env("TASKS_SESSION", "codex:secret-a")
            .args(["park", &id, "unknown still works"])
            .assert()
            .success();
        let shown = env.json(&dir, &["show", &id]);
        let park = &shown["task"]["notes"][2];
        assert!(
            park["text"].as_str().unwrap().starts_with("parked"),
            "{park}"
        );
        assert!(park.get("harness_session").is_none(), "{park}");
    }
}

#[test]
fn lifecycle_provenance_does_not_change_override_claims_or_plain_notes() {
    for with_pid in [false, true] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let id = id_of(env.json(&dir, &["add", "Claims"]));
        let run = |args: &[&str], native: bool| {
            let mut cmd = env.cmd(&dir);
            cmd.env("TASKS_SESSION", "worker");
            if with_pid {
                cmd.env("TASKS_SESSION_PID", std::process::id().to_string());
            }
            if native {
                cmd.env("CODEX_SESSION_ID", "native-a");
            }
            cmd.args(args).assert().success();
        };
        run(&["start", &id], false);
        let before: toml::Value =
            toml::from_str(&env.read(env.home.path(), ".local/state/tasks/claims/sci.toml"))
                .unwrap();
        run(&["start", &id], true);
        let after: toml::Value =
            toml::from_str(&env.read(env.home.path(), ".local/state/tasks/claims/sci.toml"))
                .unwrap();
        assert_eq!(before["claims"][&id].get("pid").is_some(), with_pid);
        assert_eq!(before["claims"][&id].get("pid_start").is_some(), with_pid);
        for field in ["session", "pid", "pid_start", "boot_id", "started"] {
            assert_eq!(
                before["claims"][&id].get(field),
                after["claims"][&id].get(field),
                "{field}"
            );
        }
        assert_eq!(env.json(&dir, &["show", &id])["claim"]["live"], true);
        for native in [false, true] {
            run(&["note", &id, "heartbeat"], native);
        }
        let shown = env.json(&dir, &["show", &id]);
        let notes = shown["task"]["notes"].as_array().unwrap();
        assert_eq!(notes[2]["harness_session"], "codex:native-a");
        assert!(
            notes[3..]
                .iter()
                .all(|n| n.get("harness_session").is_none())
        );
        let before_denied = env.read(&dir, &format!("tasks/{id}.md"));
        let out = as_agent(&env, &dir, "foreign")
            .env("CODEX_SESSION_ID", "native-b")
            .args(["done", &id])
            .output()
            .unwrap();
        assert_eq!(err_kind(&out), "claimed");
        assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), before_denied);
        run(&["done", &id], with_pid);
        assert!(env.json(&dir, &["show", &id])["claim"].is_null());
    }
}

/// The view an exported pid establishes from this test process: its own, only when that
/// is the initial PID namespace (docs/ownership.md).
fn exported_pid_view() -> Option<String> {
    own_pid_view().filter(|view| view.ends_with(":4026531836"))
}

fn pid_view_of(claim: &toml::Value) -> Option<String> {
    claim
        .get("pid_view")
        .and_then(|v| v.as_str())
        .map(str::to_string)
}

#[test]
fn a_continuity_repeated_start_by_the_owner_keeps_one_claim() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    for _ in 0..2 {
        env.cmd(&dir)
            .env("TASKS_SESSION", "owner")
            .args(["start", &id])
            .assert()
            .success();
    }
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert_eq!(store.matches("session = \"owner\"").count(), 1, "{store}");
}

// NOTE: the explicit-mismatch case lives in Task 8 as an acceptance test. It has to run
// under a harness shim with relay enabled and a matching boundary, or removing the
// explicit-identity guard from `ownership` would leave it passing — proof would never
// have been consulted in the first place.

#[test]
fn a_continuity_park_and_close_by_the_owner_still_work() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let session = || ("TASKS_SESSION", "owner");
    env.cmd(&dir)
        .env(session().0, session().1)
        .args(["start", &id])
        .assert()
        .success();
    env.cmd(&dir)
        .env(session().0, session().1)
        .args(["park", &id, "next"])
        .assert()
        .success();
    env.cmd(&dir)
        .env(session().0, session().1)
        .args(["start", &id])
        .assert()
        .success();
    env.cmd(&dir)
        .env(session().0, session().1)
        .args(["done", &id, "landed"])
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "done");
}

#[test]
fn a_note_lands_when_relay_identity_cannot_resolve() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // In scope under a live codex ancestor, but the registry holds no agents — the real
    // Codex case before its first SessionStart. Identity cannot resolve; the note must
    // land anyway, and must say why the heartbeat was skipped.
    let script = format!(
        "{}\nmkdir -p \"$RELAY_STATE_DIR\"\nchmod 700 \"$RELAY_STATE_DIR\"\n\
         printf '%s' '{{\"schema\":2,\"generation\":\"11111111-2222-4333-8444-555555555555\",\"revision\":1,\"agents\":{{}}}}' > \"$RELAY_STATE_DIR/agents.json\"\n\
         chmod 600 \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start {id}\n\
         \"$TASKS_BIN\" note {id} 'still lands'\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);

    // `start` is acquisition and must fail; `note` must still succeed.
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("\"warnings\""),
        "note should have produced output: {text}"
    );
    let shown = env.json(&dir, &["show", &id]);
    assert!(
        shown["task"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["text"].as_str().unwrap().contains("still lands")),
        "the note must land even though relay identity could not resolve"
    );
}

#[test]
fn a_note_warns_when_ownership_evidence_is_unavailable() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // Claim under a working registry, then remove it and note with a contradicted hint so
    // neither identity nor proof can establish ownership.
    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         CODEX_SESSION_ID=someone-else \"$TASKS_BIN\" note {id} 'orphan note'\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("heartbeat") && text.contains("not refreshed"),
        "an unprovable claim must say the heartbeat was skipped: {text}"
    );
}

#[test]
fn a_note_from_a_foreign_session_leaves_the_claim_alone() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    env.cmd(&dir)
        .env("TASKS_SESSION", "owner")
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    let before = std::fs::read_to_string(env.claim_store("sci")).unwrap();

    let out = env
        .cmd(&dir)
        .env("TASKS_SESSION", "stranger")
        .args(["note", &id, "from elsewhere"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0));
    let after = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert_eq!(
        before, after,
        "a foreign note must not refresh or alter the claim"
    );
    // An ordinary foreign note resolved its identity fine, so it must not warn.
    assert!(!String::from_utf8_lossy(&out.stdout).contains("heartbeat"));
}

#[test]
fn a_note_with_relay_off_is_unchanged_under_a_harness_ancestor() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    // No config file: relay is off, so the harness ancestor is irrelevant and the native
    // ladder resolves as it always has.
    let script = format!("\"$TASKS_BIN\" start {id}\n\"$TASKS_BIN\" note {id} 'native'\n");
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("heartbeat"));
}

#[test]
fn an_acceptance_relay_claim_is_keyed_by_the_agent_id_with_its_proof() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(store.contains("session = \"codex:s1\""), "{store}");
    assert!(store.contains("pid_start"), "{store}");
    assert!(store.contains("boot_id"), "{store}");
}

#[test]
fn an_acceptance_owner_can_park_and_close_after_the_registry_is_removed() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let parked = id_of(env.json(&dir, &["add", "To park", "-p", "2"]));
    let closed = id_of(env.json(&dir, &["add", "To close", "-p", "2"]));
    let state = relay_on(&env);

    // Two *separately held* claims. Park and close are both releases by the owner, but
    // `Store::insert_park` removes the claim along with its proof, so a task cannot be
    // parked and then resumed on the same run: resumption is acquisition again and needs
    // either a restored registry or the explicit override.
    let script = format!(
        "{}\nwrite_registry\n\
         \"$TASKS_BIN\" start {parked}\n\
         \"$TASKS_BIN\" start {closed}\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" park {parked} 'next step'\n\
         \"$TASKS_BIN\" done {closed} landed\n",
        format_args!(
            "{}\nexport CODEX_THREAD_ID=s1",
            shim_env(&state, "codex", "s1")
        )
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "the owner must park and close with the registry gone: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(env.json(&dir, &["show", &closed])["task"]["status"], "done");
}

#[test]
fn an_acceptance_resuming_a_parked_task_needs_identity_again() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // Parking released the claim and its proof with it, so the resume is a fresh
    // acquisition. With the registry still gone it must refuse rather than quietly
    // claim under some other identity.
    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" park {id} 'next step'\n\
         \"$TASKS_BIN\" start {id} && echo RESUMED\n",
        format_args!(
            "{}\nexport CODEX_THREAD_ID=s1",
            shim_env(&state, "codex", "s1")
        )
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("RESUMED"),
        "a parked task cannot be resumed without a resolvable identity"
    );
    assert!(String::from_utf8_lossy(&out.stderr).contains("TASKS_SESSION"));
}

#[test]
fn an_acceptance_repeated_start_after_registry_loss_keeps_the_held_identity() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start {id}\n",
        format_args!(
            "{}\nexport CODEX_THREAD_ID=s1",
            shim_env(&state, "codex", "s1")
        )
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert_eq!(
        store.matches("session = \"codex:s1\"").count(),
        1,
        "{store}"
    );
}

#[test]
fn an_acceptance_nested_harness_cannot_close_the_outer_sessions_task() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // A claude shim claims the task, then runs a codex shim beneath itself which tries to
    // close it. The inner session's nearest boundary is the codex process, so its
    // ownership proof against the claude claim must fail. `exit $?` closes the inner
    // script for the reason `harness_shim` documents: without it `sh -c` would `execve`
    // `tasks` in place of the inner shim, leaving the outer claude process as the nearest
    // boundary — which is the owner, so the close would land and the test would pass
    // while proving nothing.
    // A symlink, not a copy, for the reason `harness_shim` documents.
    let inner = env.home.path().join("codex");
    std::os::unix::fs::symlink("/bin/sh", &inner).unwrap();

    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         \"{}\" -c '\"$TASKS_BIN\" done {id} landed; exit $?' && echo INNER_CLOSED\n",
        shim_env(&state, "claude-code", "c1"),
        inner.display()
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        !text.contains("INNER_CLOSED"),
        "a session nested under the owner must not close its task: {text}"
    );
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "doing");
}

#[test]
fn an_acceptance_contradicted_hint_is_refused_at_acquisition() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nwrite_registry\nCODEX_SESSION_ID=someone-else \"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("native actor hint")
            && !text.contains("someone-else")
            && !text.contains("codex:s1"),
        "{text}"
    );
}

#[test]
fn an_acceptance_contradicted_hint_is_refused_on_a_held_claim() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // The claim is held and carries proof; the registry is then removed, so ownership can
    // only come from proof. A contradicted hint must defeat it — a deferred resolution
    // error must not become an accepted owner.
    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         CODEX_SESSION_ID=someone-else \"$TASKS_BIN\" done {id} landed\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "doing");
}

#[test]
fn an_acceptance_empty_registry_refuses_rather_than_using_terminal_identity() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nmkdir -p \"$RELAY_STATE_DIR\"\nchmod 700 \"$RELAY_STATE_DIR\"\n\
         printf '%s' '{{\"schema\":2,\"generation\":\"11111111-2222-4333-8444-555555555555\",\"revision\":1,\"agents\":{{}}}}' > \"$RELAY_STATE_DIR/agents.json\"\n\
         chmod 600 \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("TASKS_SESSION"));
    let store = env.claim_store("sci");
    assert!(
        !store.exists() || !std::fs::read_to_string(&store).unwrap().contains("sid:"),
        "terminal identity must never be used in scope"
    );
}

#[test]
fn an_acceptance_world_readable_registry_is_refused() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nwrite_registry\nchmod 644 \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("REGISTRY_UNREADABLE"), "{text}");
    assert!(text.contains("TASKS_SESSION"), "{text}");
}

#[test]
fn an_acceptance_schema_one_registry_is_superseded() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // A correct row for this very process, but in a schema-1 file: refused, not matched.
    let script = format!(
        "{}\nwrite_registry\n\
         sed -i 's/\"schema\":2,/\"schema\":1,/' \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(out.status.code(), Some(1));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("REGISTRY_SUPERSEDED"), "{text}");
    assert!(text.contains("TASKS_SESSION"), "{text}");
    assert!(
        !env.claim_store("sci").exists()
            || !std::fs::read_to_string(env.claim_store("sci"))
                .unwrap()
                .contains("codex:s1")
    );
}

#[test]
fn an_acceptance_background_session_claims_as_its_versioned_process() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);
    let bin = common::claude_version_binary(env.home.path(), "2.1.280");

    let script = format!(
        "{}\nwrite_registry\necho \"SHIM=$$\"\n\"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "claude-code", "bg1")
    );
    let out = common::harness_shim_at(&bin, &dir, env.home.path(), &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let shim = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SHIM="))
        .unwrap();
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(store.contains("session = \"claude-code:bg1\""), "{store}");
    assert!(store.contains(&format!("pid = {shim}\n")), "{store}");
}

#[test]
fn an_acceptance_nested_version_session_cannot_continue_the_outer_claim() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);
    let bin = common::claude_version_binary(env.home.path(), "2.1.280");

    // The outer claude shim claims the task under its own row, then runs a nested 2.1.280
    // twice: once with no hint, once with the outer session's id inherited. Each nested
    // `start`, `park` and `done` must fail. `exit $?` in the inner scripts keeps `tasks` a
    // child of the nested process, for the reason `harness_shim` documents.
    let nested = |prefix: &str| {
        format!(
            "{prefix}\"{bin}\" -c '\"$TASKS_BIN\" start {id} && echo NESTED_STARTED; \
             \"$TASKS_BIN\" park {id} next && echo NESTED_PARKED; \
             \"$TASKS_BIN\" done {id} landed && echo NESTED_CLOSED; exit 0'\n",
            bin = bin.display()
        )
    };
    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id} || exit 70\n{}{}",
        shim_env(&state, "claude-code", "c1"),
        nested(""),
        nested("CLAUDE_CODE_SESSION_ID=c1 "),
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for marker in ["NESTED_STARTED", "NESTED_PARKED", "NESTED_CLOSED"] {
        assert!(!stdout.contains(marker), "{marker}: {stdout}");
    }
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "doing");
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(store.contains("session = \"claude-code:c1\""), "{store}");
}

#[test]
fn an_acceptance_version_session_under_claude_never_claims_as_the_outer_session() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);
    let bin = common::claude_version_binary(env.home.path(), "2.1.280");

    // The review chain: tasks -> 2.1.280 -> claude, with a correct row for the outer claude
    // and no hint. The nearest harness is the version process, which has no row.
    let script = format!(
        "{}\nwrite_registry\n\"{}\" -c 'echo \"VERSION=$$\"; \"$TASKS_BIN\" start {id}; exit $?'\n",
        shim_env(&state, "claude-code", "outer"),
        bin.display()
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_ne!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let pid = stdout
        .lines()
        .find_map(|line| line.strip_prefix("VERSION="))
        .unwrap_or_else(|| panic!("no VERSION= line in stdout: {stdout}"));
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("NOT_REGISTERED"), "{text}");
    assert!(text.contains("TASKS_SESSION"), "{text}");
    assert!(text.contains(&format!("pid {pid} ")), "{text}");
    let store = env.claim_store("sci");
    assert!(
        !store.exists()
            || !std::fs::read_to_string(&store)
                .unwrap()
                .contains("claude-code:outer"),
        "the nested session must never claim as the outer one"
    );
}

#[test]
fn an_acceptance_hosting_process_refuses_before_reading_the_registry() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    // Relay on, and deliberately no registry at all: a refusal that names the role, not a
    // missing file, shows the registry was never opened.
    relay_on(&env);
    let bin = common::claude_version_binary(env.home.path(), "2.1.280");
    let claude = env.home.path().join("claude");
    std::os::unix::fs::symlink("/bin/sh", &claude).unwrap();

    for (program, role) in [(&bin, "bg-pty-host"), (&claude, "daemon")] {
        let script = format!("\"$TASKS_BIN\" start {id}\n");
        let out = common::shim_with_argument(program, role, &dir, env.home.path(), &script);
        assert_ne!(out.status.code(), Some(0), "{role}");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(
            text.contains(role) && text.contains("not a session"),
            "{role}: {text}"
        );
        assert!(text.contains("HOSTING_PROCESS"), "{role}: {text}");
        assert!(!text.contains("NOT_REGISTERED"), "{role}: {text}");
    }
}

#[test]
fn an_acceptance_missing_relay_refuses_and_the_explicit_pair_still_works() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    relay_on(&env);
    std::fs::remove_file(env.fake_bin().join("relay")).unwrap();

    // The native id would place this caller on the Claude level, which relay outranks.
    let script = format!("CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" start {id}\n");
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("relay is not on PATH"), "{text}");
    assert!(text.contains("TASKS_SESSION"), "{text}");

    let script = format!("TASKS_SESSION=explicit \"$TASKS_BIN\" start {id}\n");
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
}

#[test]
fn an_acceptance_pi_session_claims_as_its_own_row() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);
    let script = format!(
        "{}\nwrite_registry\nPI_SESSION_ID=p1 \"$TASKS_BIN\" start {id}\n\
         cp \"$HOME/.local/state/tasks/claims/sci.toml\" \"$HOME/held.toml\"\n\
         \"$TASKS_BIN\" done {id} 'no id' 2>/dev/null && echo CLOSED_WITHOUT_ID\n\
         PI_SESSION_ID=p2 \"$TASKS_BIN\" done {id} other 2>/dev/null && echo CLOSED_BY_OTHER\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         PI_SESSION_ID=p1 \"$TASKS_BIN\" done {id} landed\n",
        shim_env(&state, "pi", "p1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "pi", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(!stdout.contains("CLOSED_"), "{stdout}");
    let held = std::fs::read_to_string(env.home.path().join("held.toml")).unwrap();
    assert!(held.contains("session = \"pi:p1\""), "{held}");
}

#[test]
fn an_acceptance_explicit_pair_works_under_a_harness_with_no_registry() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "RELAY_STATE_DIR={} TASKS_SESSION=explicit \"$TASKS_BIN\" start {id}\n",
        state.display()
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        std::fs::read_to_string(env.claim_store("sci"))
            .unwrap()
            .contains("explicit")
    );
}

#[test]
fn an_acceptance_explicit_mismatch_stays_foreign_under_one_harness() {
    // Two workers beneath the *same* shim, so the ancestry, host and boot all agree and
    // the claim's proof names their shared harness process. Only TASKS_SESSION tells them
    // apart. If `ownership` stopped honouring the explicit pair, worker-b's proof
    // would succeed and this close would land — which is exactly the bypass to catch.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    let script = format!(
        "{}\nwrite_registry\n\
         TASKS_SESSION=worker-a TASKS_SESSION_PID=$$ \"$TASKS_BIN\" start {id}\n\
         TASKS_SESSION=worker-b TASKS_SESSION_PID=$$ \"$TASKS_BIN\" done {id} 'not mine' \
           && echo FOREIGN_CLOSED\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("FOREIGN_CLOSED"),
        "an explicit session mismatch must stay foreign however the ancestry looks"
    );
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "doing");
}

#[test]
fn an_acceptance_mode_change_continues_a_natively_held_claim() {
    // Acquisition, the configuration change, and the continuation all happen inside **one**
    // shim. A second `harness_shim` would be a different process whose ancestry cannot
    // prove anything about the first one's claim, so the close would succeed through
    // ordinary stale takeover and the test would pass with proof-based continuity broken.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // Lanes/needs : both tasks need the exclusive `quiet`. The first claim's hold is
    // this session's only by proof once relay re-keys its identity, so the second start
    // passes the hold gate only if the gate uses the ownership rule, not session strings.
    hold_vocab(&dir);
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&dir, &["add", "Second", "-p", "2", "--need", "quiet"]));
    env.frozen_relay();
    let state = env.home.path().join("relay-state");
    let after_start = env.home.path().join("after-start.toml");

    // Claim natively with a pid, so the claim carries proof and is keyed `c1`. Then enable
    // relay mid-run: identity now resolves to `claude-code:c1`, which does *not* equal the
    // claim's session, so only proof can establish ownership.
    // `set -e`: every command here must succeed, and a failed repeated `start` must not be
    // masked by a `done` that then takes the claim over.
    let script = format!(
        "set -e\n{}\nwrite_registry\n\
         CLAUDE_CODE_SESSION_ID=c1 CLAUDE_PID=$$ \"$TASKS_BIN\" start {id}\n\
         cp \"$HOME/.local/state/tasks/claims/sci.toml\" \"$HOME/native.toml\"\n\
         mkdir -p \"$HOME/.config/tasks\"\n\
         printf '[identity]\\nrelay = true\\n' > \"$HOME/.config/tasks/config.toml\"\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" start {id}\n\
         cp \"$HOME/.local/state/tasks/claims/sci.toml\" \"{}\"\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" ready > \"$HOME/ready.json\"\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" start {second}\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" done {id} landed\n",
        shim_env(&state, "claude-code", "c1"),
        after_start.display()
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "a natively-held claim carrying proof must be continued: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let native = std::fs::read_to_string(env.home.path().join("native.toml")).unwrap();
    assert!(
        native.contains("session = \"c1\""),
        "claimed natively: {native}"
    );

    // The repeated `start` under relay kept the claim's own key: no re-keying to
    // `claude-code:c1`, and one claim rather than a takeover of a foreign one.
    let refreshed = std::fs::read_to_string(&after_start).unwrap();
    assert!(
        refreshed.contains("session = \"c1\""),
        "re-keyed: {refreshed}"
    );
    assert!(
        !refreshed.contains("claude-code:c1"),
        "re-keyed: {refreshed}"
    );
    assert_eq!(refreshed.matches("session = ").count(), 1, "{refreshed}");

    // A continuation is not a takeover, so nothing may have warned about one.
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        !text.contains("took over"),
        "continuation must not take over: {text}"
    );
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "done");
    // The second start passed the hold gate: the first claim's hold was this session's by
    // proof, although its session string `c1` differs from the resolved `claude-code:c1`.
    let shown = env.json(&dir, &["show", &second]);
    assert_eq!(shown["task"]["status"], "doing", "{shown}");
    assert_eq!(
        shown["claim"]["holds"],
        serde_json::json!(["quiet"]),
        "{shown}"
    );
    // `ready` under relay identity applies the same rule: the second task is listed, not
    // hidden behind this session's own hold.
    let ready: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(env.home.path().join("ready.json")).unwrap())
            .unwrap();
    assert!(
        ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == second.as_str()),
        "{ready}"
    );
    assert!(
        !warnings_of(&ready).iter().any(|w| w.contains("wait for")),
        "{ready}"
    );
}

#[test]
fn an_acceptance_force_cannot_take_over_without_a_resolved_identity() {
    // A stale foreign claim and no resolvable identity. `--force` may displace an owner,
    // but a takeover records a new owner and there is none to record.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    let state = relay_on(&env);

    // Claim as an unrelated session whose pid is long gone, so the claim reads stale.
    env.cmd(&dir)
        .env("TASKS_SESSION", "departed")
        .env("TASKS_SESSION_PID", "999999")
        .args(["start", &id])
        .assert()
        .success();

    let script = format!(
        "{}\nmkdir -p \"$RELAY_STATE_DIR\"\nchmod 700 \"$RELAY_STATE_DIR\"\n\
         printf '%s' '{{\"schema\":2,\"generation\":\"11111111-2222-4333-8444-555555555555\",\"revision\":1,\"agents\":{{}}}}' > \"$RELAY_STATE_DIR/agents.json\"\n\
         chmod 600 \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" start --force {id} && echo FORCED\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("FORCED"),
        "--force must not substitute for an unresolvable identity"
    );
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("TASKS_SESSION"), "{text}");
    // A held error directs recovery through show without exposing stored identity.
    assert!(
        text.contains("tasks show") && !text.contains("departed"),
        "{text}"
    );
}

#[test]
fn an_acceptance_relay_off_keeps_a_harness_session_on_the_native_ladder() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Thing", "-p", "2"]));
    // No config file: relay is off, and the registry below is never consulted.
    env.frozen_relay();
    let state = env.home.path().join("relay-state");

    let script = format!(
        "{}\nwrite_registry\nCODEX_SESSION_ID=s1 \"$TASKS_BIN\" start {id}\n",
        shim_env(&state, "codex", "s1")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(
        store.contains("session = \"s1\"")
            && !store.lines().any(|line| line == "session = \"codex:s1\""),
        "relay off must key the claim by the native raw id: {store}"
    );
}

#[test]
fn an_acceptance_agy_row_coexists_with_other_harnesses_and_resolves_under_agy() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let codex_task = id_of(env.json(&dir, &["add", "Codex work", "-p", "2"]));
    let agy_held = id_of(env.json(&dir, &["add", "Agy held", "-p", "2"]));
    let agy_closed = id_of(env.json(&dir, &["add", "Agy closed", "-p", "2"]));
    let agy_unregistered = id_of(env.json(&dir, &["add", "Agy missing registry", "-p", "2"]));
    let state = relay_on(&env);

    // 1. A live agy:<conv> row in agents.json must not make relay-identity checks fail in
    //    other harnesses' sessions.
    let codex_script = format!(
        "RELAY_STATE_DIR={state}\nexport RELAY_STATE_DIR TASKS_BIN\n\
         start=$(awk '{{print $22}}' \"/proc/$$/stat\")\n\
         boot=$(cat /proc/sys/kernel/random/boot_id)\n\
         host=$(cat /proc/sys/kernel/hostname)\n\
         mkdir -p \"$RELAY_STATE_DIR\" && chmod 700 \"$RELAY_STATE_DIR\"\n\
         cat > \"$RELAY_STATE_DIR/agents.json\" <<EOF\n\
{{\"schema\":2,\"generation\":\"11111111-2222-4333-8444-555555555555\",\"revision\":2,\
\"agents\":{{\
\"agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\":{{\"id\":\"agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\",\
\"harness\":\"agy\",\"sessionId\":\"a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\",\"scope\":\"session\",\
\"cwd\":\"/w\",\"repoRoot\":null,\"remote\":null,\"projectKey\":\"k\",\"project\":\"p\",\
\"state\":\"working\",\"updatedAt\":1,\
\"process\":{{\"platform\":\"linux\",\"host\":\"$host\",\"bootId\":\"$boot\",\"pid\":999999,\"start\":\"1\"}}}},\
\"codex:s1\":{{\"id\":\"codex:s1\",\"harness\":\"codex\",\"sessionId\":\"s1\",\"scope\":\"session\",\
\"cwd\":\"/w\",\"repoRoot\":null,\"remote\":null,\"projectKey\":\"k\",\"project\":\"p\",\
\"state\":\"working\",\"updatedAt\":2,\
\"process\":{{\"platform\":\"linux\",\"host\":\"$host\",\"bootId\":\"$boot\",\"pid\":$$,\"start\":\"$start\"}}}}\
}}}}\n\
EOF\n\
         chmod 600 \"$RELAY_STATE_DIR/agents.json\"\n\
         CODEX_THREAD_ID=s1 \"$TASKS_BIN\" start {codex_task}\n",
        state = state.display(),
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &codex_script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "codex start failed with agy row in snapshot: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. Under an agy ancestor whose tool shells are setsid children:
    //    - without ANTIGRAVITY_CONVERSATION_ID, start refuses with ANTIGRAVITY_CONVERSATION_ID
    //      and TASKS_SESSION;
    //    - with ANTIGRAVITY_CONVERSATION_ID exported and a matching agy:<conv> row in
    //      agents.json, tasks resolves agy:<conv> on the long-lived agy PID, keeps the claim
    //      live after the starting setsid tool shell exits, and closes a held claim from a
    //      later setsid tool shell via ByIdentity;
    //    - when an invoke_subagent child adds a second agy:<child> row on that shared agy PID,
    //      calling done without ANTIGRAVITY_CONVERSATION_ID refuses with ANTIGRAVITY_CONVERSATION_ID,
    //      calling done with the sibling conversation refuses as foreign, and calling done with
    //      an unregistered conversation refuses with no row for this agy conversation and tasks show;
    //    - when agents.json is gone, done without ANTIGRAVITY_CONVERSATION_ID or with a sibling
    //      conversation fails, start on an unclaimed task fails even with the matching
    //      conversation, and done with the matching conversation succeeds via proof-only
    //      continuation (with explicit TASKS_SESSION recovery also supported).
    let agy_script = format!(
        "{}\nwrite_registry\n\
         echo \"SHIM=$$\"\n\
         run_tool() {{\n\
           python3 -c 'import os, sys; os.setsid(); os.execvp(\"sh\", [\"sh\", \"-c\", sys.argv[1]])' \"$1\"\n\
         }}\n\
         if run_tool '\"$TASKS_BIN\" start {agy_held}' 2>\"$RELAY_STATE_DIR/no-hint.err\"; then exit 68; fi\n\
         grep -q 'ANTIGRAVITY_CONVERSATION_ID' \"$RELAY_STATE_DIR/no-hint.err\" || exit 69\n\
         grep -q 'TASKS_SESSION' \"$RELAY_STATE_DIR/no-hint.err\" || exit 70\n\
         ANTIGRAVITY_CONVERSATION_ID=a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\n\
         export ANTIGRAVITY_CONVERSATION_ID\n\
         run_tool '\"$TASKS_BIN\" start {agy_held}' || exit 71\n\
         run_tool '\"$TASKS_BIN\" start {agy_closed}' || exit 72\n\
         run_tool '\"$TASKS_BIN\" show {agy_held} > \"$RELAY_STATE_DIR/show.json\"' || exit 73\n\
         run_tool '\"$TASKS_BIN\" done {agy_closed} landed' || exit 74\n\
         unset ANTIGRAVITY_CONVERSATION_ID\n\
         cp \"{store_path}\" \"{store_path}.live\"\n\
         start=$(awk '{{print $22}}' \"/proc/$$/stat\")\n\
         boot=$(cat /proc/sys/kernel/random/boot_id)\n\
         host=$(cat /proc/sys/kernel/hostname)\n\
         cat > \"$RELAY_STATE_DIR/agents.json\" <<EOF\n\
{{\"schema\":2,\"generation\":\"11111111-2222-4333-8444-555555555555\",\"revision\":3,\
\"agents\":{{\
\"agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\":{{\"id\":\"agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\",\
\"harness\":\"agy\",\"sessionId\":\"a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\",\"scope\":\"session\",\
\"cwd\":\"/w\",\"repoRoot\":null,\"remote\":null,\"projectKey\":\"k\",\"project\":\"p\",\
\"state\":\"working\",\"updatedAt\":1,\
\"process\":{{\"platform\":\"linux\",\"host\":\"$host\",\"bootId\":\"$boot\",\"pid\":$$,\"start\":\"$start\"}}}},\
\"agy:b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e\":{{\"id\":\"agy:b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e\",\
\"harness\":\"agy\",\"sessionId\":\"b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e\",\"scope\":\"session\",\
\"cwd\":\"/w\",\"repoRoot\":null,\"remote\":null,\"projectKey\":\"k\",\"project\":\"p\",\
\"state\":\"working\",\"updatedAt\":2,\
\"process\":{{\"platform\":\"linux\",\"host\":\"$host\",\"bootId\":\"$boot\",\"pid\":$$,\"start\":\"$start\"}}}}\
}}}}\n\
EOF\n\
         chmod 600 \"$RELAY_STATE_DIR/agents.json\"\n\
         if run_tool '\"$TASKS_BIN\" done {agy_held} stolen-by-shared-pid' 2>\"$RELAY_STATE_DIR/ambig.err\"; then exit 75; fi\n\
         grep -q 'ANTIGRAVITY_CONVERSATION_ID' \"$RELAY_STATE_DIR/ambig.err\" || exit 76\n\
         grep -q 'tasks show' \"$RELAY_STATE_DIR/ambig.err\" || exit 77\n\
         if run_tool 'ANTIGRAVITY_CONVERSATION_ID=b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e \"$TASKS_BIN\" done {agy_held} sibling-conv' 2>\"$RELAY_STATE_DIR/sibling.err\"; then exit 82; fi\n\
         grep -q 'agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d' \"$RELAY_STATE_DIR/sibling.err\" || exit 83\n\
         if run_tool 'ANTIGRAVITY_CONVERSATION_ID=c3d4e5f6-a7b8-4c9d-8e0f-1a2b3c4d5e6f \"$TASKS_BIN\" done {agy_held} unregistered-conv' 2>\"$RELAY_STATE_DIR/unreg.err\"; then exit 84; fi\n\
         grep -q 'no row for this agy conversation' \"$RELAY_STATE_DIR/unreg.err\" || exit 85\n\
         grep -q 'tasks show' \"$RELAY_STATE_DIR/unreg.err\" || exit 86\n\
         if run_tool 'TASKS_SESSION=agy:b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e \"$TASKS_BIN\" done {agy_held} foreign'; then exit 78; fi\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         if run_tool '\"$TASKS_BIN\" done {agy_held} without-registry'; then exit 79; fi\n\
         if run_tool 'ANTIGRAVITY_CONVERSATION_ID=b2c3d4e5-f6a7-4b8c-9d0e-1f2a3b4c5d6e \"$TASKS_BIN\" done {agy_held} sibling-without-registry'; then exit 87; fi\n\
         if run_tool 'ANTIGRAVITY_CONVERSATION_ID=a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d \"$TASKS_BIN\" start {agy_unregistered}'; then exit 80; fi\n\
         run_tool 'TASKS_SESSION=agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d \"$TASKS_BIN\" start {agy_held}' || exit 88\n\
         run_tool 'ANTIGRAVITY_CONVERSATION_ID=a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d \"$TASKS_BIN\" done {agy_held} recovered' || exit 81\n",
        shim_env(&state, "agy", "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d"),
        store_path = env.claim_store("sci").display(),
    );
    let out = common::harness_shim(&dir, env.home.path(), "agy", &agy_script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "agy start/done failed (code {:?}): {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let shim_pid: u32 = stdout
        .lines()
        .find_map(|line| line.strip_prefix("SHIM="))
        .expect("shim pid")
        .parse()
        .unwrap();
    let show: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(state.join("show.json")).unwrap()).unwrap();
    assert_eq!(show["claim"]["live"], true, "{show}");
    assert_eq!(
        show["claim"]["session"],
        "agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d"
    );
    assert_eq!(show["claim"]["pid"], shim_pid);
    let store =
        std::fs::read_to_string(format!("{}.live", env.claim_store("sci").display())).unwrap();
    assert!(
        store.contains("session = \"agy:a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d\"")
            && store.contains(&format!("pid = {shim_pid}\n"))
            && !store.contains("sid:"),
        "{store}"
    );
    assert_eq!(
        env.json(&dir, &["show", &agy_held])["task"]["status"],
        "done"
    );
    assert_eq!(
        env.json(&dir, &["show", &agy_closed])["task"]["status"],
        "done"
    );
    assert_eq!(
        env.json(&dir, &["show", &agy_unregistered])["task"]["status"],
        "todo"
    );
}

#[test]
fn harness_shim_starts_from_isolated_env_and_drops_ambient_variables() {
    if std::env::var_os("TASKS_SHIM_ENV_CHILD").is_none() {
        let test_name = match module_path!().split_once("::") {
            Some((_, rest)) => {
                format!("{rest}::harness_shim_starts_from_isolated_env_and_drops_ambient_variables")
            }
            None => "harness_shim_starts_from_isolated_env_and_drops_ambient_variables".to_string(),
        };
        let scratch = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .env_clear()
            .envs(common::isolated_env(scratch.path()))
            .env("CARGO_BIN_EXE_tasks", env!("CARGO_BIN_EXE_tasks"))
            .env("TASKS_SHIM_ENV_CHILD", "1")
            .env("DUMMY_SECRET", "sentinel-secret-value")
            .env("ANTIGRAVITY_CONVERSATION_ID", "leaked-agy-conv")
            .env("RELAY_STATE_DIR", "/leaked/relay/state")
            .args(["--exact", &test_name, "--nocapture"])
            .output()
            .unwrap();
        let child_stdout = String::from_utf8_lossy(&out.stdout);
        let child_stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "shim env child failed:\nstdout: {child_stdout}\nstderr: {child_stderr}"
        );
        assert!(
            child_stdout.contains("running 1 test") && child_stdout.contains("1 passed; 0 failed"),
            "shim env child did not run expected test `{test_name}`:\nstdout: {child_stdout}\nstderr: {child_stderr}"
        );
        return;
    }

    let env = TestEnv::new();
    let script = r#"
[ -z "${DUMMY_SECRET+x}" ] || { echo "leaked DUMMY_SECRET"; exit 11; }
[ -z "${ANTIGRAVITY_CONVERSATION_ID+x}" ] || { echo "leaked ANTIGRAVITY_CONVERSATION_ID"; exit 12; }
[ -z "${RELAY_STATE_DIR+x}" ] || { echo "leaked RELAY_STATE_DIR"; exit 13; }
[ -z "${TASKS_SHIM_ENV_CHILD+x}" ] || { echo "leaked TASKS_SHIM_ENV_CHILD"; exit 14; }
printf 'HOME=%s\nUSER=%s\nTASKS_PALETTE=%s\nTASKS_BIN=%s\nPATH=%s\n' \
  "$HOME" "$USER" "$TASKS_PALETTE" "$TASKS_BIN" "$PATH"
"#;
    let out = common::harness_shim(env.home.path(), env.home.path(), "agy", script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let expected_bin = assert_cmd::cargo::cargo_bin("tasks");
    assert!(
        stdout
            .lines()
            .any(|l| l == format!("HOME={}", env.home.path().display())),
        "{stdout}"
    );
    assert!(stdout.lines().any(|l| l == "USER=tester"), "{stdout}");
    assert!(
        stdout
            .lines()
            .any(|l| l == format!("TASKS_PALETTE={}", common::TEST_PALETTE)),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .any(|l| l == format!("TASKS_BIN={}", expected_bin.display())),
        "{stdout}"
    );
    assert!(
        stdout
            .lines()
            .any(|l| l.strip_prefix("PATH=").is_some_and(|p| !p.is_empty())),
        "{stdout}"
    );
}

#[test]
fn an_unreadable_registry_fails_instead_of_reading_empty() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let dir = env.home.path().join(".config/tasks");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads through any mode; the case cannot be staged there.
    let readable = std::fs::read_to_string(dir.join("projects.toml")).is_ok();
    let out = env
        .cmd(&root)
        .args(["prime", "--all-projects"])
        .output()
        .unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        return;
    }
    assert_eq!(
        out.status.code(),
        Some(1),
        "stdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "io", "{error}");
}

#[test]
fn delegated_native_commands() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Worker identity"]));
    for args in [
        vec!["start", id.as_str()],
        vec!["note", id.as_str(), "worker checkpoint", "--stamp"],
    ] {
        env.cmd(&dir)
            .env("CODEX_SESSION_ID", "root")
            .env("CODEX_THREAD_ID", "worker")
            .args(args)
            .assert()
            .success();
        let shown = env.json(&dir, &["show", &id]);
        assert_eq!(shown["claim"]["session"], "worker");
        assert_eq!(shown["claim"]["live"], true);
        assert!(shown["claim"]["pid"].is_null());
        let notes = shown["task"]["notes"].as_array().unwrap();
        assert_eq!(notes.last().unwrap()["harness_session"], "codex:worker");
        assert_eq!(
            notes.last().unwrap()["harness_session_source"],
            "CODEX_THREAD_ID"
        );
    }
}

#[test]
fn delegated_native_malformed_writes_preserve_claim_and_record() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Malformed native"]));
    env.cmd(&dir)
        .env("CODEX_THREAD_ID", "worker")
        .args(["start", &id])
        .assert()
        .success();
    let record = std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap();
    let store = std::fs::read(env.claim_store("sci")).unwrap();
    for name in ["CODEX_SESSION_ID", "CODEX_THREAD_ID"] {
        for bad in ["private\nvalue", "private\tvalue", "private\u{7f}value"] {
            for args in [
                vec!["start", id.as_str()],
                vec!["done", id.as_str(), "refused"],
                vec!["park", id.as_str(), "refused"],
                vec!["edit", id.as_str(), "--status", "done"],
            ] {
                let out = env
                    .cmd(&dir)
                    .env("CODEX_THREAD_ID", "worker")
                    .env(name, bad)
                    .args(args)
                    .output()
                    .unwrap();
                assert!(!out.status.success());
                let detail = err_detail(&out);
                assert!(
                    detail.contains(name) && detail.contains("TASKS_SESSION"),
                    "{detail}"
                );
                assert!(!detail.contains("private"), "{detail}");
                assert_eq!(
                    std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap(),
                    record
                );
                assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
            }
            env.cmd(&dir)
                .env("CODEX_THREAD_ID", "worker")
                .env(name, bad)
                .args(["show", &id])
                .assert()
                .success();
        }
    }
    env.cmd(&dir)
        .env("TASKS_SESSION", "worker")
        .env("CODEX_SESSION_ID", "private\nvalue")
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["claim"]["session"], "worker");
}

#[test]
fn delegated_root_refresh_and_recovery() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Root association"]));
    let run = |root: Option<&str>, args: &[&str]| {
        let mut cmd = env.cmd(&dir);
        cmd.env("CODEX_THREAD_ID", "worker");
        if let Some(root) = root {
            cmd.env("CODEX_SESSION_ID", root);
        }
        cmd.args(args).output().unwrap()
    };
    assert!(run(Some("root"), &["start", &id]).status.success());
    assert_eq!(
        env.json(&dir, &["show", &id])["claim"]["root_session"],
        "codex:root"
    );
    assert!(run(None, &["start", &id]).status.success());
    assert_eq!(
        env.json(&dir, &["show", &id])["claim"]["root_session"],
        "codex:root"
    );
    let record = std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap();
    let store = std::fs::read(env.claim_store("sci")).unwrap();
    for args in [
        vec!["start", id.as_str()],
        vec!["start", id.as_str(), "--force", "--reason", "same owner"],
    ] {
        let refused = run(Some("private-other"), &args);
        assert!(!refused.status.success());
        let detail = err_detail(&refused);
        assert!(
            detail.contains("CODEX_SESSION_ID")
                && detail.contains("tasks show")
                && detail.contains("park"),
            "{detail}"
        );
        assert!(!detail.contains("private-other") && !detail.contains("codex:root"));
        assert_eq!(
            std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap(),
            record
        );
        assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
    }
    assert!(
        run(Some("other"), &["park", &id, "intentional reassociation"])
            .status
            .success()
    );
    assert!(run(Some("other"), &["start", &id]).status.success());
    assert_eq!(
        env.json(&dir, &["show", &id])["claim"]["root_session"],
        "codex:other"
    );
    let opaque = id_of(env.json(&dir, &["add", "Opaque root"]));
    assert!(run(Some("codex:x"), &["start", &opaque]).status.success());
    assert_eq!(
        env.json(&dir, &["show", &opaque])["claim"]["root_session"],
        "codex:codex:x"
    );
    env.cmd(&dir)
        .env("CODEX_THREAD_ID", "rival")
        .env("CODEX_SESSION_ID", "rival-root")
        .args([
            "start",
            &id,
            "--force",
            "--reason",
            "distinct owner takeover",
        ])
        .assert()
        .success();
    assert_eq!(
        env.json(&dir, &["show", &id])["claim"]["root_session"],
        "codex:rival-root"
    );
    env.cmd(&dir)
        .env("TASKS_SESSION", "explicit")
        .env("CODEX_SESSION_ID", "ignored-root")
        .args(["start", &id, "--force", "--reason", "explicit takeover"])
        .assert()
        .success();
    assert!(
        env.json(&dir, &["show", &id])["claim"]
            .get("root_session")
            .is_none()
    );
    let claims = env.json(&dir, &["claims"]);
    assert_eq!(
        claims["claims"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == opaque)
            .unwrap()["root_session"],
        "codex:codex:x"
    );
    let prime = env.json(&dir, &["prime"]);
    assert_eq!(
        prime["doing"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == opaque)
            .unwrap()["claim"]["root_session"],
        "codex:codex:x"
    );
}

#[test]
fn delegated_root_invalid_read_owns_no_holds() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    hold_vocab(&dir);
    let holder = id_of(env.json(&dir, &["add", "Holder", "--need", "quiet"]));
    let next = id_of(env.json(&dir, &["add", "Next", "--need", "quiet"]));
    env.cmd(&dir)
        .env("CODEX_SESSION_ID", "root")
        .env("CODEX_THREAD_ID", "worker")
        .args(["start", &holder])
        .assert()
        .success();
    let record = std::fs::read(dir.join(format!("tasks/{holder}.md"))).unwrap();
    let store = std::fs::read(env.claim_store("sci")).unwrap();
    let valid = env
        .cmd(&dir)
        .env("CODEX_SESSION_ID", "root")
        .env("CODEX_THREAD_ID", "worker")
        .args(["ready"])
        .output()
        .unwrap();
    let valid: serde_json::Value = serde_json::from_slice(&valid.stdout).unwrap();
    assert!(
        valid["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == next)
    );
    for args in [
        vec!["ready"],
        vec!["prime"],
        vec!["next"],
        vec!["show", holder.as_str()],
        vec!["claims"],
    ] {
        let out = env
            .cmd(&dir)
            .env("CODEX_SESSION_ID", "private\nroot")
            .env("CODEX_THREAD_ID", "worker")
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        if args[0] == "ready" || args[0] == "prime" {
            let rows = if args[0] == "ready" {
                &v["tasks"]
            } else {
                &v["ready"]
            };
            assert!(
                !rows.as_array().unwrap().iter().any(|t| t["id"] == next),
                "{v}"
            );
        } else if args[0] == "next" {
            assert!(v["next"].is_null(), "{v}");
        }
        assert_eq!(
            std::fs::read(dir.join(format!("tasks/{holder}.md"))).unwrap(),
            record
        );
        assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
    }
}

#[test]
fn delegated_relay_ownership() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    hold_vocab(&dir);
    let id = id_of(env.json(&dir, &["add", "Worker", "--need", "quiet"]));
    let closed = id_of(env.json(&dir, &["add", "Worker closes"]));
    let proof_closed = id_of(env.json(&dir, &["add", "Proof closes"]));
    let parked = id_of(env.json(&dir, &["add", "Worker parks"]));
    let contender = id_of(env.json(&dir, &["add", "Sibling hold", "--need", "quiet"]));
    let state = relay_on(&env);
    let script = format!(
        r#"set -e
{}
export CODEX_SESSION_ID=private-root CODEX_THREAD_ID=private-worker
write_registry
cp tasks/{id}.md "$HOME/before.md"
if "$TASKS_BIN" start {id} > "$HOME/root.out" 2> "$HOME/root.err"; then exit 90; fi
cmp tasks/{id}.md "$HOME/before.md"
test ! -f "$HOME/.local/state/tasks/claims/sci.toml"
SESSION=unrelated-row AGENT_ID=codex:unrelated-row
write_registry
if "$TASKS_BIN" start {id} > "$HOME/unrelated.out" 2> "$HOME/unrelated.err"; then exit 91; fi
cmp tasks/{id}.md "$HOME/before.md"
test ! -f "$HOME/.local/state/tasks/claims/sci.toml"
SESSION=private-worker AGENT_ID=codex:private-worker
write_registry
"$TASKS_BIN" start {id}
"$TASKS_BIN" start {closed}
"$TASKS_BIN" start {proof_closed}
"$TASKS_BIN" start {parked}
"$TASKS_BIN" show {id} > "$HOME/acquired.json"
SESSION=sibling AGENT_ID=codex:sibling
write_registry
cp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
cp tasks/{contender}.md "$HOME/before-contender.md"
if CODEX_THREAD_ID=sibling "$TASKS_BIN" start {contender} > "$HOME/hold.out" 2> "$HOME/hold.err"; then exit 92; fi
cmp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
cmp tasks/{contender}.md "$HOME/before-contender.md"
rm "$RELAY_STATE_DIR/agents.json"
refuse() {{
    cp tasks/{id}.md "$HOME/before.md"
    cp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
    if "$TASKS_BIN" "$@" > "$HOME/refuse.out" 2> "$HOME/refuse.err"; then exit 93; fi
    cmp tasks/{id}.md "$HOME/before.md"
    cmp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
}}
for mode in sibling session-only absent invalid-root invalid-thread; do
    unset CODEX_SESSION_ID CODEX_THREAD_ID
    case "$mode" in
        sibling) export CODEX_SESSION_ID=private-root CODEX_THREAD_ID=sibling ;;
        session-only) export CODEX_SESSION_ID=private-worker ;;
        absent) : ;;
        invalid-root) CODEX_SESSION_ID='private
root'; export CODEX_SESSION_ID CODEX_THREAD_ID=private-worker ;;
        invalid-thread) CODEX_THREAD_ID='private
thread'; export CODEX_SESSION_ID=private-root CODEX_THREAD_ID ;;
    esac
    refuse start {id}
    refuse park {id} refused
    refuse done {id} refused
    refuse edit {id} --status done
    refuse edit {id} --need owner
    cp "$HOME/refuse.err" "$HOME/error-$mode.json"
    cp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
    "$TASKS_BIN" note {id} "skipped heartbeat $mode" --stamp > "$HOME/note-$mode.json"
    cmp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
done
# An exact explicit owner can recover without fabricating a thread or pid.
unset CODEX_THREAD_ID CODEX_SESSION_ID
TASKS_SESSION=codex:private-worker "$TASKS_BIN" start {closed}
export CODEX_THREAD_ID=private-worker CODEX_SESSION_ID=changed-proof-root
"$TASKS_BIN" start {id}
"$TASKS_BIN" edit {id} --need owner
"$TASKS_BIN" edit {proof_closed} --need quiet
"$TASKS_BIN" show {proof_closed} > "$HOME/proof-hold.json"
"$TASKS_BIN" show {id} > "$HOME/continued.json"
"$TASKS_BIN" note {id} 'matching proof heartbeat' --stamp > "$HOME/owner-note.json"
TASKS_SESSION=codex:private-worker "$TASKS_BIN" done {closed} recovered
"$TASKS_BIN" done {proof_closed} landed
"$TASKS_BIN" park {parked} 'controller reviews' --waiting-on agent
"$TASKS_BIN" park {id} 'release all holds' --waiting-on agent
"$TASKS_BIN" claims > "$HOME/released.json"
"#,
        shim_env(&state, "codex", "private-root")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let root_error = env.read(env.home.path(), "root.err");
    assert!(
        root_error.contains("no row for this Codex worker thread")
            && root_error.contains("TASKS_SESSION"),
        "{root_error}"
    );
    assert!(!root_error.contains("private-root") && !root_error.contains("private-worker"));
    let unrelated = env.read(env.home.path(), "unrelated.err");
    assert!(unrelated.contains("native actor hint") && unrelated.contains("TASKS_SESSION"));
    assert!(
        !unrelated.contains("worker thread")
            && !unrelated.contains("unrelated-row")
            && !unrelated.contains("private-worker")
    );
    assert!(env.read(env.home.path(), "hold.err").contains("need_held"));
    let acquired: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "acquired.json")).unwrap();
    assert_eq!(acquired["claim"]["session"], "codex:private-worker");
    assert_eq!(acquired["claim"]["root_session"], "codex:private-root");
    assert_eq!(acquired["claim"]["live"], true);
    let continued: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "continued.json")).unwrap();
    assert_eq!(continued["claim"]["session"], "codex:private-worker");
    assert_eq!(continued["claim"]["root_session"], "codex:private-root");
    assert_eq!(continued["claim"]["holds"], serde_json::json!(["quiet"]));
    for mode in [
        "sibling",
        "session-only",
        "absent",
        "invalid-root",
        "invalid-thread",
    ] {
        let note: serde_json::Value =
            serde_json::from_str(&env.read(env.home.path(), &format!("note-{mode}.json"))).unwrap();
        assert!(
            warnings_of(&note)
                .iter()
                .any(|w| w.contains("heartbeat") && w.contains("not refreshed")),
            "{note}"
        );
    }
    for (mode, name) in [
        ("invalid-root", "CODEX_SESSION_ID"),
        ("invalid-thread", "CODEX_THREAD_ID"),
    ] {
        let error = env.read(env.home.path(), &format!("error-{mode}.json"));
        assert!(
            error.contains(name) && error.contains("TASKS_SESSION"),
            "{error}"
        );
        assert!(
            !error.contains("private-worker") && !error.contains("private-root"),
            "{error}"
        );
        assert!(
            !error.contains("private\\nroot") && !error.contains("private\\nthread"),
            "{error}"
        );
    }
    let proof_hold: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "proof-hold.json")).unwrap();
    assert_eq!(proof_hold["claim"]["holds"], serde_json::json!(["quiet"]));
    let own: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "owner-note.json")).unwrap();
    assert!(
        !warnings_of(&own).iter().any(|w| w.contains("heartbeat")),
        "{own}"
    );
    let released: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "released.json")).unwrap();
    assert!(released["claims"].as_array().unwrap().is_empty());
    assert_eq!(env.json(&dir, &["show", &closed])["task"]["status"], "done");
}

/// Spec round 1 finding: relay creates a worker's row even when its root row is absent, so a
/// lone worker row can qualify on the shared process. A command without that worker's thread
/// (a controller or sibling missing its exports) must not resolve as the worker, and its
/// refusals must leave the claim store and every record byte-identical.
#[test]
fn delegated_relay_sole_worker_row_needs_its_thread() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let free = id_of(env.json(&dir, &["add", "Free"]));
    let held = id_of(env.json(&dir, &["add", "Held by the worker"]));
    let state = relay_on(&env);
    let script = format!(
        r#"set -e
{}
SCOPE=worker ROOT_ID=codex:private-root
export SCOPE ROOT_ID
write_registry
CODEX_SESSION_ID=private-root CODEX_THREAD_ID=private-worker "$TASKS_BIN" start {held}
"$TASKS_BIN" show {held} > "$HOME/held.json"
refuse() {{
    cp tasks/{free}.md "$HOME/before-free.md"
    cp tasks/{held}.md "$HOME/before-held.md"
    cp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
    if "$TASKS_BIN" "$@" > "$HOME/refuse.out" 2> "$HOME/refuse.err"; then exit 93; fi
    cmp tasks/{free}.md "$HOME/before-free.md"
    cmp tasks/{held}.md "$HOME/before-held.md"
    cmp "$HOME/.local/state/tasks/claims/sci.toml" "$HOME/before.toml"
}}
for mode in absent session-only matching-session; do
    unset CODEX_SESSION_ID CODEX_THREAD_ID
    case "$mode" in
        absent) : ;;
        session-only) export CODEX_SESSION_ID=private-root ;;
        matching-session) export CODEX_SESSION_ID=private-worker ;;
    esac
    refuse start {free}
    cp "$HOME/refuse.err" "$HOME/start-$mode.err"
    refuse park {held} refused
    refuse done {held} refused
done
"#,
        shim_env(&state, "codex", "private-worker")
    );
    let out = common::harness_shim(&dir, env.home.path(), "codex", &script);
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let held: serde_json::Value =
        serde_json::from_str(&env.read(env.home.path(), "held.json")).unwrap();
    assert_eq!(held["claim"]["session"], "codex:private-worker");
    let absent = env.read(env.home.path(), "start-absent.err");
    assert!(
        absent.contains("Codex worker row")
            && absent.contains("CODEX_THREAD_ID")
            && absent.contains("TASKS_SESSION"),
        "{absent}"
    );
    let session_only = env.read(env.home.path(), "start-session-only.err");
    assert!(session_only.contains("native actor hint"), "{session_only}");
    // The worker's own id as a session export passes the ordinary hint check; only the
    // worker-thread guard refuses it.
    let matching_session = env.read(env.home.path(), "start-matching-session.err");
    assert!(
        matching_session.contains("Codex worker row")
            && matching_session.contains("CODEX_THREAD_ID"),
        "{matching_session}"
    );
    for error in [&absent, &session_only, &matching_session] {
        assert!(
            !error.contains("private-worker") && !error.contains("private-root"),
            "{error}"
        );
    }
}

#[test]
fn delegated_worker_handoff_and_takeover() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    hold_vocab(&dir);
    let id = id_of(env.json(&dir, &["add", "Worker handoff", "--need", "quiet"]));
    let controller = id_of(env.json(&dir, &["add", "Controller"]));
    let contender = id_of(env.json(&dir, &["add", "Controller hold", "--need", "quiet"]));
    let run = |thread: &str, args: &[&str]| {
        env.cmd(&dir)
            .env("CODEX_SESSION_ID", "root")
            .env("CODEX_THREAD_ID", thread)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(run("worker", &["start", &id]).status.success());
    assert!(run("root", &["start", &controller]).status.success());
    let held = env.json(&dir, &["show", &id]);
    assert_eq!(held["claim"]["session"], "worker");
    assert_eq!(held["claim"]["live"], true);
    assert_eq!(held["claim"]["root_session"], "codex:root");
    assert_eq!(held["claim"]["holds"], serde_json::json!(["quiet"]));
    for (actor, target) in [("root", &id), ("worker", &controller)] {
        let record = std::fs::read(dir.join(format!("tasks/{target}.md"))).unwrap();
        let store = std::fs::read(env.claim_store("sci")).unwrap();
        for args in [
            vec!["done", target, "premature"],
            vec!["park", target, "premature"],
            vec!["edit", target, "--status", "done"],
            vec!["edit", target, "--need", "owner"],
        ] {
            let out = run(actor, &args);
            assert!(!out.status.success());
            assert_eq!(err_kind(&out), "claimed");
            assert_eq!(
                std::fs::read(dir.join(format!("tasks/{target}.md"))).unwrap(),
                record
            );
            assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
        }
    }
    let store = std::fs::read(env.claim_store("sci")).unwrap();
    let record = std::fs::read(dir.join(format!("tasks/{contender}.md"))).unwrap();
    assert_eq!(err_kind(&run("root", &["start", &contender])), "need_held");
    assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
    assert_eq!(
        std::fs::read(dir.join(format!("tasks/{contender}.md"))).unwrap(),
        record
    );
    assert!(
        run("root", &["note", &id, "foreign note", "--stamp"])
            .status
            .success()
    );
    assert_eq!(
        std::fs::read(env.claim_store("sci")).unwrap(),
        store,
        "foreign note cannot heartbeat"
    );
    assert!(run("worker", &["start", &id]).status.success());
    assert!(
        run("worker", &["note", &id, "owner heartbeat", "--stamp"])
            .status
            .success()
    );
    assert!(
        run(
            "worker",
            &["park", &id, "controller reviews", "--waiting-on", "agent"]
        )
        .status
        .success()
    );
    assert!(env.json(&dir, &["show", &id])["claim"].is_null());
    assert!(run("root", &["start", &id]).status.success());
    assert!(run("root", &["done", &id, "reviewed"]).status.success());
    assert!(
        run("root", &["start", &contender]).status.success(),
        "park/done released worker's hold"
    );
    assert!(run("root", &["done", &contender]).status.success());

    let own_done = id_of(env.json(&dir, &["add", "Worker closes own work"]));
    assert!(run("worker", &["start", &own_done]).status.success());
    assert!(
        run("worker", &["done", &own_done, "completed"])
            .status
            .success()
    );
    assert!(env.json(&dir, &["show", &own_done])["claim"].is_null());

    let public_park = id_of(env.json(&dir, &["add", "Public handoff"]));
    assert!(run("worker", &["start", &public_park]).status.success());
    assert!(
        run(
            "worker",
            &[
                "park",
                &public_park,
                "controller starts and reviews",
                "--waiting-on",
                "agent"
            ]
        )
        .status
        .success()
    );
    let next = run("third-agent", &["next"]);
    assert!(next.status.success());
    let next: serde_json::Value = serde_json::from_slice(&next.stdout).unwrap();
    assert_eq!(next["next"]["task"]["id"], public_park);
    let parked = run("third-agent", &["list", "--parked"]);
    assert!(parked.status.success());
    let parked: serde_json::Value = serde_json::from_slice(&parked.stdout).unwrap();
    assert!(
        parked["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == public_park)
    );
    assert!(
        run("third-agent", &["start", &public_park])
            .status
            .success()
    );
    assert!(run("third-agent", &["done", &public_park]).status.success());

    let abandoned = id_of(env.json(&dir, &["add", "Worker left claim"]));
    assert!(run("worker", &["start", &abandoned]).status.success());
    let record = std::fs::read(dir.join(format!("tasks/{abandoned}.md"))).unwrap();
    let store = std::fs::read(env.claim_store("sci")).unwrap();
    assert!(
        !run("root", &["done", &abandoned, "premature"])
            .status
            .success()
    );
    assert_eq!(
        std::fs::read(dir.join(format!("tasks/{abandoned}.md"))).unwrap(),
        record
    );
    assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
    assert!(
        run(
            "root",
            &[
                "start",
                &abandoned,
                "--force",
                "--reason",
                "finished worker left a live claim"
            ]
        )
        .status
        .success()
    );
    assert_eq!(
        env.json(&dir, &["show", &abandoned])["claim"]["session"],
        "root"
    );
    assert!(
        run("root", &["done", &abandoned, "reviewed"])
            .status
            .success()
    );
    let shown = env.json(&dir, &["show", &abandoned]);
    assert!(shown["task"]["notes"].as_array().unwrap().iter().any(|n| {
        n["text"]
            .as_str()
            .unwrap()
            .contains("finished worker left a live claim")
    }));
    assert!(run("root", &["done", &controller]).status.success());
    assert!(
        env.json(&dir, &["claims"])["claims"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn pid_view_of_an_exported_pid_is_recorded_only_in_the_initial_namespace() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.cmd(&sci)
        .env("TASKS_SESSION", "viewer")
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    let claim = stored_claim(&env, "sci", &id);
    // The test process is the binary's parent, so the binary shares its view.
    assert_eq!(pid_view_of(&claim), exported_pid_view(), "{claim}");
}

/// The evidence a write records for the exported pid 4194303, which no process holds:
/// the initial namespace numbers every pid, so there it is refuted and the claim goes
/// pid-less (tasks-f11052); anywhere else it may be an outer namespace's, so it is kept
/// with no view.
fn assert_missing_exported_pid(claim: &toml::Value) {
    let kept = exported_pid_view().is_none().then_some(4194303);
    assert_eq!(
        claim.get("pid").and_then(|v| v.as_integer()),
        kept,
        "{claim}"
    );
    assert_eq!(pid_view_of(claim), None, "{claim}");
    assert!(claim.get("pid_start").is_none(), "{claim}");
}

#[test]
fn pid_view_heartbeat_with_a_missing_pid_drops_it_only_where_the_view_refutes_it() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    for pid in [std::process::id().to_string(), "4194303".to_string()] {
        env.cmd(&sci)
            .env("TASKS_SESSION", "viewer")
            .env("TASKS_SESSION_PID", pid)
            .args(["start", &id])
            .assert()
            .success();
    }
    assert_missing_exported_pid(&stored_claim(&env, "sci", &id));
    // Whatever the evidence, the write refreshed the claim: another session is refused.
    let out = env
        .cmd(&sci)
        .env("TASKS_SESSION", "intruder")
        .args(["start", &id])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
}

#[test]
fn pid_view_follows_a_new_pid_reported_through_a_note() {
    // Plan round 1, P1: an ordinary write by the holder is a heartbeat too, and must
    // apply the evidence rules rather than keep tracking the old process.
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.cmd(&sci)
        .env("TASKS_SESSION", "viewer")
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    let before = stored_claim(&env, "sci", &id);

    // Same pid: the recorded evidence stays.
    env.cmd(&sci)
        .env("TASKS_SESSION", "viewer")
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["note", &id, "same process"])
        .assert()
        .success();
    let same = stored_claim(&env, "sci", &id);
    for field in ["pid", "pid_start", "boot_id", "pid_view"] {
        assert_eq!(same.get(field), before.get(field), "{field}: {same}");
    }

    // A different pid this write cannot establish: tracked with no view, or dropped
    // where this view refutes it; never the old process's evidence.
    env.cmd(&sci)
        .env("TASKS_SESSION", "viewer")
        .env("TASKS_SESSION_PID", "4194303")
        .args(["note", &id, "new process"])
        .assert()
        .success();
    assert_missing_exported_pid(&stored_claim(&env, "sci", &id));
}

#[test]
fn an_unverifiable_claim_is_held_not_pruned_or_taken() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let held = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    let other = id_of(env.json(&sci, &["add", "Other", "-p", "2"]));
    write_claim_in_view(&env, "sci", &held, "sandboxed", "0:1");

    // An unrelated claim write prunes nothing.
    env.cmd(&sci)
        .env("TASKS_SESSION", "bystander")
        .args(["start", &other])
        .assert()
        .success();
    assert!(stored_claim(&env, "sci", &held).get("session").is_some());

    // Another session cannot take it without --force.
    let out = env
        .cmd(&sci)
        .env("TASKS_SESSION", "bystander")
        .args(["start", &held])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("\"claimed\"")
            || String::from_utf8_lossy(&out.stderr).contains("claimed")
    );

    // tasks claims reports it held, with the reason.
    let claims = env.json(&sci, &["claims"]);
    let row = claims["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == held)
        .unwrap()
        .clone();
    assert_eq!(row["live"], true, "{row}");
    assert_eq!(row["unverified"], "recorded in another PID view", "{row}");

    // --force takes it over, and the note says how.
    env.cmd(&sci)
        .env("TASKS_SESSION", "bystander")
        .args(["start", "--force", "--reason", "sandbox gone", &held])
        .assert()
        .success();
    let shown = env.json(&sci, &["show", &held]);
    assert!(
        shown.to_string().contains("unverifiable, forced"),
        "{shown}"
    );
}

#[test]
fn an_unverifiable_claim_still_occupies_its_worktree() {
    // Plan round 1: `occupants` must count a held claim, not only a Live one, or the
    // stale-copy refusal offers a rerun or merge instead of naming the holder.
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let other = id_of(env.json(&side, &["add", "Other work", "-p", "2"]));
    as_agent(&env, &side, "agent-b")
        .args(["start", &other])
        .assert()
        .success();
    set_pid_view(&env, "sci", &other, "0:1");
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let detail = stale_detail(&env, &main, &["note", &id, "x"]);
    assert!(
        detail.contains(&other) && detail.contains("agent-b"),
        "{detail}"
    );
    assert!(detail.contains("Wait for that branch to merge"), "{detail}");
}

#[test]
fn pid_view_heartbeat_after_the_recorded_pid_died_keeps_the_claim_held() {
    // Final review, Important 1: a repeated `start` without a pid must not keep evidence
    // that already reads stale here, or another session takes the claim without --force.
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    env.cmd(&sci)
        .env("TASKS_SESSION", "owner")
        .env("TASKS_SESSION_PID", child.id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(
        pid_view_of(&stored_claim(&env, "sci", &id)),
        exported_pid_view()
    );
    // Outside the initial namespace, an exported pid records no view; stamp this process's
    // own view when known so killing `child` still makes the recorded evidence read Stale here.
    let current_view = own_pid_view();
    if exported_pid_view().is_none()
        && let Some(view) = &current_view
    {
        set_pid_view(&env, "sci", &id, view);
    }
    assert_eq!(pid_view_of(&stored_claim(&env, "sci", &id)), current_view);
    child.kill().unwrap();
    child.wait().unwrap();
    env.cmd(&sci)
        .env("TASKS_SESSION", "owner")
        .args(["start", &id])
        .assert()
        .success();
    if current_view.is_some() {
        let refreshed = stored_claim(&env, "sci", &id);
        assert_eq!(refreshed.get("pid"), None, "{refreshed}");
        assert_eq!(pid_view_of(&refreshed), None, "{refreshed}");
    }
    let out = env
        .cmd(&sci)
        .env("TASKS_SESSION", "intruder")
        .args(["start", &id])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("\"claimed\""), "{text}");
}

#[test]
fn pid_view_pidless_repeated_start_keeps_live_recorded_evidence() {
    // Review Focus 4: a repeated `start` without a pid keeps a live recorded pid, start and view.
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.cmd(&sci)
        .env("TASKS_SESSION", "owner")
        .env("TASKS_SESSION_PID", std::process::id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(
        pid_view_of(&stored_claim(&env, "sci", &id)),
        exported_pid_view()
    );
    let current_view = own_pid_view();
    if exported_pid_view().is_none()
        && let Some(view) = &current_view
    {
        set_pid_view(&env, "sci", &id, view);
    }
    let before = stored_claim(&env, "sci", &id);
    assert_eq!(pid_view_of(&before), current_view, "{before}");
    assert!(before.get("pid_start").is_some(), "{before}");

    env.cmd(&sci)
        .env("TASKS_SESSION", "owner")
        .args(["start", &id])
        .assert()
        .success();
    let after = stored_claim(&env, "sci", &id);
    for field in ["pid", "pid_start", "boot_id", "pid_view"] {
        assert_eq!(after.get(field), before.get(field), "{field}: {after}");
    }
}

#[test]
fn agy_provenance_from_another_host_reads_and_checks_clean() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Synced"]));
    let path = dir.join(format!("tasks/{id}.md"));
    let original = std::fs::read_to_string(&path).unwrap();
    let synced = format!(
        "{original}  provenance: {{\"harness_session\":\"agy:c1\",\"harness_session_source\":\"ANTIGRAVITY_CONVERSATION_ID\"}}\n- 2026-11-08T00:00:00Z (note): second\n  provenance: {{\"origin_session\":\"agy:c2\"}}\n"
    );
    std::fs::write(&path, synced).unwrap();
    let task = shown_task(&env, &dir, &id);
    assert_eq!(task["notes"][0]["harness_session"], "agy:c1");
    assert_eq!(
        task["notes"][0]["harness_session_source"],
        "ANTIGRAVITY_CONVERSATION_ID"
    );
    assert_eq!(task["notes"][1]["origin_session"], "agy:c2");
    env.check(&dir);
}
