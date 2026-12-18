//! End-to-end CLI tests for stale-copy refusals and multi-checkout worktree coordination.

use crate::cli_env::{claim_worktree, stale_detail, stamp, two_roots};
use crate::common;
use crate::common::{
    TestEnv, as_agent, editor_script, error_of, git, id_of, relay_on, repo_with_worktree,
    repo_with_worktree_as, shim_env, warnings_of,
};

#[test]
pub(crate) fn start_warns_when_a_repo_with_several_worktrees_leaves_the_claim_uncommitted() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    git(&sci, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    git(&sci, &["add", "-A"]);
    git(&sci, &["commit", "-qm", "seed"]);

    let v = env.json(&sci, &["start", &id]);
    assert!(
        !v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("worktree")),
        "a single-worktree repo has nothing to warn about: {v}"
    );
    git(&sci, &["commit", "-qam", "start"]);

    git(
        &sci,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            sci.join("wt").to_str().unwrap(),
        ],
    );
    let other = id_of(env.json(&sci, &["add", "U", "-p", "2"]));
    git(&sci, &["add", "-A"]);
    git(&sci, &["commit", "-qm", "add U"]);

    let v = env.json(&sci, &["start", &other]);
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&other) && w.contains("worktree")
        }),
        "{v}"
    );
}

#[test]
fn start_in_a_worktree_branched_after_the_record_was_committed_does_not_warn() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let branching = |v: &serde_json::Value| {
        warnings_of(v)
            .iter()
            .any(|w| w.contains("before branching"))
    };

    let v = env.json(&side, &["start", &id]);
    assert!(
        !branching(&v),
        "the record reached HEAD before branching: {v}"
    );
    env.json(&side, &["park", &id, "next"]);
    let v = env.json(&side, &["start", &id]);
    assert!(!branching(&v), "a resume in the same worktree: {v}");

    // A record the worktree's HEAD lacks still warns there.
    let fresh = id_of(env.json(&side, &["add", "U", "-p", "2"]));
    let v = env.json(&side, &["start", &fresh]);
    assert!(branching(&v), "{v}");

    // And the main checkout still warns about a record it has not committed.
    let other = id_of(env.json(&main, &["add", "V", "-p", "2"]));
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "add V"]);
    let v = env.json(&main, &["start", &other]);
    assert!(branching(&v), "{v}");
}

#[test]
pub(crate) fn start_reports_a_git_worktree_inspection_failure_as_a_warning() {
    use std::os::unix::fs::PermissionsExt;

    let mut env = TestEnv::new();
    let sci = env.init("sci");
    git(&sci, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    git(&sci, &["add", "-A"]);
    git(&sci, &["commit", "-qm", "seed"]);

    let bin = tempfile::tempdir().unwrap();
    let fake_git = bin.path().join("git");
    std::fs::write(
        &fake_git,
        "#!/bin/sh\nif [ \"$1 $2\" = \"worktree list\" ]; then echo broken >&2; exit 42; fi\nPATH=${PATH#*:} exec git \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake_git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );

    let output = env
        .cmd(&sci)
        .env("PATH", path)
        .args(["start", &id])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&id) && w.contains("worktree list failed") && w.contains("broken")
        }),
        "{v}"
    );
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "doing");
}

#[test]
fn park_in_one_worktree_start_and_done_in_another_leaves_nothing_parked() {
    let mut env = TestEnv::new();
    let (a, b) = two_roots(&mut env);
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));
    std::fs::copy(
        a.join(format!("tasks/{id}.md")),
        b.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    as_agent(&env, &a, "agent-a")
        .args(["park", &id, "next"])
        .assert()
        .success();
    assert_eq!(env.json(&b, &["prime"])["parked"][0]["id"], id);
    as_agent(&env, &b, "agent-b")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &b, "agent-b")
        .args(["done", &id, "landed"])
        .assert()
        .success();
    let prime = env.json(&a, &["prime"]);
    assert!(prime["parked"].as_array().unwrap().is_empty(), "{prime}");
    assert!(env.json(&a, &["show", &id])["park"].is_null());
}

#[test]
fn a_task_parked_only_in_another_checkout_is_listed_from_there_and_never_next() {
    let mut env = TestEnv::new();
    let (main, wt) = two_roots(&mut env);
    let parent = id_of(env.json(&wt, &["add", "Parent", "-p", "2"]));
    env.json(&wt, &["add", "Child", "-p", "2", "--parent", &parent]);
    as_agent(&env, &wt, "agent-a")
        .args(["park", &parent, "plan the pieces"])
        .assert()
        .success();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let goal = id_of(env.json(&wt, &["add", "Goal", "-p", "2"]));
    let kid = id_of(env.json(&wt, &["add", "Kid", "-p", "2", "--parent", &goal]));
    as_agent(&env, &wt, "agent-a")
        .args(["park", &kid, "finish the kid"])
        .assert()
        .success();
    let prime = env.json(&main, &["prime"]);
    let rows = prime["parked"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let row = rows.iter().find(|r| r["id"] == parent).unwrap();
    assert_eq!(row["status"], "todo");
    assert_eq!(row["phase"], "implementing");
    assert_eq!(row["child_count"], 1, "{row}");
    assert!(
        prime["warnings"]
            .to_string()
            .contains("resume it from that checkout"),
        "{prime}"
    );
    let next = env.json(&main, &["next"]);
    assert!(next["next"].is_null());
    assert!(
        next["warnings"]
            .to_string()
            .contains("resume it from that checkout"),
        "{next}"
    );
    let by_parent = env.json(&main, &["list", "--parked", "--parent", &goal]);
    assert_eq!(by_parent["tasks"][0]["id"], kid);
    std::fs::remove_dir_all(wt.join("tasks")).unwrap();
    let prime = env.json(&main, &["prime"]);
    let row = prime["parked"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == parent)
        .unwrap()
        .clone();
    assert_eq!(row["title"], "Parent");
    assert!(row["status"].is_null() && row["phase"].is_null() && row["priority"].is_null());
    assert!(row.get("depends").is_none());
    assert_eq!(row["parallel"], false);
    assert_eq!(row["park"]["next_step"], "plan the pieces");
    assert!(
        prime["warnings"]
            .to_string()
            .contains("which is unavailable"),
        "{prime}"
    );
    let next = env.json(&main, &["next"]);
    assert!(next["next"].is_null());
    assert!(
        next["warnings"]
            .to_string()
            .contains("which is unavailable"),
        "{next}"
    );
    assert_eq!(
        env.json(&main, &["list", "--parked"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let filtered = env.json(&main, &["list", "--parked", "--tag", "x"]);
    assert!(filtered["tasks"].as_array().unwrap().is_empty());
    assert!(filtered["warnings"].to_string().contains("unavailable"));
    assert_eq!(
        env.fail(&main, &["list", "--parked", "--parent", &goal]),
        "task_not_found"
    );
}

#[test]
fn a_task_claimed_only_in_another_checkout_is_doing_in_prime_and_never_ready() {
    let mut env = TestEnv::new();
    let (main, wt) = two_roots(&mut env);
    // The registry names the main checkout, as it does for a real worktree.
    env.json(&main, &["init", "--prefix", "sci", "--force"]);
    let id = id_of(env.json(&wt, &["add", "Worktree only", "-p", "2"]));
    as_agent(&env, &wt, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    for args in [&["prime"][..], &["prime", "--all-projects"][..]] {
        let prime = env.json(&main, args);
        let doing = prime["doing"].as_array().unwrap();
        assert_eq!(doing.len(), 1, "{args:?}: {prime}");
        assert_eq!(doing[0]["id"], id);
        assert_eq!(doing[0]["title"], "Worktree only");
        assert_eq!(doing[0]["status"], "doing");
        assert_eq!(doing[0]["claim"]["worktree"], wt.to_str().unwrap());
        let expected = format!(
            "{id} is claimed in {}; resume it from that checkout",
            wt.display()
        );
        assert!(
            prime["warnings"].to_string().contains(&expected),
            "{args:?}: {prime}"
        );
    }
    let ready = env.json(&main, &["ready"]);
    assert!(ready["tasks"].as_array().unwrap().is_empty(), "{ready}");
    assert!(env.json(&main, &["next"])["next"].is_null());

    std::fs::remove_dir_all(wt.join("tasks")).unwrap();
    let prime = env.json(&main, &["prime"]);
    assert!(prime["doing"].as_array().unwrap().is_empty(), "{prime}");
    let expected = format!("{id} is claimed in {}, which is unavailable", wt.display());
    assert!(prime["warnings"].to_string().contains(&expected), "{prime}");
}

#[test]
fn a_park_whose_task_file_was_deleted_in_its_own_checkout_still_warns_unavailable() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "finish",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
        ])
        .assert()
        .success();
    std::fs::remove_file(sci.join(format!("tasks/{id}.md"))).unwrap();

    for args in [vec!["list", "--parked"], vec!["prime"], vec!["quiet"]] {
        let v = env.json(&sci, &args);
        let rows = if args[0] == "prime" {
            &v["parked"]
        } else {
            &v["tasks"]
        };
        let row = &rows.as_array().unwrap()[0];
        assert_eq!(row["id"], id, "{args:?}: {v}");
        assert!(row["status"].is_null(), "store-only: {v}");
        assert_eq!(row["title"], "T");
        assert!(
            v["warnings"]
                .to_string()
                .contains("which is unavailable; the row shows the park entry only"),
            "{args:?}: {v}"
        );
    }
}

#[test]
fn the_reported_sequence_start_then_create_the_worktree() {
    let mut env = TestEnv::new();
    let a = env.init("sci");
    let id = id_of(env.json(&a, &["add", "T", "-p", "2"]));

    // The bytes a later worktree would branch from: captured *before* the claim exists.
    let committed = env.read(&a, &format!("tasks/{id}.md"));
    as_agent(&env, &a, "agent-a")
        .args(["start", &id])
        .assert()
        .success();

    // Only now does the second worktree come into being, from the pre-start state.
    let b = env.init_forced("sci");
    std::fs::write(b.join(format!("tasks/{id}.md")), &committed).unwrap();

    let v = env.json(&b, &["prime"]);
    assert!(
        v["doing"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == id.as_str()),
        "the claim is visible in a worktree created after the start: {v}"
    );
    assert!(
        v["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&id) && w.contains("conflict")
        }),
        "and the divergence is called out: {v}"
    );
}

/// The `tasks -C …` line printed in a refusal's detail, split into words the way a POSIX
/// shell splits it, without the program name.
fn retry_words(detail: &str) -> Vec<String> {
    let at = detail.find("tasks -C ").expect("a retry");
    let line = &detail[at..];
    let line = line
        .strip_suffix("; supply the same input on stdin")
        .unwrap_or(line);
    let rest = line.strip_prefix("tasks ").unwrap();
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "for word in {rest}; do printf '%s\\0' \"$word\"; done"
        ))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .split_terminator('\0')
        .map(str::to_string)
        .collect()
}

/// A task started by `agent-a` in the main checkout, committed, and only then branched into
/// a worktree (the prescribed order). Both copies are stamped equal and old, so the next
/// write in either checkout is the newer one.
fn started_then_branched(env: &mut TestEnv) -> (std::path::PathBuf, std::path::PathBuf, String) {
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "T", "-p", "2"]));
    as_agent(env, &main, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "start"]);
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
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-02T00:00:00Z");
    }
    (main, side, id)
}

#[test]
fn a_write_from_a_copy_behind_another_checkout_refuses_and_prints_the_retry() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    // Explicit stamps: `updated` has second precision, and a real-clock race would make
    // the test flaky rather than wrong.
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let file = format!("tasks/{id}.md");
    let (main_before, side_before) = (env.read(&main, &file), env.read(&side, &file));

    for args in [
        vec!["note", id.as_str(), "it's naïve"],
        vec!["edit", id.as_str(), "-p", "1"],
        vec!["start", id.as_str()],
        vec!["done", id.as_str(), "landed"],
    ] {
        let detail = stale_detail(&env, &main, &args);
        let head = format!(
            "tasks/{id}.md in {} is newer than this copy (2026-09-07T10:00:00Z there, \
             2026-09-05T09:00:00Z here); nothing was written. Run it there: ",
            side.display()
        );
        assert!(detail.starts_with(&head), "{detail}");
        let mut expected = vec!["-C".to_string(), side.display().to_string()];
        expected.extend(args.iter().map(|arg| arg.to_string()));
        assert_eq!(retry_words(&detail), expected);
    }
    assert_eq!(env.read(&main, &file), main_before);
    assert_eq!(env.read(&side, &file), side_before);
    let store = env.claim_store("sci");
    assert!(!store.exists() || !std::fs::read_to_string(&store).unwrap().contains(&id));

    // An invocation that already named a checkout gets that `-C` replaced, not doubled.
    let detail = stale_detail(
        &env,
        &side,
        &["-C", main.to_str().unwrap(), "note", &id, "x"],
    );
    assert_eq!(
        retry_words(&detail),
        ["-C", side.to_str().unwrap(), "note", &id, "x"]
    );

    // The printed retry, run verbatim from where it was refused, lands in the newer copy.
    let detail = stale_detail(&env, &main, &["note", &id, "it's naïve"]);
    env.cmd(&main).args(retry_words(&detail)).assert().success();
    assert!(env.read(&side, &file).contains("it's naïve"));
}

#[test]
fn reviewed_writes_from_a_stale_copy_refuse_like_their_plain_forms() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let file = format!("tasks/{id}.md");
    let before = env.read(&main, &file);
    for args in [
        vec!["note", id.as_str(), "--reviewed", "x"],
        vec!["note", id.as_str(), "--no-reviewed", "x"],
        vec!["edit", id.as_str(), "--reviewed"],
        vec!["edit", id.as_str(), "--no-reviewed"],
    ] {
        stale_detail(&env, &main, &args);
        assert_eq!(env.read(&main, &file), before, "{args:?}");
    }
}

#[test]
fn a_linked_worktree_behind_the_main_checkout_leads_with_the_merge() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    let detail = stale_detail(&env, &side, &["note", &id, "x"]);
    let remedy = format!(
        "nothing was written. Commit tasks/{id}.md in {main} if it has changes, merge it into \
         this branch, then rerun here; the merge may conflict where both copies changed. Or, \
         to write in the main checkout instead: tasks -C {main} note {id} x",
        main = main.display()
    );
    assert!(detail.ends_with(&remedy), "{detail}");
}

#[test]
fn another_sessions_work_in_the_newer_checkout_withholds_the_retry() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let other = id_of(env.json(&side, &["add", "Other work", "-p", "2"]));
    as_agent(&env, &side, "agent-b")
        .args(["start", &other])
        .assert()
        .success();
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");

    // Someone else's claim, on a different task, names the newer checkout and withholds
    // the retry for non-note writes, while offering an in-place retry for `note`.
    for args in [
        vec!["start", id.as_str()],
        vec!["edit", id.as_str(), "--title", "Changed"],
        vec!["done", id.as_str(), "finished"],
    ] {
        let detail = stale_detail(&env, &main, &args);
        assert!(
            detail.contains(&other) && detail.contains("agent-b"),
            "{detail}"
        );
        assert!(detail.contains("Wait for that branch to merge"), "{detail}");
        assert!(!detail.contains("tasks -C"), "{detail}");
    }
    let detail = stale_detail(&env, &main, &["note", &id, "cross-task breadcrumb"]);
    assert!(
        detail.contains(&other) && detail.contains("agent-b"),
        "{detail}"
    );
    assert!(detail.contains("Wait for that branch to merge"), "{detail}");
    assert!(
        detail.contains("Or, to note that copy in place: tasks -C"),
        "{detail}"
    );
    let retry = retry_words(&detail);
    assert_eq!(
        retry,
        [
            "-C",
            side.to_str().unwrap(),
            "note",
            &id,
            "cross-task breadcrumb"
        ]
    );
    as_agent(&env, &main, "agent-c")
        .args(&retry)
        .assert()
        .success();
    assert_eq!(
        claim_worktree(&env, &side, &other),
        side.display().to_string()
    );
    // When both copies share a stamp with different bytes, even `note` omits `-C`.
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    let forked = stale_detail(&env, &main, &["note", &id, "forked"]);
    assert!(
        forked.contains(&other) && forked.contains("agent-b") && !forked.contains("tasks -C"),
        "{forked}"
    );
    // Restore the side stamp after the note so the remaining checks see the same fixture.
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");

    // The claim's own holder, whose shell reset to main, keeps the retry.
    let out = as_agent(&env, &main, "agent-b")
        .args(["edit", &id, "--title", "Mine"])
        .output()
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("Run it there: tasks -C"),
        "{error}"
    );

    // A foreign park with no live claim is not an active occupant: it offers the retry.
    as_agent(&env, &side, "agent-b")
        .args(["park", &other, "later"])
        .assert()
        .success();
    for args in [
        vec!["note", id.as_str(), "x"],
        vec!["edit", id.as_str(), "--title", "Changed"],
    ] {
        let out = as_agent(&env, &main, "agent-c")
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        let detail = error["error"]["detail"].as_str().unwrap();
        assert!(
            !detail.contains("is where another session works") && !detail.contains(&other),
            "{detail}"
        );
        assert!(detail.contains("Run it there: tasks -C"), "{detail}");
    }
}

#[test]
fn a_stale_refusal_reports_an_identity_resolution_failure() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let state = relay_on(&env);
    // Under a real harness ancestor, relay identity cannot resolve without its registry.
    let script = format!(
        "RELAY_STATE_DIR={}\nexport RELAY_STATE_DIR\n\"$TASKS_BIN\" note {id} x\n",
        state.display()
    );
    let out = common::harness_shim(&main, env.home.path(), "codex", &script);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "stale_copy", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("whether another session works there is unknown:")
            && detail.contains("TASKS_SESSION"),
        "{detail}"
    );
    assert!(detail.contains("Run it there: tasks -C"), "{detail}");
    assert_eq!(
        retry_words(detail),
        ["-C", side.to_str().unwrap(), "note", &id, "x"]
    );
}

#[test]
fn a_stale_refusal_reports_a_claim_store_failure_and_keeps_the_retry_valid() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let store = env.claim_store("sci");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "not a claim store").unwrap();
    let detail = stale_detail(&env, &main, &["note", &id, "it's naïve"]);
    assert!(
        detail.contains("whether another session works there is unknown:")
            && detail.contains("claim store"),
        "{detail}"
    );
    assert_eq!(
        retry_words(&detail),
        ["-C", side.to_str().unwrap(), "note", &id, "it's naïve"]
    );
}

#[test]
fn equal_stamps_with_different_bytes_refuse_with_the_merge_only() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    let sibling = side.join(format!("tasks/{id}.md"));
    let forked = std::fs::read_to_string(&sibling)
        .unwrap()
        .replace("title: T\n", "title: Forked\n");
    std::fs::write(&sibling, forked).unwrap();
    let detail = stale_detail(&env, &main, &["note", &id, "x"]);
    assert_eq!(
        detail,
        format!(
            "tasks/{id}.md in {} has the same stamp as this copy (2026-09-05T09:00:00Z) but \
             different content; same-second writes or Git conflict resolution can cause this; \
             nothing was written. Resolve the divergent histories through Git, preserving notes \
             and authoritative frontmatter. Integrate identical resolved bytes into every \
             equal-stamp sibling before rerunning here; do not edit updated to bypass the guard",
            side.display()
        )
    );
}

#[test]
fn a_write_in_the_same_second_as_the_loaded_stamp_still_moves_the_stamp_forward() {
    // tasks-cff04e: start in main, branch, and start again in the worktree within one
    // second. A stamp ahead of the clock stands in for "the same second": the worktree's
    // write must still land strictly after the copy it loaded, or both copies share a stamp
    // with different bytes and every later write refuses as a same-second fork.
    let mut env = TestEnv::new();
    let (main, side, id) = started_then_branched(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2099-01-01T00:00:00Z");
    }
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let v = env.json(&side, &["show", &id]);
    assert_eq!(v["task"]["updated"], "2099-01-01T00:00:01Z", "{v}");
    as_agent(&env, &side, "agent-a")
        .args(["note", &id, "here"])
        .assert()
        .success();
    let detail = stale_detail(&env, &main, &["note", &id, "from main"]);
    assert!(
        detail.starts_with(&format!(
            "tasks/{id}.md in {} is newer than this copy",
            side.display()
        )),
        "{detail}"
    );
}

#[test]
fn the_first_write_in_a_worktree_behind_main_leads_with_the_merge() {
    // tasks-142d2f without the protocol step: a note in main after branching, then a write
    // in the worktree by the claim's own holder.
    let mut env = TestEnv::new();
    let (main, side, id) = started_then_branched(&mut env);
    as_agent(&env, &main, "agent-a")
        .args(["note", &id, "from main"])
        .assert()
        .success();
    let out = as_agent(&env, &side, "agent-a")
        .args(["note", &id, "here"])
        .output()
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains(&format!(
            "nothing was written. Commit tasks/{id}.md in {}",
            main.display()
        )),
        "{detail}"
    );
}

#[test]
fn a_start_left_uncommitted_before_branching_leads_with_the_merge() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "T", "-p", "2"]));
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    as_agent(&env, &main, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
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
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-01T00:00:00Z");
    let out = as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains(&format!(
            "nothing was written. Commit tasks/{id}.md in {}",
            main.display()
        )),
        "{detail}"
    );
    assert!(!detail.contains("Run it there"), "{detail}");
}

#[test]
fn a_recurring_park_left_by_a_removed_worktree_is_released_by_done() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "T", "-p", "2", "--every", "7d"]));
    env.json(&main, &["start", &id]);
    env.json(&main, &["done", &id]);
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("wt");
    let side_arg = side.to_str().unwrap();
    git(&main, &["worktree", "add", "-q", "-b", "side", side_arg]);
    common::git_fixture::assert_worktree(env.home.path(), &main, &side);
    // Host A parks the next occurrence in the worktree; the record is integrated into main.
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &side, "agent-a")
        .args(["park", &id, "next"])
        .assert()
        .success();
    git(&side, &["commit", "-qam", "park"]);
    git(&main, &["merge", "-q", "--ff-only", "side"]);
    // Host B, with its own state store, closes that occurrence.
    env.cmd(&main)
        .env("XDG_STATE_HOME", env.home.path().join("host-b"))
        .args(["done", &id])
        .assert()
        .success();
    git(&main, &["commit", "-qam", "close on B"]);
    let record = main.join(format!("tasks/{id}.md"));
    let closed = std::fs::read_to_string(&record).unwrap();

    // While the worktree exists, its occurrence may still be live there: refuse, and say
    // how to release a park this closed record already covers.
    let detail = error_of(&env, &main, &["done", &id])["error"]["detail"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(detail.contains(side_arg), "{detail}");
    assert!(detail.contains("integrate"), "{detail}");
    assert_eq!(std::fs::read_to_string(&record).unwrap(), closed);

    git(&main, &["worktree", "remove", side_arg]);
    let v = env.json(&main, &["done", &id]);
    assert!(
        warnings_of(&v)
            .iter()
            .any(|w| w.contains("without recording another occurrence")),
        "{v}"
    );
    let unstamped = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|line| !line.starts_with("updated: "))
            .map(String::from)
            .collect()
    };
    assert_eq!(
        unstamped(&std::fs::read_to_string(&record).unwrap()),
        unstamped(&closed),
        "only updated changes"
    );
    let shown = env.json(&main, &["show", &id]);
    assert!(shown.get("park").is_none(), "{shown}");
    assert!(shown.get("claim").is_none(), "{shown}");
}

#[test]
fn a_refusal_names_the_newest_sibling_and_lists_the_other_newer_ones() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let third = main.join("wt2");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "third",
            third.to_str().unwrap(),
        ],
    );
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(&third, &id, "2026-09-01T00:00:00Z", "2026-09-06T10:00:00Z");
    let detail = stale_detail(&env, &main, &["note", &id, "x"]);
    assert!(
        detail.starts_with(&format!("tasks/{id}.md in {} is newer", side.display())),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("(also newer in: {})", third.display())),
        "{detail}"
    );
}

#[test]
fn a_worktree_deleted_from_disk_does_not_block_a_write() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2030-01-01T00:00:00Z");
    // Gone from disk but still listed by git: nothing there to be newer.
    std::fs::remove_dir_all(&side).unwrap();
    env.json(&main, &["note", &id, "still lands"]);
    assert!(
        env.read(&main, &format!("tasks/{id}.md"))
            .contains("still lands")
    );
}

#[test]
fn equal_stamps_with_equal_bytes_do_not_refuse() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    let v = env.json(&main, &["note", &id, "same record"]);
    assert!(!warnings_of(&v).iter().any(|w| w.contains("newer")), "{v}");
}

#[test]
fn a_checkout_that_is_merely_behind_is_not_worth_a_warning() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");

    // Writing in the *newer* checkout: the other copy holds nothing this one lacks, which
    // is the normal state of any long-lived worktree and must stay silent.
    let v = env.json(&main, &["note", &id, "onward"]);
    let warnings = warnings_of(&v);
    assert!(
        !warnings.iter().any(|w| w.contains("is newer")),
        "{warnings:?}"
    );
}

#[test]
fn a_project_below_the_repository_root_finds_its_sibling_copies() {
    let env = TestEnv::new();
    let held = tempfile::tempdir().unwrap();
    let repo = held.path().canonicalize().unwrap();
    let sub = repo.join("sub");
    std::fs::create_dir(&sub).unwrap();
    env.json(&sub, &["init", "--prefix", "sci"]);

    git(&repo, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&sub, &["add", "T", "-p", "2"]));
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-qm", "seed"]);
    let side = repo.join("wt");
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );

    stamp(&sub, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(
        &side.join("sub"),
        &id,
        "2026-09-01T00:00:00Z",
        "2026-09-05T09:00:00Z",
    );

    // The sibling's project root is the worktree root plus the project's path below the
    // repository top level, not the worktree root itself.
    let detail = stale_detail(&env, &side.join("sub"), &["note", &id, "in the worktree"]);
    let expected = format!("tasks/{id}.md in {} is newer", sub.display());
    assert!(detail.starts_with(&expected), "{detail}");
}

#[test]
fn a_sibling_copy_that_cannot_be_read_is_a_warning_and_a_missing_one_is_silent() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    let sibling = side.join(format!("tasks/{id}.md"));

    std::fs::write(&sibling, "not a task file").unwrap();
    let v = env.json(&main, &["note", &id, "first"]);
    let warnings = warnings_of(&v);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains(side.to_str().unwrap()) && w.contains("could not be read")),
        "a copy we cannot compare is not a copy we know to agree: {warnings:?}"
    );

    // A worktree branched before the task existed simply has nothing to say.
    std::fs::remove_file(&sibling).unwrap();
    let v = env.json(&main, &["note", &id, "second"]);
    let warnings = warnings_of(&v);
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("could not be read") || w.contains("is newer")),
        "{warnings:?}"
    );
}

#[test]
fn the_editor_does_not_open_on_a_copy_that_is_behind() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let opened = main.join("editor-opened");
    let editor = editor_script(&main, &format!("touch '{}'", opened.display()));
    let out = env
        .cmd(&main)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "stale_copy", "{error}");
    assert!(!opened.exists(), "the editor opened on a stale copy");
}

#[test]
fn a_failure_to_inspect_other_checkouts_is_a_warning_not_a_refusal() {
    use std::os::unix::fs::PermissionsExt;

    let mut env = TestEnv::new();
    let (main, _side, id) = repo_with_worktree(&mut env);

    let bin = tempfile::tempdir().unwrap();
    let fake_git = bin.path().join("git");
    std::fs::write(
        &fake_git,
        "#!/bin/sh\nif [ \"$1 $2\" = \"worktree list\" ]; then echo broken >&2; exit 42; fi\nPATH=${PATH#*:} exec git \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake_git, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );

    let out = env
        .cmd(&main)
        .env("PATH", path)
        .args(["note", &id, "still lands"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let warnings = warnings_of(&v);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains(&id) && w.contains("other checkouts") && w.contains("broken")),
        "{warnings:?}"
    );
    assert_eq!(
        env.json(&main, &["show", &id])["task"]["notes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn attach_from_a_copy_that_is_behind_reads_nothing_and_creates_nothing() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    std::fs::write(side.join("shot.png"), b"png").unwrap();

    let by_path = stale_detail(&env, &side, &["attach", &id, "shot.png"]);
    assert_eq!(
        retry_words(&by_path),
        ["-C", main.to_str().unwrap(), "attach", &id, "shot.png"]
    );

    let out = env
        .cmd(&side)
        .args(["attach", &id, "-", "--name", "in.txt"])
        .write_stdin("hello")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "stale_copy");
    let by_stdin = error["error"]["detail"].as_str().unwrap().to_string();
    assert!(
        by_stdin.ends_with("; supply the same input on stdin"),
        "{by_stdin}"
    );
    assert!(!side.join(format!("tasks/files/{id}")).exists());

    // Both retries, run verbatim from the same directory, land in the newer checkout: the
    // relative path still resolves, and stdin is supplied again.
    env.cmd(&side)
        .args(retry_words(&by_path))
        .assert()
        .success();
    env.cmd(&side)
        .args(retry_words(&by_stdin))
        .write_stdin("hello")
        .assert()
        .success();
    let files = main.join(format!("tasks/files/{id}"));
    assert_eq!(std::fs::read(files.join("shot.png")).unwrap(), b"png");
    assert_eq!(std::fs::read(files.join("in.txt")).unwrap(), b"hello");
}

#[test]
fn edit_body_from_stdin_on_a_copy_that_is_behind_asks_for_the_same_input() {
    let mut missing_hints = Vec::new();
    for body_args in [&["--body", "-"][..], &["--body=-"], &["-b-"]] {
        let mut env = TestEnv::new();
        let (main, side, id) = repo_with_worktree(&mut env);
        stamp(&main, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
        stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
        let out = env
            .cmd(&side)
            .args(["edit", &id])
            .args(body_args)
            .write_stdin("new body\n")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        let detail = error["error"]["detail"].as_str().unwrap();
        if !detail.ends_with("; supply the same input on stdin") {
            missing_hints.push(body_args);
        }
        env.cmd(&side)
            .args(retry_words(detail))
            .write_stdin("new body\n")
            .assert()
            .success();
        let shown = env.json(&main, &["show", &id]);
        assert!(
            shown["task"]["body"].as_str().unwrap().contains("new body"),
            "{shown}"
        );
    }
    assert!(
        missing_hints.is_empty(),
        "missing stdin hints: {missing_hints:?}"
    );
}

#[test]
fn detach_of_a_leftover_file_from_a_copy_that_is_behind_keeps_the_file() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    std::fs::write(main.join("shot.png"), b"png").unwrap();
    env.json(&main, &["attach", &id, "shot.png"]);
    env.json(&main, &["detach", &id, "shot.png", "wrong file"]);
    // An interrupted detach leaves the ledger saying "detached" with the file still there;
    // a rerun only removes the file and never saves the record.
    let leftover = main.join(format!("tasks/files/{id}/shot.png"));
    std::fs::create_dir_all(leftover.parent().unwrap()).unwrap();
    std::fs::write(&leftover, b"png").unwrap();
    let created = "2026-09-01T00:00:00Z";
    stamp(&main, &id, created, "2026-09-05T09:00:00Z");
    stamp(&side, &id, created, "2026-09-07T10:00:00Z");
    stale_detail(&env, &main, &["detach", &id, "shot.png", "wrong file"]);
    assert!(leftover.exists(), "the refusal removed the file");
}

#[test]
fn a_sibling_that_moves_ahead_while_the_editor_is_open_refuses_and_keeps_the_edit() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    for dir in [&main, &side] {
        stamp(dir, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    }
    // While the editor is open, the worktree writes. The edit also forges a far-future
    // stamp in its own copy, which must not count: the baseline is what was loaded.
    let sibling = side.join(format!("tasks/{id}.md"));
    let editor = editor_script(
        &main,
        &format!(
            "sed -i 's/^updated: .*/updated: 2030-01-01T00:00:00Z/' '{}' && \
             sed -i 's/^updated: .*/updated: 2031-01-01T00:00:00Z/; s/^title: T$/title: Edited/' \"$1\"",
            sibling.display()
        ),
    );
    let out = env
        .cmd(&main)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "stale_copy", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(detail.contains("fresh editor"), "{detail}");
    let retry = retry_words(detail);
    assert_eq!(
        retry,
        ["-C", side.to_str().unwrap(), "edit", &id, "--editor"]
    );
    let kept = detail
        .split("edit kept at ")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .expect("the kept file is named");
    assert!(
        std::fs::read_to_string(kept)
            .unwrap()
            .contains("title: Edited")
    );
    assert_eq!(env.json(&main, &["show", &id])["task"]["title"], "T");
    let recovery = editor_script(&main, &format!("cp '{kept}' \"$1\""));
    env.cmd(&main)
        .env("EDITOR", recovery)
        .args(retry)
        .assert()
        .success();
    assert_eq!(env.json(&side, &["show", &id])["task"]["title"], "Edited");
    assert!(std::path::Path::new(kept).is_file());
}

#[test]
fn the_holders_writes_move_its_claim_to_the_checkout_they_land_in() {
    let mut failures = Vec::new();
    for command in ["note", "edit", "editor", "dep", "attach", "detach"] {
        let mut env = TestEnv::new();
        let (main, side, id) = started_then_branched(&mut env);
        let before = env.json(&main, &["show", &id])["claim"].clone();
        assert_eq!(claim_worktree(&env, &main, &id), main.display().to_string());
        let mut cmd = as_agent(&env, &side, "agent-a");
        match command {
            "note" => {
                cmd.args(["note", &id, "working here"]);
            }
            "edit" => {
                cmd.args(["edit", &id, "-p", "1"]);
            }
            "editor" => {
                let editor = editor_script(&side, "sed -i 's/^priority: 2$/priority: 1/' \"$1\"");
                cmd.env("EDITOR", editor).args(["edit", &id, "--editor"]);
            }
            "dep" => {
                let dependency = id_of(env.json(&side, &["add", "Dependency"]));
                cmd.args(["dep", &id, "--on", &dependency]);
            }
            "attach" => {
                cmd.args(["attach", &id, "-", "--name", "shot.png"])
                    .write_stdin("image");
            }
            "detach" => {
                as_agent(&env, &side, "agent-b")
                    .args(["attach", &id, "-", "--name", "shot.png"])
                    .write_stdin("image")
                    .assert()
                    .success();
                cmd.args(["detach", &id, "shot.png", "finished"]);
            }
            _ => unreachable!(),
        }
        cmd.assert().success();
        let after = env.json(&main, &["show", &id])["claim"].clone();

        let mut expected = before;
        expected["worktree"] = side.display().to_string().into();
        expected["seen"] = after["seen"].clone();
        if after != expected {
            failures.push(format!("{command}: expected {expected}, got {after}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn another_sessions_write_leaves_the_claim_where_it_is() {
    let mut env = TestEnv::new();
    let (main, side, id) = started_then_branched(&mut env);
    as_agent(&env, &side, "agent-b")
        .args(["note", &id, "passing through"])
        .assert()
        .success();
    assert_eq!(claim_worktree(&env, &main, &id), main.display().to_string());
}

#[test]
fn a_restart_in_the_new_worktree_makes_a_later_write_in_main_refuse() {
    // tasks-142d2f with the protocol step: the note in main now refuses.
    let mut env = TestEnv::new();
    let (main, side, id) = started_then_branched(&mut env);
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(claim_worktree(&env, &side, &id), side.display().to_string());
    // Another session writing from main is told who works there: edit gets no retry,
    // while note also gets the explicit in-place `-C` retry.
    let edit_detail = stale_detail(&env, &main, &["edit", &id, "--title", "from main"]);
    assert!(
        edit_detail.starts_with(&format!("tasks/{id}.md in {} is newer", side.display())),
        "{edit_detail}"
    );
    assert!(
        edit_detail.contains("agent-a") && !edit_detail.contains("tasks -C"),
        "{edit_detail}"
    );
    let detail = stale_detail(&env, &main, &["note", &id, "from main"]);
    assert!(
        detail.starts_with(&format!("tasks/{id}.md in {} is newer", side.display())),
        "{detail}"
    );
    assert!(
        detail.contains("agent-a") && detail.contains("Or, to note that copy in place: tasks -C"),
        "{detail}"
    );
    assert_eq!(
        retry_words(&detail),
        ["-C", side.to_str().unwrap(), "note", &id, "from main"]
    );
}

#[test]
fn a_claim_held_by_proof_moves_with_its_holder() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "Thing", "-p", "2"]));
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("wt");
    let state = relay_on(&env);
    // Start under relay identity, commit, branch, then lose the registry: ownership can
    // only come from the claim's recorded proof.
    let script = format!(
        "{}\nwrite_registry\n\"$TASKS_BIN\" start {id}\n\
         git add -A && git -c user.name=t -c user.email=t@e commit -qm start\n\
         git worktree add -q -b side '{}'\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         \"$TASKS_BIN\" -C '{}' note {id} 'by proof'\n",
        format_args!(
            "{}\nexport CODEX_THREAD_ID=s1",
            shim_env(&state, "codex", "s1")
        ),
        side.display(),
        side.display()
    );
    let out = common::harness_shim(&main, env.home.path(), "codex", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(claim_worktree(&env, &main, &id), side.display().to_string());
}

#[test]
fn writes_missing_worktree_task_offer_retry_for_own_claim_or_any_park() {
    for (parked, caller) in [(false, "agent-a"), (true, "agent-a"), (true, "agent-b")] {
        let mut env = TestEnv::new();
        let (main, side, _) = repo_with_worktree(&mut env);
        let id = id_of(env.json(&side, &["add", "Only there"]));
        as_agent(&env, &side, "agent-a")
            .args(["start", &id])
            .assert()
            .success();
        if parked {
            as_agent(&env, &side, "agent-a")
                .args(["park", &id, "continue here"])
                .assert()
                .success();
        }
        let path = side.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&path).unwrap();
        let store = std::fs::read(env.claim_store("sci")).unwrap();
        let mut retries = Vec::new();
        for args in [
            vec!["note", &id, "it's still here"],
            vec!["edit", &id, "--title", "Changed there"],
            vec!["edit", &id, "--editor"],
        ] {
            let out = as_agent(&env, &main, caller)
                .env("EDITOR", "touch editor-opened")
                .args(&args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
            let detail = error["error"]["detail"].as_str().unwrap();
            assert!(detail.contains("Run it there:"), "{detail}");
            let retry = retry_words(detail);
            assert_eq!(retry[0], "-C");
            assert_eq!(retry[1], side.to_str().unwrap());
            assert_eq!(retry[2..], args);
            retries.push(retry);
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
            assert!(!main.join(format!("tasks/{id}.md")).exists());
            assert!(!main.join("editor-opened").exists());
        }
        for retry in retries {
            as_agent(&env, &main, caller)
                .env("EDITOR", "true")
                .args(retry)
                .assert()
                .success();
        }
        let shown = env.json(&side, &["show", &id]);
        assert_eq!(shown["task"]["title"], "Changed there");
        assert!(
            shown["task"]["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|note| { note["text"] == "it's still here" })
        );
    }
}

#[test]
fn writes_missing_worktree_task_do_not_retry_in_occupied_checkout() {
    for occupied in ["claim", "other task"] {
        let mut env = TestEnv::new();
        let (main, side, _) = repo_with_worktree(&mut env);
        let id = id_of(env.json(&side, &["add", "Only there"]));
        let owner = if occupied == "other task" {
            "agent-b"
        } else {
            "agent-a"
        };
        as_agent(&env, &side, owner)
            .args(["start", &id])
            .assert()
            .success();
        if occupied != "claim" {
            as_agent(&env, &side, owner)
                .args(["park", &id, "continue here"])
                .assert()
                .success();
        }
        let held = if occupied == "other task" {
            let other = id_of(env.json(&side, &["add", "Other work"]));
            as_agent(&env, &side, "agent-a")
                .args(["start", &other])
                .assert()
                .success();
            other
        } else {
            id.clone()
        };
        let path = side.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&path).unwrap();
        let store = std::fs::read(env.claim_store("sci")).unwrap();
        for args in [
            vec!["note", &id, "foreign note"],
            vec!["edit", &id, "--title", "New"],
            vec!["edit", &id, "--editor"],
        ] {
            let out = as_agent(&env, &main, "agent-b")
                .args(args)
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(1), "{out:?}");
            let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
            let detail = error["error"]["detail"].as_str().unwrap();
            assert!(detail.contains(side.to_str().unwrap()), "{detail}");
            assert!(
                detail.contains(&held) && detail.contains("agent-a"),
                "{detail}"
            );
            assert!(detail.contains("merge"), "{detail}");
            assert!(!detail.contains("tasks -C"), "{detail}");
            assert_eq!(std::fs::read(&path).unwrap(), before);
            assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
            assert!(!main.join(format!("tasks/{id}.md")).exists());
        }
    }
}

#[test]
fn writes_missing_worktree_task_name_unavailable_recorded_checkout() {
    for removed in [false, true] {
        let mut env = TestEnv::new();
        let (main, side, _) = repo_with_worktree(&mut env);
        let id = id_of(env.json(&side, &["add", "Only there"]));
        as_agent(&env, &side, "agent-a")
            .args(["start", &id])
            .assert()
            .success();
        if removed {
            git(
                &main,
                &["worktree", "remove", "--force", side.to_str().unwrap()],
            );
        } else {
            std::fs::remove_file(side.join(format!("tasks/{id}.md"))).unwrap();
        }
        let store = std::fs::read(env.claim_store("sci")).unwrap();
        for args in [
            vec!["note", &id, "lost note"],
            vec!["edit", &id, "--title", "New"],
            vec!["edit", &id, "--editor"],
        ] {
            let error = error_of(&env, &main, &args);
            assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
            let detail = error["error"]["detail"].as_str().unwrap();
            assert!(
                detail.contains(&format!(
                    "claimed in {}, which is unavailable",
                    side.display()
                )),
                "{detail}"
            );
            assert!(!detail.contains("tasks -C"), "{detail}");
            assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
            assert!(!main.join(format!("tasks/{id}.md")).exists());
        }
    }
}

#[test]
fn show_reads_a_worktree_only_task_from_the_checkout_its_claim_or_park_names() {
    let mut env = TestEnv::new();
    let (main, side, _) = repo_with_worktree(&mut env);
    let claimed = id_of(env.json(&side, &["add", "Claimed there", "-p", "2"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &claimed])
        .assert()
        .success();
    let v = env.json(&main, &["show", &claimed]);
    assert_eq!(v["task"]["title"], "Claimed there", "{v}");
    assert!(
        warnings_of(&v).contains(&format!(
            "{claimed} exists only in {}; shown from that checkout",
            side.display()
        )),
        "{v}"
    );

    let parked = id_of(env.json(&side, &["add", "Parked there", "-p", "2"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &parked])
        .assert()
        .success();
    as_agent(&env, &side, "agent-a")
        .args(["park", &parked, "pick it up"])
        .assert()
        .success();
    let v = env.json(&main, &["show", &parked]);
    assert_eq!(v["task"]["title"], "Parked there", "{v}");
    assert_eq!(v["park"]["next_step"], "pick it up", "{v}");
}

#[test]
fn show_of_another_projects_worktree_only_task_falls_back_through_its_claims() {
    let mut env = TestEnv::new();
    let here = env.init("sci");
    let (_, side, _) = repo_with_worktree_as(&mut env, "oth");
    let id = id_of(env.json(&side, &["add", "Over there", "-p", "2"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let v = env.json(&here, &["show", &id]);
    assert_eq!(v["task"]["title"], "Over there", "{v}");
    assert!(
        warnings_of(&v).iter().any(|w| w.contains("exists only in")),
        "{v}"
    );
}

#[test]
fn show_names_the_checkout_when_the_one_holding_the_task_is_gone() {
    let mut env = TestEnv::new();
    let (main, side, _) = repo_with_worktree(&mut env);
    let id = id_of(env.json(&side, &["add", "Lost", "-p", "2"]));
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    git(
        &main,
        &["worktree", "remove", "--force", side.to_str().unwrap()],
    );
    let error = error_of(&env, &main, &["show", &id]);
    assert_eq!(error["error"]["kind"], "task_not_found", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.starts_with(&format!(
            "task {id} not found; claimed in {}, which is unavailable",
            side.display()
        )),
        "{detail}"
    );
}

#[test]
fn show_reads_the_local_copy_even_when_the_claimed_one_is_newer() {
    let mut env = TestEnv::new();
    let (main, side, id) = repo_with_worktree(&mut env);
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let v = env.json(&main, &["show", &id]);
    assert_eq!(v["task"]["status"], "todo", "{v}");
    assert!(
        !warnings_of(&v).iter().any(|w| w.contains("exists only in")),
        "{v}"
    );
}
