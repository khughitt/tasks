//! End-to-end CLI tests for `release` of stale, unverifiable, and foreign claims.

use crate::cli_env::{error_as, hold_vocab, json_as, stale_detail, stamp, stored_claim, two_roots};
use crate::common::{
    TestEnv, as_agent, error_of, git, id_of, repo_with_worktree, set_pid_view, write_claim,
    write_claim_in_view,
};

#[test]
fn release_follows_the_claim_not_the_local_doing_status() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));
    // Root B's copy is the pre-claim file: still `todo`, the ordinary cross-worktree case.
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();

    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    // The same session closes it from root B, where the local status was never `doing`.
    as_agent(&env, &b, "agent-a")
        .args(["done", &id, "landed"])
        .assert()
        .success();

    assert!(
        env.json(&a, &["show", &id])["claim"].is_null(),
        "released even though this checkout never left doing"
    );
}

/// The one note `release` wrote on `id`.
fn release_note(env: &TestEnv, dir: &std::path::Path, id: &str) -> serde_json::Value {
    let shown = env.json(dir, &["show", id]);
    let notes: Vec<serde_json::Value> = shown["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["text"].as_str().unwrap().starts_with("released "))
        .cloned()
        .collect();
    assert_eq!(notes.len(), 1, "{shown}");
    notes[0].clone()
}

#[test]
fn release_removes_an_unverifiable_claim_and_records_why() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    let owner = stored_claim(&env, "sci", &id)["owner"]
        .as_str()
        .unwrap()
        .to_string();
    let before = env.json(&sci, &["show", &id])["task"].clone();

    let out = as_agent(&env, &sci, "releaser")
        .env(
            "CLAUDE_CODE_SESSION_ID",
            "11111111-2222-3333-4444-555555555555",
        )
        .args(["release", &id, "sandbox exited"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["id"], id);

    assert!(env.json(&sci, &["show", &id])["claim"].is_null());
    let note = release_note(&env, &sci, &id);
    assert_eq!(
        note["text"],
        format!(
            "released session sandboxed (owner {owner}, unverifiable: recorded in another \
             PID view); reason: sandbox exited"
        )
    );
    assert_eq!(
        note["harness_session"],
        "claude-code:11111111-2222-3333-4444-555555555555"
    );
    let after = env.json(&sci, &["show", &id])["task"].clone();
    for field in ["status", "owner"] {
        assert_eq!(after[field], before[field], "{field}");
    }

    // The next start needs no --force and records no takeover.
    json_as(&env, &sci, "next-agent", &["start", &id]);
    let shown = env.json(&sci, &["show", &id]).to_string();
    assert!(!shown.contains("took over"), "{shown}");
}

#[test]
fn release_frees_the_claims_exclusive_hold() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let holding = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let waiting = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "sandboxed", &["start", &holding]);
    set_pid_view(&env, "sci", &holding, "0:1");
    let error = error_as(&env, &sci, "agent-b", &["start", &waiting]);
    assert_eq!(error["error"]["kind"], "need_held", "{error}");

    json_as(
        &env,
        &sci,
        "releaser",
        &["release", &holding, "sandbox exited"],
    );
    json_as(&env, &sci, "agent-b", &["start", &waiting]);
}

#[test]
fn release_records_a_stale_claim_without_its_pid() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let pid = child.id().to_string();
    env.cmd(&sci)
        .env("TASKS_SESSION", "gone")
        .env("TASKS_SESSION_PID", &pid)
        .args(["start", &id])
        .assert()
        .success();
    child.kill().unwrap();
    child.wait().unwrap();
    let owner = stored_claim(&env, "sci", &id)["owner"]
        .as_str()
        .unwrap()
        .to_string();

    json_as(&env, &sci, "releaser", &["release", &id, "it died"]);
    let note = release_note(&env, &sci, &id);
    let text = note["text"].as_str().unwrap();
    assert_eq!(
        text,
        format!("released session gone (owner {owner}, stale); reason: it died")
    );
    assert!(!text.contains(&pid), "{text}");
}

#[test]
fn release_refusals_write_nothing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let free = id_of(env.json(&sci, &["add", "Free", "-p", "2"]));
    let mine = id_of(env.json(&sci, &["add", "Mine", "-p", "2"]));
    let live = id_of(env.json(&sci, &["add", "Live", "-p", "2"]));
    json_as(&env, &sci, "me", &["start", &mine]);
    json_as(&env, &sci, "other", &["start", &live]);
    let records: Vec<(String, String)> = [&free, &mine, &live]
        .iter()
        .map(|id| (id.to_string(), env.read(&sci, &format!("tasks/{id}.md"))))
        .collect();
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();

    let error = error_as(&env, &sci, "me", &["release", &free, "x"]);
    assert_eq!(error["error"]["kind"], "validation", "{error}");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(&format!("{free} has no claim"))
    );

    let error = error_as(&env, &sci, "me", &["release", &mine, "x"]);
    assert_eq!(error["error"]["kind"], "validation", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(detail.contains("is yours"), "{detail}");
    assert!(detail.contains(&format!("tasks park {mine}")), "{detail}");

    let error = error_as(&env, &sci, "me", &["release", &live, "x"]);
    assert_eq!(error["error"]["kind"], "claimed", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("only its session releases a live claim"),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("tasks start --force {live}")),
        "{detail}"
    );

    for (id, before) in &records {
        assert_eq!(&env.read(&sci, &format!("tasks/{id}.md")), before, "{id}");
    }
    assert_eq!(
        std::fs::read_to_string(env.claim_store("sci")).unwrap(),
        store
    );
}

#[test]
fn release_refuses_a_blank_reason() {
    let mut env = TestEnv::new();
    // Checked before opening any project, reading the registry, or creating a lock file.
    for why in ["", "   \t "] {
        let error = error_as(
            &env,
            env.home.path(),
            "releaser",
            &["release", "nope-000000", why, "--adopting", "../claims/bad"],
        );
        assert_eq!(error["error"]["kind"], "validation", "{why:?}: {error}");
        assert!(
            error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("needs a reason"),
            "{error}"
        );
    }
    assert!(!env.home.path().join(".local/state/tasks/claims").exists());

    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    let record = env.read(&sci, &format!("tasks/{id}.md"));
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    for why in ["", "   \t "] {
        let error = error_as(&env, &sci, "releaser", &["release", &id, why]);
        assert_eq!(error["error"]["kind"], "validation", "{why:?}: {error}");
        assert!(
            error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("needs a reason"),
            "{error}"
        );
    }
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), record);
    assert_eq!(
        std::fs::read_to_string(env.claim_store("sci")).unwrap(),
        store
    );
}

#[test]
fn release_keeps_a_quoted_reason_verbatim() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    let why = "it said \"done\"; rm -rf `x` $HOME";
    json_as(&env, &sci, "releaser", &["release", &id, why]);
    let text = release_note(&env, &sci, &id)["text"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(text.ends_with(&format!("; reason: {why}")), "{text}");
}

#[test]
fn release_without_a_record_leaves_the_claim() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    std::fs::remove_file(sci.join(format!("tasks/{id}.md"))).unwrap();
    let error = error_as(&env, &sci, "releaser", &["release", &id, "x"]);
    assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
    assert!(stored_claim(&env, "sci", &id).get("session").is_some());
}

#[test]
fn release_accepts_a_bare_suffix() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    let hex = id.strip_prefix("sci-").unwrap();
    json_as(&env, &sci, "releaser", &["release", hex, "gone"]);
    assert!(env.json(&sci, &["show", &id])["claim"].is_null());
}

#[test]
fn release_store_failure_after_the_note_names_the_rerun() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "sandboxed", &["start", &id]);
    set_pid_view(&env, "sci", &id, "0:1");
    let claims = env.claim_store("sci").parent().unwrap().to_path_buf();
    std::fs::set_permissions(&claims, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(claims.join("probe"), "").is_ok() {
        std::fs::remove_file(claims.join("probe")).unwrap();
        std::fs::set_permissions(&claims, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipped: a read-only directory is writable here (running as root)");
        return;
    }
    let error = error_as(&env, &sci, "releaser", &["release", &id, "gone"]);
    std::fs::set_permissions(&claims, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(error["error"]["kind"], "io", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.ends_with(&format!(
            "; the note on {id} landed but its claim was not removed; rerun the same \
             `tasks release` command"
        )),
        "{detail}"
    );
    assert!(stored_claim(&env, "sci", &id).get("session").is_some());
    release_note(&env, &sci, &id);
}

#[test]
fn release_from_main_skips_the_gone_sessions_claims_in_the_stale_copy_check() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let other = id_of(env.json(&main, &["add", "Other work", "-p", "2"]));
    std::fs::copy(
        main.join(format!("tasks/{other}.md")),
        side.join(format!("tasks/{other}.md")),
    )
    .unwrap();
    as_agent(&env, &side, "gone")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &side, "gone")
        .args(["start", &other])
        .assert()
        .success();
    set_pid_view(&env, "sci", &id, "0:1");
    set_pid_view(&env, "sci", &other, "0:1");
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(
        &main,
        &other,
        "2026-09-01T00:00:00Z",
        "2026-09-05T09:00:00Z",
    );
    stamp(
        &side,
        &other,
        "2026-09-01T00:00:00Z",
        "2026-09-07T10:00:00Z",
    );

    // The gone session's two claims occupy nothing for its release: both get the rerun.
    let release = ["release", id.as_str(), "sandbox exited"];
    let release_other = ["release", other.as_str(), "sandbox exited"];
    for cmd in [&release[..], &release_other[..]] {
        let detail = stale_detail(&env, &main, cmd);
        assert!(
            !detail.contains("Wait for that branch to merge"),
            "{cmd:?}: {detail}"
        );
        assert!(detail.contains("tasks -C "), "{cmd:?}: {detail}");
    }

    // A note from main still names the holder, as before.
    let detail = stale_detail(&env, &main, &["note", &id, "x"]);
    assert!(detail.contains("Wait for that branch to merge"), "{detail}");

    // Another session's live claim there still occupies it.
    let third = id_of(env.json(&side, &["add", "Third", "-p", "2"]));
    as_agent(&env, &side, "agent-c")
        .args(["start", &third])
        .assert()
        .success();
    let detail = stale_detail(&env, &main, &release);
    assert!(detail.contains("Wait for that branch to merge"), "{detail}");
    assert!(detail.contains("agent-c"), "{detail}");

    // The printed reruns, made where the newer copies are, both succeed.
    for (cmd, target) in [(&release[..], &id), (&release_other[..], &other)] {
        as_agent(&env, &side, "releaser")
            .args(cmd)
            .assert()
            .success();
        assert!(env.json(&side, &["show", target])["claim"].is_null());
    }
}

#[test]
fn release_from_main_keeps_another_sandboxs_sid_claim_as_an_occupant() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let other = id_of(env.json(&side, &["add", "Second sandbox", "-p", "2"]));
    as_agent(&env, &side, "sid:1")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &side, "sid:1")
        .args(["start", &other])
        .assert()
        .success();
    set_pid_view(&env, "sci", &id, "0:1");
    set_pid_view(&env, "sci", &other, "0:2");
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");

    // Two sandboxes can both be `sid:1`, so releasing `id` must not skip `other`.
    let release = ["release", id.as_str(), "sandbox a exited"];
    let detail = stale_detail(&env, &main, &release);
    assert!(detail.contains("Wait for that branch to merge"), "{detail}");
    assert!(detail.contains(&other), "{detail}");

    // Once `other` is released in `side`, `id`'s own `sid:1` claim is skipped as usual.
    as_agent(&env, &side, "releaser")
        .args(["release", &other, "sandbox b exited"])
        .assert()
        .success();
    let detail = stale_detail(&env, &main, &release);
    assert!(
        !detail.contains("Wait for that branch to merge"),
        "{detail}"
    );
    assert!(detail.contains("tasks -C "), "{detail}");
}

#[test]
fn release_is_named_by_ready_next_retire_and_rename_for_an_unverifiable_claim_only() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let held = id_of(env.json(&sci, &["add", "Held", "-p", "1"]));
    // A todo record with a claim, as a main checkout sees one while a worktree holds it.
    write_claim_in_view(&env, "sci", &held, "sandboxed", "0:1");
    let hint = format!("tasks release {held} \"<why>\"");

    // Decoded strings: serialized JSON would escape the hint's quotation marks.
    let warnings = |out: &serde_json::Value| -> Vec<String> {
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|warning| warning.as_str().unwrap().to_string())
            .collect()
    };
    for command in [&["ready"][..], &["next"][..]] {
        let out = env.json(&sci, command);
        let list = warnings(&out);
        assert!(
            list.iter().any(|w| w.contains(&hint)),
            "{command:?}: {list:?}"
        );
        // The holder's own session never gets a `tasks release` hint, since release refuses "yours".
        let own = json_as(&env, &sci, "sandboxed", command);
        let own_list = warnings(&own);
        assert!(
            !own_list.iter().any(|w| w.contains("tasks release")),
            "{command:?}: {own_list:?}"
        );
    }
    for command in [
        &["retire", "--reason", "over"][..],
        &["rename", "sci", "lab"][..],
    ] {
        let error = error_of(&env, &sci, command);
        assert_eq!(error["error"]["kind"], "claimed", "{command:?}: {error}");
        assert!(
            error["error"]["detail"].as_str().unwrap().contains(&hint),
            "{command:?}: {error}"
        );
        let own_error = error_as(&env, &sci, "sandboxed", command);
        assert_eq!(
            own_error["error"]["kind"], "claimed",
            "{command:?}: {own_error}"
        );
        assert!(
            !own_error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("tasks release"),
            "{command:?}: {own_error}"
        );
    }

    // Clear the unverifiable claim so the live-claim check below sees only `live`.
    json_as(&env, &sci, "releaser", &["release", &held, "gone"]);

    // A live claim keeps the old wording everywhere (ready, next, retire, rename).
    let live = id_of(env.json(&sci, &["add", "Live", "-p", "1"]));
    write_claim(&env, "sci", &live, "agent-b", true);
    for command in [&["ready"][..], &["next"][..]] {
        let list = warnings(&env.json(&sci, command));
        assert!(
            list.iter().any(|w| w.contains(&format!("{live} omitted"))),
            "{command:?}: {list:?}"
        );
        assert!(
            !list
                .iter()
                .any(|w| w.contains(&format!("tasks release {live}"))),
            "{command:?}: {list:?}"
        );
    }
    for command in [
        &["retire", "--reason", "over"][..],
        &["rename", "sci", "lab"][..],
    ] {
        let error = error_of(&env, &sci, command);
        assert_eq!(error["error"]["kind"], "claimed", "{command:?}: {error}");
        assert!(
            !error["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("tasks release"),
            "{command:?}: {error}"
        );
    }
}

#[test]
fn release_of_a_record_only_in_the_holders_worktree_names_the_rerun_there() {
    // Final review, Minor 6 re-graded Important: the hints rename, retire and ready print
    // must not dead-end in a bare task_not_found when the record lives in the gone
    // holder's worktree. Re-review: "not found" comes first, and the printed command,
    // pasted into a shell from the main checkout, works for a path with a space.
    let mut env = TestEnv::new();
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("side wt");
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
    let id = id_of(env.json(&side, &["add", "Side only", "-p", "2"]));
    as_agent(&env, &side, "gone")
        .args(["start", &id])
        .assert()
        .success();
    set_pid_view(&env, "sci", &id, "0:1");

    let error = error_of(&env, &main, &["release", &id, "sandbox exited"]);
    assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.starts_with(&format!("task {id} not found; the claim stays. ")),
        "{detail}"
    );
    assert!(stored_claim(&env, "sci", &id).get("session").is_some());

    // The printed command, split as a POSIX shell splits it and run from main, releases.
    let at = detail.find("`tasks -C ").expect("a rerun") + 1;
    let line = &detail[at..at + detail[at..].find('`').unwrap()];
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "for word in {}; do printf '%s\\0' \"$word\"; done",
            line.strip_prefix("tasks ").unwrap()
        ))
        .output()
        .unwrap();
    let words: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .split_terminator('\0')
        .map(|word| match word {
            "<why>" => "sandbox exited".to_string(),
            other => other.to_string(),
        })
        .collect();
    assert_eq!(words[1], side.to_str().unwrap(), "{words:?}");
    let out = env
        .cmd(&main)
        .env("TASKS_SESSION", "releaser")
        .args(&words)
        .output()
        .unwrap();
    assert!(out.status.success(), "{words:?}: {out:?}");
    assert!(env.json(&side, &["show", &id])["claim"].is_null());
}
