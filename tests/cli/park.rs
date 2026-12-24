//! End-to-end CLI tests for `park`, `quiet`, capability escalations, and parked views.

use crate::cli_env::{
    by_project_layout, error_as, json_as, list_ids, stored_claim, strings, unregistered_checkout,
};
use crate::common::{
    TestEnv, as_agent, editor_script, err_detail, err_kind, error_of, git, id_of,
    repo_with_worktree, write_claim, write_park,
};

#[test]
fn park_appears_in_show_and_list_json_and_pretty_show() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    assert!(env.json(&sci, &["show", &id])["park"].is_null());
    assert!(env.json(&sci, &["list"])["tasks"][0]["park"].is_null());

    write_park(&env, "sci", &id, "claude:abc", "user", "/elsewhere");
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["park"]["next_step"], "finish §3");
    assert_eq!(v["park"]["waiting_on"], "user");
    assert_eq!(v["park"]["session"], "claude:abc");
    assert_eq!(v["park"]["worktree"], "/elsewhere");
    assert_eq!(v["park"]["at"], "2026-01-02T00:00:00Z");
    assert!(v["claim"].is_null(), "a park is not a claim");
    assert_eq!(
        env.json(&sci, &["list"])["tasks"][0]["park"]["waiting_on"],
        "user"
    );
    let text = env.pretty(&sci, &["show", &id]);
    assert!(text.contains("── parked"), "{text}");
    assert!(text.contains("waiting on user"), "{text}");
    assert!(text.contains("finish §3"), "{text}");
}

#[test]
fn park_records_the_entry_and_a_note_and_re_parking_replaces() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "write §3 of the spec"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["task"]["status"], "todo", "status is untouched");
    assert_eq!(v["park"]["next_step"], "write §3 of the spec");
    assert_eq!(v["park"]["waiting_on"], "agent", "the default");
    assert_eq!(
        v["park"]["session"], "agent-a",
        "TASKS_SESSION is written verbatim"
    );
    assert_eq!(v["park"]["owner"], "tester");
    assert_eq!(v["park"]["worktree"], sci.to_str().unwrap());
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("parked (waiting on agent): write §3 of the spec"),
        "{raw}"
    );
    assert!(!raw.contains("next_step"), "no frontmatter field: {raw}");

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "decide the store shape",
            "--waiting-on",
            "user",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["park"]["next_step"], "decide the store shape");
    assert_eq!(v["park"]["waiting_on"], "user");
    assert_eq!(
        v["task"]["notes"].as_array().unwrap().len(),
        3,
        "the notes accumulate"
    );
}

#[test]
fn park_replaces_the_callers_claim_and_follows_the_claim_rules_for_others() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "next"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(v["claim"].is_null(), "the caller's own claim is replaced");
    assert_eq!(v["park"]["session"], "agent-a");
    assert_eq!(v["task"]["status"], "doing");

    // A foreign live claim refuses; there is no --force.
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let out = as_agent(&env, &sci, "agent-b")
        .args(["park", &id, "steal"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err_kind(&out), "claimed");
    assert!(err_detail(&out).contains("agent-a"));
    let out = as_agent(&env, &sci, "agent-b")
        .args(["park", "--force", &id, "steal"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "no --force flag exists");

    // A foreign stale claim is replaced with the takeover warning.
    let other = id_of(env.json(&sci, &["add", "U", "-p", "2"]));
    write_claim(&env, "sci", &other, "ghost", false);
    let out = as_agent(&env, &sci, "agent-b")
        .args(["park", &other, "carry on"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("took over")),
        "{v}"
    );
    assert_eq!(
        env.json(&sci, &["show", &other])["park"]["session"],
        "agent-b"
    );

    // Any session may re-park.
    as_agent(&env, &sci, "agent-c")
        .args(["park", &other, "again"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &other])["park"]["session"],
        "agent-c"
    );
}

#[test]
fn start_resumes_a_parked_task_and_closing_removes_the_entry() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "next"])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "doing");

    as_agent(&env, &sci, "agent-b")
        .args(["start", &id])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(v["park"].is_null(), "resumed");
    assert_eq!(v["claim"]["session"], "agent-b");
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(!raw.contains("took over"), "a park is free to take: {raw}");

    as_agent(&env, &sci, "agent-b")
        .args(["park", &id, "next"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-b")
        .args(["done", &id, "landed"])
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &id])["park"].is_null(),
        "done removes it"
    );

    let dropped = id_of(env.json(&sci, &["add", "D", "-p", "2"]));
    as_agent(&env, &sci, "agent-b")
        .args(["park", &dropped, "x"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-b")
        .args(["drop", &dropped, "no"])
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &dropped])["park"].is_null(),
        "drop removes it"
    );
}

#[test]
fn block_unblock_note_and_dep_leave_a_park_entry_alone() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let other = id_of(env.json(&sci, &["add", "O", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "next"])
        .assert()
        .success();

    as_agent(&env, &sci, "agent-a")
        .args(["block", &id, "waiting"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["park"]["next_step"],
        "next",
        "blocked, still parked"
    );
    as_agent(&env, &sci, "agent-a")
        .args(["unblock", &id])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["park"]["next_step"], "next");
    as_agent(&env, &sci, "agent-a")
        .args(["note", &id, "a thought"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["dep", &id, "--on", &other])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["edit", &id, "--tag", "x"])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["park"]["next_step"], "next");

    write_claim(&env, "sci", &other, "agent-z", true);
    as_agent(&env, &sci, "agent-a")
        .args(["note", &other, "fine"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &other]);
    assert_eq!(v["claim"]["session"], "agent-z");
    assert_eq!(
        v["claim"]["seen"], "2026-01-01T00:00:00Z",
        "a foreign claim is never refreshed"
    );
}

#[test]
fn status_changing_edits_clear_a_park_and_unchanged_saves_keep_it() {
    use std::os::unix::fs::MetadataExt;

    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let closed = id_of(env.json(&sci, &["add", "C", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &closed, "x"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["edit", &closed, "--status", "done"])
        .assert()
        .success();
    assert!(env.json(&sci, &["show", &closed])["park"].is_null());

    let taken = id_of(env.json(&sci, &["add", "D", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &taken, "x"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["edit", &taken, "--status", "doing"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &taken]);
    assert!(v["park"].is_null(), "a change into doing is a resume");
    assert_eq!(v["claim"]["session"], "agent-a");

    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "resume here"])
        .assert()
        .success();
    let stale = id_of(env.json(&sci, &["add", "S", "-p", "2"]));
    write_claim(&env, "sci", &stale, "dead-agent", false);
    let store = env.claim_store("sci");
    let before = std::fs::read_to_string(&store).unwrap();
    let before_ino = std::fs::metadata(&store).unwrap().ino();
    let editor = editor_script(&sci, "sed -i '/^## Notes/i edited body' \"$1\"");
    as_agent(&env, &sci, "agent-a")
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(
        v["park"]["next_step"], "resume here",
        "an unchanged-status save keeps the park"
    );
    assert!(v["claim"].is_null(), "and acquires nothing");
    assert!(v["task"]["body"].as_str().unwrap().contains("edited body"));
    assert_eq!(
        std::fs::read_to_string(&store).unwrap(),
        before,
        "the store was not written"
    );
    assert_eq!(std::fs::metadata(&store).unwrap().ino(), before_ino);
    as_agent(&env, &sci, "agent-a")
        .args(["edit", &id, "--status", "doing"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["park"]["next_step"],
        "resume here",
        "edit --status <same> is not a transition"
    );
    assert_eq!(std::fs::read_to_string(&store).unwrap(), before);
    assert_eq!(std::fs::metadata(&store).unwrap().ino(), before_ino);
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &id])["park"].is_null(),
        "explicit start clears"
    );

    let held = id_of(env.json(&sci, &["add", "H", "-p", "2"]));
    write_claim(&env, "sci", &held, "agent-z", true);
    let out = as_agent(&env, &sci, "agent-a")
        .env("EDITOR", &editor)
        .args(["edit", &held, "--editor"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
    let out = as_agent(&env, &sci, "agent-a")
        .args(["edit", &held, "--status", "todo"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "claimed");
}

#[test]
fn park_refuses_a_closed_task_and_validates_its_arguments() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let idea = id_of(env.json(&sci, &["add", "I", "--status", "idea"]));

    assert_eq!(env.fail(&sci, &["park", &id, ""]), "validation");
    assert_eq!(env.fail(&sci, &["park", &id, "two\nlines"]), "validation");
    let err = env.usage(&sci, &["park", &id, "x", "--waiting-on", "nobody"]);
    assert!(
        err.contains("--waiting-on") && err.contains("nobody"),
        "{err}"
    );
    assert!(
        env.json(&sci, &["show", &id])["park"].is_null(),
        "nothing landed"
    );

    env.json(&sci, &["done", &id, "landed"]);
    let out = env.cmd(&sci).args(["park", &id, "x"]).output().unwrap();
    assert_eq!(err_kind(&out), "invalid_transition");
    assert!(err_detail(&out).contains("parked"), "{}", err_detail(&out));

    // An idea needs no start: parking it writes the entry that makes it visible.
    as_agent(&env, &sci, "agent-a")
        .args(["park", &idea, "write the problem statement"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &idea]);
    assert_eq!(v["task"]["status"], "idea");
    assert_eq!(v["park"]["next_step"], "write the problem statement");
}

#[test]
fn park_reason_rides_the_entry_the_note_and_every_park_view() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "open the round-02 sheet",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Review round-02 sheet?",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["park"]["reason"], "review");
    assert_eq!(v["park"]["waiting_on"], "user");
    assert_eq!(
        env.json(&sci, &["list", "--parked"])["tasks"][0]["park"]["reason"],
        "review"
    );
    assert_eq!(
        env.json(&sci, &["prime"])["parked"][0]["park"]["reason"],
        "review"
    );
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("parked (waiting on user, review, decision ")
            && raw.contains("): open the round-02 sheet"),
        "{raw}"
    );
    let text = env.pretty(&sci, &["show", &id]);
    assert!(text.contains("waiting on user, review since"), "{text}");
    let table = env.pretty(&sci, &["list", "--parked"]);
    assert!(table.contains("user, review"), "{table}");

    // `next` hands back agent-parked work with the same block.
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "rerun after the restart",
            "--reason",
            "environment",
        ])
        .assert()
        .success();
    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], id);
    assert_eq!(next["next"]["park"]["reason"], "environment");
    assert_eq!(next["next"]["park"]["waiting_on"], "agent");
}

#[test]
fn park_without_a_reason_records_none_and_re_parking_drops_a_previous_one() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "write §3"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(v["park"]["reason"].is_null(), "{v}");
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("parked (waiting on agent): write §3"),
        "old note form: {raw}"
    );

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "decide the shape",
            "--waiting-on",
            "user",
            "--reason",
            "decision",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Which shape?",
        ])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["park"]["reason"], "decision");
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "decide the shape", "--waiting-on", "user"])
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &id])["park"]["reason"].is_null(),
        "a re-park without the flag records none"
    );

    let err = env.usage(&sci, &["park", &id, "x", "--reason", "boredom"]);
    assert!(err.contains("--reason") && err.contains("boredom"), "{err}");
    assert!(
        env.json(&sci, &["show", &id])["park"]["reason"].is_null(),
        "nothing landed"
    );
}

#[test]
fn ordinary_pretty_tables_mark_a_quiet_park_until_it_is_resumed_or_reparked() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let idle = "waits on user, quiet; idle, 40 min";
    let park = |args: &[&str]| {
        as_agent(&env, &sci, "agent-a")
            .args(["park", &id, "rerun the preflight"])
            .args(args)
            .assert()
            .success();
    };
    let row = |text: String| -> String {
        text.lines()
            .find(|line| line.starts_with(&id) || line.starts_with(&format!("* {id}")))
            .unwrap_or_else(|| panic!("no row for {id} in {text}"))
            .to_string()
    };

    park(&[
        "--waiting-on",
        "user",
        "--reason",
        "quiet",
        "--minutes",
        "40",
    ]);
    let listed = row(env.pretty(&sci, &["list"]));
    assert!(
        listed.starts_with(&format!("* {id}")) && listed.contains(idle),
        "{listed}"
    );
    let prime = env.pretty(&sci, &["prime"]);
    let roadmap = &prime[prime.find("roadmap:").unwrap()..prime.find("parked:").unwrap()];
    assert!(row(roadmap.to_string()).contains(idle), "{prime}");
    // JSON carries the recipe as `conditions`; `needs` is retired.
    let listed = &env.json(&sci, &["list"])["tasks"][0];
    assert_eq!(
        listed["park"]["conditions"]["host_load"], "idle",
        "{listed}"
    );
    assert_eq!(listed["park"]["conditions"]["display"], "any", "{listed}");
    assert!(listed["park"].get("needs").is_none(), "{listed}");
    assert_eq!(listed["park"]["minutes"], 40, "{listed}");
    // A user-waiting park stays out of ready.
    assert!(!env.pretty(&sci, &["ready"]).contains(&id));

    // Waiting on the agent, the quiet park stays eligible and carries the marker there too.
    park(&[
        "--reason",
        "quiet",
        "--require",
        "idle",
        "--require",
        "tty",
        "--minutes",
        "50",
    ]);
    assert!(row(env.pretty(&sci, &["ready"])).contains("waits on agent, quiet; idle, tty, 50 min"));

    // A park for another reason, and a resume, both drop the marker.
    park(&[
        "--waiting-on",
        "user",
        "--reason",
        "review",
        "--decision-kind",
        "question",
        "--decision-origin",
        "workflow",
        "--decision-text",
        "Review?",
    ]);
    let listed = row(env.pretty(&sci, &["list"]));
    assert!(
        !listed.contains("quiet") && !listed.contains("waits on"),
        "{listed}"
    );
    park(&[
        "--waiting-on",
        "user",
        "--reason",
        "quiet",
        "--minutes",
        "40",
    ]);
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let listed = row(env.pretty(&sci, &["list"]));
    assert!(!listed.contains("waits on"), "{listed}");
}

#[test]
fn a_quiet_park_records_its_recipe_in_the_entry_the_note_and_every_park_view() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "rerun the readiness preflight, then capture",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "50",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["park"]["reason"], "quiet");
    assert_eq!(v["park"]["conditions"]["host_load"], "idle");
    assert_eq!(v["park"]["conditions"]["display"], "any");
    assert_eq!(v["park"]["minutes"], 50);
    assert_eq!(
        env.json(&sci, &["list", "--parked"])["tasks"][0]["park"]["minutes"],
        50
    );
    assert_eq!(
        env.json(&sci, &["prime"])["parked"][0]["park"]["conditions"]["host_load"],
        "idle"
    );
    let raw = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(raw.contains("parked (waiting on user, quiet; idle, 50 min): rerun the readiness preflight, then capture"), "{raw}");
    assert!(
        env.pretty(&sci, &["show", &id])
            .contains("waiting on user, quiet; idle, 50 min since")
    );
    assert!(
        env.pretty(&sci, &["list", "--parked"])
            .contains("user, quiet; idle, 50 min")
    );

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "log out, then run the power capture",
            "--reason",
            "quiet",
            "--require",
            "idle",
            "--require",
            "tty",
            "--minutes",
            "90",
        ])
        .assert()
        .success();
    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], id);
    assert_eq!(next["next"]["park"]["conditions"]["display"], "tty");
    assert_eq!(next["next"]["park"]["minutes"], 90);

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "read the sheet",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Read the sheet?",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["park"]["reason"], "review");
    assert!(
        v["park"]["conditions"].is_null() && v["park"]["minutes"].is_null(),
        "{v}"
    );

    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "write §3"])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(
        v["park"]["conditions"].is_null() && v["park"]["minutes"].is_null(),
        "{v}"
    );
}

#[test]
fn quiet_park_flags_are_validated_together() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    let err = error_of(&env, &sci, &["park", &id, "x", "--reason", "quiet"]);
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--reason quiet needs --minutes <n>"),
        "{err}"
    );
    let err = error_of(&env, &sci, &["park", &id, "x", "--minutes", "10"]);
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--minutes on park needs --reason quiet"),
        "{err}"
    );
    let err = error_of(&env, &sci, &["park", &id, "x", "--require", "idle"]);
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--require on park needs --reason quiet"),
        "{err}"
    );
    let err = error_of(
        &env,
        &sci,
        &[
            "park",
            &id,
            "x",
            "--reason",
            "environment",
            "--minutes",
            "10",
        ],
    );
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--minutes on park needs --reason quiet"),
        "{err}"
    );
    let err = error_of(
        &env,
        &sci,
        &[
            "park",
            &id,
            "x",
            "--reason",
            "quiet",
            "--minutes",
            "10",
            "--require",
            "sometimes",
        ],
    );
    let detail = err["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("--require") && detail.contains("\"sometimes\"") && detail.contains("idle"),
        "{err}"
    );
    let err = error_of(
        &env,
        &sci,
        &[
            "park",
            &id,
            "x",
            "--reason",
            "quiet",
            "--minutes",
            "10",
            "--complexity",
            "high",
        ],
    );
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("--complexity on park needs --reason capability"),
        "{err}"
    );
    for bad in ["0", "1441"] {
        let out = env
            .cmd(&sci)
            .args(["park", &id, "x", "--reason", "quiet", "--minutes", bad])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "--minutes {bad}");
    }
    assert!(env.json(&sci, &["show", &id])["park"].is_null());
}

#[test]
fn start_on_a_quiet_park_removes_the_entry_and_its_recipe() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "capture",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
        ])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(v["park"].is_null(), "{v}");
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(!store.contains("minutes"), "{store}");
}

#[test]
fn quiet_lists_quiet_parks_across_projects_by_priority_then_park_time() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let nowhere = tempfile::tempdir().unwrap();
    assert_eq!(
        env.json(nowhere.path(), &["quiet"]),
        serde_json::json!({"tasks": [], "warnings": []})
    );
    assert_eq!(env.pretty(nowhere.path(), &["quiet"]).trim(), "");

    let later = id_of(env.json(&sci, &["add", "Later capture", "-p", "2"]));
    let review = id_of(env.json(&sci, &["add", "Sheet", "-p", "0"]));
    let first = id_of(env.json(&fam, &["add", "First capture", "-p", "2"]));
    let urgent = id_of(env.json(&fam, &["add", "Urgent sweep", "-p", "1"]));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &review,
            "look",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Look?",
        ])
        .assert()
        .success();
    as_agent(&env, &fam, "agent-a")
        .args([
            "park",
            &first,
            "run it",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "30",
        ])
        .assert()
        .success();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &later,
            "run it too",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "45",
            "--require",
            "idle",
            "--require",
            "tty",
        ])
        .assert()
        .success();
    as_agent(&env, &fam, "agent-a")
        .args([
            "park",
            &urgent,
            "sweep",
            "--reason",
            "quiet",
            "--minutes",
            "5",
        ])
        .assert()
        .success();

    let v = env.json(nowhere.path(), &["quiet"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [urgent.as_str(), first.as_str(), later.as_str()],
        "{v}"
    );
    assert_eq!(v["warnings"], serde_json::json!([]));
    assert_eq!(v["tasks"][2]["park"]["conditions"]["display"], "tty");
    assert_eq!(v["tasks"][2]["park"]["minutes"], 45);
    assert_eq!(
        v["tasks"][2]["park"]["worktree"],
        sci.to_string_lossy().as_ref()
    );
    let one = env.json(nowhere.path(), &["quiet", "-n", "1"]);
    assert_eq!(one["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(one["tasks"][0]["id"], urgent);
    let only_sci = env.json(nowhere.path(), &["quiet", "--project", "sci"]);
    assert_eq!(only_sci["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(only_sci["tasks"][0]["id"], later);
    let explicit = env.json(&sci, &["quiet", "--all-projects"]);
    assert_eq!(explicit["tasks"].as_array().unwrap().len(), 3);
    let text = env.pretty(nowhere.path(), &["quiet"]);
    let brief = text.trim_end().lines().collect::<Vec<_>>();
    assert!(
        brief[0].starts_with(&urgent)
            && brief[0].contains("P1")
            && brief[0].contains("idle")
            && brief[0].contains("5 min")
            && brief[0].contains("Urgent sweep"),
        "{text}"
    );
    assert!(brief[0].ends_with("sweep"), "{text}");
    assert!(
        brief[1].trim_start().starts_with("in:") && brief[1].contains(&*fam.to_string_lossy()),
        "{text}"
    );
    assert!(
        brief[2].trim_start().starts_with("job:") && brief[2].ends_with("undeclared"),
        "{text}"
    );
    assert!(brief[3].contains("First capture"), "{text}");
    assert!(brief.iter().all(|line| !line.is_empty()), "{text}");
    assert!(
        text.contains("idle, tty") && text.contains("45 min"),
        "{text}"
    );
}

#[test]
fn quiet_resolves_from_the_recorded_checkout_before_the_registered_copy() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    let (_keep, wt) = unregistered_checkout("sci");
    let id = id_of(env.json(&main, &["add", "Capture", "-p", "3"]));
    std::fs::copy(
        main.join(format!("tasks/{id}.md")),
        wt.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    env.json(&main, &["done", &id, "closed on main"]);
    env.json(&wt, &["edit", &id, "-p", "1"]);
    as_agent(&env, &wt, "agent-a")
        .args([
            "park",
            &id,
            "capture",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "20",
        ])
        .assert()
        .success();
    let parked = env.json(&main, &["list", "--parked"]);
    assert!(parked["tasks"].as_array().unwrap().is_empty(), "{parked}");
    let v = env.json(&main, &["quiet"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["tasks"][0]["id"], id);
    assert_eq!(v["tasks"][0]["status"], "todo");
    assert_eq!(v["tasks"][0]["priority"], 1);
    assert_eq!(
        v["tasks"][0]["park"]["worktree"],
        wt.to_string_lossy().as_ref()
    );
    assert!(
        v["warnings"]
            .to_string()
            .contains("resume it from that checkout"),
        "{v}"
    );
    std::fs::remove_dir_all(wt.join("tasks")).unwrap();
    let v = env.json(&main, &["quiet"]);
    assert!(v["tasks"].as_array().unwrap().is_empty(), "{v}");
    assert!(
        v["warnings"]
            .to_string()
            .contains("showing the registered copy"),
        "{v}"
    );
}

#[test]
fn quiet_keeps_scan_warnings_when_the_queue_is_empty() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    let v = env.json(&sci, &["quiet"]);
    assert_eq!(v["tasks"], serde_json::json!([]));
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1, "{v}");
    assert!(v["warnings"][0].as_str().unwrap().contains("fam"), "{v}");
    let out = env.cmd(&sci).args(["--pretty", "quiet"]).output().unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "");
    assert!(String::from_utf8_lossy(&out.stderr).contains("unreachable"));
}

#[test]
fn quiet_includes_a_store_only_entry_last() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let real = id_of(env.json(&sci, &["add", "Real", "-p", "3"]));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &real,
            "run",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "10",
        ])
        .assert()
        .success();
    let path = env.claim_store("sci");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("[parks.\"sci-0000ff\"]\nowner = \"someone\"\nsession = \"s\"\nhost = \"h\"\nworktree = \"/gone\"\nat = \"2026-01-02T00:00:00Z\"\nnext_step = \"finish\"\nwaiting_on = \"user\"\nreason = \"quiet\"\nneeds = \"idle\"\nminutes = 15\ntitle = \"Ghost\"\n");
    std::fs::write(&path, text).unwrap();
    let v = env.json(&sci, &["quiet", "--project", "sci"]);
    let rows = v["tasks"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{v}");
    assert_eq!(rows[0]["id"], real);
    assert_eq!(rows[1]["id"], "sci-0000ff");
    assert!(rows[1]["priority"].is_null());
    assert_eq!(rows[1]["title"], "Ghost");
    assert_eq!(rows[1]["park"]["minutes"], 15);
    assert_eq!(
        rows[1]["park"]["conditions"]["host_load"], "idle",
        "a store written with `needs` reads as conditions: {v}"
    );
    assert!(rows[1]["park"].get("needs").is_none(), "{v}");
    let text = env.pretty(&sci, &["quiet", "--project", "sci"]);
    assert!(text.contains("sci-0000ff  P-"), "{text}");
}

#[test]
fn quiet_ignores_unavailable_non_quiet_parks_but_parked_lists_warn() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let quiet = id_of(env.json(&sci, &["add", "Quiet", "-p", "1"]));
    let review = id_of(env.json(&sci, &["add", "Review", "-p", "2"]));
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &quiet,
            "run",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
        ])
        .assert()
        .success();
    let (_keep, wt) = unregistered_checkout("sci");
    std::fs::copy(
        sci.join(format!("tasks/{review}.md")),
        wt.join(format!("tasks/{review}.md")),
    )
    .unwrap();
    as_agent(&env, &wt, "agent-a")
        .args([
            "park",
            &review,
            "review",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Review?",
        ])
        .assert()
        .success();
    std::fs::remove_file(sci.join(format!("tasks/{review}.md"))).unwrap();
    std::fs::remove_file(wt.join(format!("tasks/{review}.md"))).unwrap();

    let quiet_out = env.json(&sci, &["quiet"]);
    assert_eq!(
        quiet_out["tasks"].as_array().unwrap().len(),
        1,
        "{quiet_out}"
    );
    assert_eq!(quiet_out["tasks"][0]["id"], quiet);
    assert!(
        !quiet_out["warnings"].to_string().contains(&review),
        "{quiet_out}"
    );

    let parked = env.json(&sci, &["list", "--parked"]);
    assert!(
        parked["warnings"]
            .to_string()
            .contains("which is unavailable"),
        "{parked}"
    );
}

#[test]
fn list_parked_orders_by_park_time_and_conflicts_with_sort() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let first = id_of(env.json(&sci, &["add", "First", "-p", "1"]));
    let second = id_of(env.json(&sci, &["add", "Second", "-p", "3"]));
    env.json(&sci, &["add", "Neither", "-p", "0"]);
    as_agent(&env, &sci, "agent-a")
        .args(["park", &first, "a"])
        .assert()
        .success();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &second, "b", "--waiting-on", "user"])
        .assert()
        .success();
    let listed = env.json(&sci, &["list", "--parked"]);
    let ids: Vec<&str> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![second.as_str(), first.as_str()]);
    assert_eq!(listed["tasks"][0]["phase"], "implementing");
    assert_eq!(
        env.json(&sci, &["list", "--parked", "--status", "todo"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    for flag in ["--sort", "--reverse"] {
        let mut args = vec!["list", "--parked", flag];
        if flag == "--sort" {
            args.push("updated");
        }
        assert_eq!(
            env.cmd(&sci).args(&args).output().unwrap().status.code(),
            Some(2)
        );
    }
}

#[test]
fn capability_park_validates_the_level_and_records_the_escalation() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2", "--complexity", "low"]));

    assert_eq!(
        env.fail(&sci, &["park", &id, "stuck", "--complexity", "high"]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["park", &id, "stuck", "--reason", "capability"]),
        "validation"
    );
    let err = env.usage(
        &sci,
        &[
            "park",
            &id,
            "stuck",
            "--reason",
            "capability",
            "--complexity",
            "medium",
        ],
    );
    assert!(
        err.contains("--complexity") && err.contains("medium"),
        "{err}"
    );
    // Never below the effective rating.
    env.json(&sci, &["edit", &id, "--complexity", "mid"]);
    assert_eq!(
        env.fail(
            &sci,
            &[
                "park",
                &id,
                "stuck",
                "--reason",
                "capability",
                "--complexity",
                "low"
            ]
        ),
        "validation"
    );

    // Under a cutoff the level must exceed it.
    let under = |value: &str, level: &str| {
        as_agent(&env, &sci, "agent-a")
            .env("TASKS_MAX_COMPLEXITY", value)
            .args([
                "park",
                &id,
                "needs a decision the plan leaves open",
                "--reason",
                "capability",
                "--complexity",
                level,
            ])
            .output()
            .unwrap()
    };
    let out = under("mid", "mid");
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = under("high", "high");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--waiting-on user"));

    // Under a high cutoff, omitting --complexity still reports that no level above the
    // cutoff exists -- not the generic "needs --complexity <level>" -- and names the
    // --waiting-on user route.
    let out = as_agent(&env, &sci, "agent-a")
        .env("TASKS_MAX_COMPLEXITY", "high")
        .args([
            "park",
            &id,
            "needs a decision the plan leaves open",
            "--reason",
            "capability",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("--waiting-on user"));

    let out = under("mid", "high");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["task"]["complexity"], "high");
    assert_eq!(v["escalation"]["level"], "high");
    assert_eq!(
        v["escalation"]["session"], "agent-a",
        "TASKS_SESSION is written verbatim, per park_reason_rides_the_entry_the_note_and_every_park_view"
    );
    assert_eq!(v["park"]["reason"], "capability");
    let v = env.json(&sci, &["list"]);
    assert_eq!(v["tasks"][0]["escalation"]["level"], "high");
    let pretty = env.pretty(&sci, &["show", &id]);
    assert!(pretty.contains("── escalation"), "{pretty}");
    assert!(pretty.contains("agent, capability"), "{pretty}");
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(store.contains("[escalations."), "{store}");

    // A record already high accepts high under a lower or absent cutoff (the retry shape).
    let out = under("mid", "high");
    assert!(out.status.success());
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "again",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .assert()
        .success();
}

#[test]
fn capability_park_waiting_on_the_user_records_no_escalation() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2", "--complexity", "high"]));
    as_agent(&env, &sci, "agent-a")
        .env("TASKS_MAX_COMPLEXITY", "high")
        .args([
            "park",
            &id,
            "decompose this",
            "--reason",
            "capability",
            "--waiting-on",
            "user",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert!(v["escalation"].is_null(), "{v}");
    assert_eq!(v["park"]["waiting_on"], "user");
    let v = env.json(&sci, &["ready"]);
    assert!(
        v["tasks"].as_array().unwrap().is_empty(),
        "parked on the user is omitted"
    );
    // --complexity is optional here but still never lowers.
    assert_eq!(
        env.fail(
            &sci,
            &[
                "park",
                &id,
                "x",
                "--reason",
                "capability",
                "--waiting-on",
                "user",
                "--complexity",
                "low"
            ]
        ),
        "validation"
    );
}

#[test]
fn capability_park_fails_loudly_when_the_store_write_fails_and_the_rerun_succeeds() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2", "--complexity", "low"]));
    let plain = id_of(env.json(&sci, &["add", "P", "-p", "2"]));
    let store = env.claim_store("sci");
    // Create the store directory and the lock so only the atomic temp file fails.
    as_agent(&env, &sci, "agent-a")
        .args(["park", &plain, "warm up"])
        .assert()
        .success();
    use std::os::unix::fs::PermissionsExt;
    let state_dir = store.parent().unwrap();
    let original = std::fs::metadata(state_dir).unwrap().permissions();
    std::fs::set_permissions(state_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let capability = as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "stuck",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .output()
        .unwrap();
    let ordinary = as_agent(&env, &sci, "agent-a")
        .args(["park", &plain, "later", "--reason", "session"])
        .output()
        .unwrap();
    std::fs::set_permissions(state_dir, original).unwrap();

    assert_eq!(
        capability.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&capability.stdout)
    );
    let error: serde_json::Value = serde_json::from_slice(&capability.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "io", "{error}");
    let message = error["error"]["detail"].as_str().unwrap();
    assert!(
        message.ends_with(&format!(
            "; the note and rating on {id} landed but its escalation to high was not recorded \
             and it was not parked; rerun the same `tasks park` command"
        )),
        "{message}"
    );
    assert_eq!(
        ordinary.status.code(),
        Some(1),
        "an ordinary park fails too: {}",
        String::from_utf8_lossy(&ordinary.stdout)
    );
    let error: serde_json::Value = serde_json::from_slice(&ordinary.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "io", "{error}");

    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["task"]["complexity"], "high", "the record write landed");
    assert!(v["escalation"].is_null(), "the store write did not");

    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &id,
            "stuck",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["escalation"]["level"], "high");
    assert_eq!(v["park"]["reason"], "capability");
}

/// A second checkout of `sci` holding a copy of `id`'s record as it was before the escalation.
fn second_checkout(_env: &mut TestEnv, first: &std::path::Path, id: &str) -> std::path::PathBuf {
    let second = tempfile::tempdir().unwrap();
    let path = second.path().canonicalize().unwrap();
    std::fs::create_dir_all(path.join("tasks")).unwrap();
    std::fs::write(path.join("tasks/.config.toml"), "prefix = \"sci\"\n").unwrap();
    std::fs::copy(
        first.join(format!("tasks/{id}.md")),
        path.join(format!("tasks/{id}.md")),
    )
    .unwrap();
    std::mem::forget(second);
    path
}

#[test]
fn an_escalation_governs_every_checkout_through_resume_and_reparking() {
    let mut env = TestEnv::new();
    // A is the registered root and stays stale throughout; B and C are unregistered
    // checkouts holding the record as it was before the escalation.
    let a = env.init("sci");
    let id = id_of(env.json(&a, &["add", "T", "-p", "2", "--complexity", "low"]));
    let b = second_checkout(&mut env, &a, &id);
    let c = second_checkout(&mut env, &a, &id);

    // The escalation is made from B, so the registered root never sees the raised record.
    as_agent(&env, &b, "agent-b")
        .env("TASKS_MAX_COMPLEXITY", "mid")
        .args([
            "park",
            &id,
            "interacting behaviour outside the assessed scope",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .assert()
        .success();
    let v = env.json(&a, &["show", &id]);
    assert_eq!(v["task"]["complexity"], "low", "A's record is stale");
    assert_eq!(v["escalation"]["level"], "high", "the store is shared");

    for dir in [&a, &b, &c] {
        let v = env.json(dir, &["next", "--max-complexity", "mid"]);
        assert!(v["next"].is_null(), "{}: {v}", dir.display());
        let v = env.json(dir, &["ready", "--max-complexity", "mid"]);
        assert!(v["tasks"].as_array().unwrap().is_empty());
        assert!(
            v["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w == "max-complexity mid: 1 above cutoff hidden"),
            "{v}"
        );
    }
    let v = env.json(&a, &["next"]);
    assert_eq!(
        v["next"]["task"]["id"], id,
        "an unrestricted session still gets it"
    );

    // --all-projects reads the registered root's stale record with the shared store.
    let v = env.json(&c, &["next", "--all-projects", "--max-complexity", "mid"]);
    assert!(v["next"].is_null(), "{v}");
    let v = env.json(&b, &["ready", "--all-projects", "--max-complexity", "mid"]);
    assert!(v["tasks"].as_array().unwrap().is_empty());
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w == "max-complexity mid: 1 above cutoff hidden"),
        "{v}"
    );

    // A stronger session resumes in C and parks again for the session.
    as_agent(&env, &c, "agent-c")
        .args(["start", &id])
        .assert()
        .success();
    as_agent(&env, &c, "agent-c")
        .args(["park", &id, "half done", "--reason", "session"])
        .assert()
        .success();
    for dir in [&a, &b, &c] {
        let v = env.json(dir, &["next", "--max-complexity", "mid"]);
        assert!(
            v["next"].is_null(),
            "{}: escalation must survive start and re-park: {v}",
            dir.display()
        );
    }
    let v = env.json(&a, &["show", &id]);
    assert_eq!(v["escalation"]["level"], "high");
    assert_eq!(v["park"]["reason"], "session");

    // A stale checkout cannot lower it through another capability park.
    let out = as_agent(&env, &a, "agent-a")
        .env("TASKS_MAX_COMPLEXITY", "low")
        .args([
            "park",
            &id,
            "x",
            "--reason",
            "capability",
            "--complexity",
            "mid",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("effective rating high"));
    as_agent(&env, &a, "agent-a")
        .env("TASKS_MAX_COMPLEXITY", "low")
        .args([
            "park",
            &id,
            "x",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .assert()
        .success();
    let v = env.json(&a, &["show", &id]);
    assert_eq!(v["park"]["reason"], "capability", "A's park replaced C's");

    // A combined status-and-rating edit whose task write fails must leave the escalation
    // and the previous park standing: the acquire path saves the store first and rolls
    // back on failure. C must be `todo` so the edit is a transition into `doing`.
    as_agent(&env, &c, "agent-c")
        .args(["edit", &id, "--status", "todo"])
        .assert()
        .success();
    let v = env.json(&c, &["show", &id]);
    assert_eq!(
        v["task"]["status"], "todo",
        "precondition: the edit below acquires"
    );
    assert!(v["claim"].is_null(), "precondition: no claim to displace");
    assert_eq!(
        v["park"]["reason"], "capability",
        "precondition: a park to restore"
    );
    use std::os::unix::fs::PermissionsExt;
    let c_tasks = c.join("tasks");
    let original = std::fs::metadata(&c_tasks).unwrap().permissions();
    std::fs::set_permissions(&c_tasks, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = as_agent(&env, &c, "agent-c")
        .args(["edit", &id, "--status", "doing", "--complexity", "mid"])
        .output()
        .unwrap();
    std::fs::set_permissions(&c_tasks, original).unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v = env.json(&a, &["show", &id]);
    assert_eq!(
        v["escalation"]["level"], "high",
        "rolled back with the park: {v}"
    );
    assert_eq!(
        v["park"]["reason"], "capability",
        "the previous park is back: {v}"
    );
    assert!(
        v["claim"].is_null(),
        "the acquired claim was rolled back: {v}"
    );
    let v = env.json(&c, &["show", &id]);
    assert_eq!(
        v["task"]["complexity"], "low",
        "the record write never landed"
    );

    // Explicit reassessment from C clears it, with a warning naming what was overridden.
    let v = env.json(&c, &["edit", &id, "--complexity", "mid"]);
    let warning = v["warnings"][0].as_str().unwrap();
    assert!(
        warning.contains("cleared the escalation of") && warning.contains("to high"),
        "{warning}"
    );
    let v = env.json(&c, &["show", &id]);
    assert!(v["escalation"].is_null(), "{v}");
    let v = env.json(&c, &["next", "--max-complexity", "mid"]);
    assert_eq!(v["next"]["task"]["id"], id, "C offers it at its own mid");
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert!(!store.contains("[escalations."), "{store}");
}

#[test]
fn reassessment_clears_on_every_edit_shape_and_closing_clears_too() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let escalate = |id: &str| {
        as_agent(&env, &sci, "agent-a")
            .args([
                "park",
                id,
                "stuck",
                "--reason",
                "capability",
                "--complexity",
                "high",
            ])
            .assert()
            .success();
    };
    let has_escalation = |id: &str| !env.json(&sci, &["show", id])["escalation"].is_null();

    let same_status = id_of(env.json(&sci, &["add", "Same", "-p", "2", "--complexity", "low"]));
    escalate(&same_status);
    env.json(&sci, &["note", &same_status, "still there"]);
    env.json(&sci, &["edit", &same_status, "--size", "s"]);
    assert!(
        has_escalation(&same_status),
        "notes and unrelated edits leave it"
    );
    env.json(
        &sci,
        &[
            "edit",
            &same_status,
            "--status",
            "todo",
            "--complexity",
            "low",
        ],
    );
    assert!(
        !has_escalation(&same_status),
        "a same-status edit still persists the clear"
    );

    let no_level = id_of(env.json(&sci, &["add", "Clear", "-p", "2", "--complexity", "low"]));
    escalate(&no_level);
    env.json(&sci, &["edit", &no_level, "--no-complexity"]);
    assert!(!has_escalation(&no_level));

    let transition = id_of(env.json(
        &sci,
        &["add", "Scoped", "--status", "idea", "--complexity", "low"],
    ));
    escalate(&transition);
    env.json(
        &sci,
        &[
            "edit",
            &transition,
            "--status",
            "todo",
            "-p",
            "2",
            "--complexity",
            "mid",
        ],
    );
    assert!(!has_escalation(&transition));

    let closed = id_of(env.json(&sci, &["add", "Done", "-p", "2", "--complexity", "low"]));
    escalate(&closed);
    env.json(&sci, &["done", &closed, "landed"]);
    assert!(!has_escalation(&closed));
    let dropped = id_of(env.json(&sci, &["add", "Dropped", "-p", "2", "--complexity", "low"]));
    escalate(&dropped);
    env.json(&sci, &["drop", &dropped, "no longer needed"]);
    assert!(!has_escalation(&dropped));
}

/// A failed store save during a reassessment must not claim the clear happened, and the
/// recovery it names must be the actual retry -- not the generic status-cleanup hint.
/// Covers both branches of `save` that remove an escalation: `ClearEscalation` (a
/// same-status edit) and `Release` (a status change away from `doing`).
#[test]
fn reassessment_names_the_retry_when_the_store_save_fails() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let escalate = |id: &str| {
        as_agent(&env, &sci, "agent-a")
            .args([
                "park",
                id,
                "stuck",
                "--reason",
                "capability",
                "--complexity",
                "high",
            ])
            .assert()
            .success();
    };
    let has_escalation = |id: &str| !env.json(&sci, &["show", id])["escalation"].is_null();
    let warnings_of = |out: &std::process::Output| -> Vec<String> {
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap().to_string())
            .collect()
    };
    use std::os::unix::fs::PermissionsExt;
    let state_dir = env.claim_store("sci").parent().unwrap().to_path_buf();
    let chmod = |mode: u32| {
        std::fs::set_permissions(&state_dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };

    // ClearEscalation: a same-status edit that only reassesses the rating.
    let same_status = id_of(env.json(&sci, &["add", "Same", "-p", "2", "--complexity", "low"]));
    escalate(&same_status);
    let original = std::fs::metadata(&state_dir).unwrap().permissions();
    chmod(0o500);
    let out = as_agent(&env, &sci, "agent-a")
        .args(["edit", &same_status, "--complexity", "mid"])
        .output()
        .unwrap();
    std::fs::set_permissions(&state_dir, original.clone()).unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let warnings = warnings_of(&out);
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("cleared the escalation")),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains(&format!(
            "rerun `tasks edit {same_status} --complexity mid`"
        ))),
        "{warnings:?}"
    );
    assert!(
        has_escalation(&same_status),
        "the store write failed, so the escalation still stands"
    );

    let v = env.json(&sci, &["edit", &same_status, "--complexity", "mid"]);
    let retry_warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert!(
        retry_warnings
            .iter()
            .any(|w| w.contains("cleared the escalation")),
        "the retry clears it once the store can be written again: {retry_warnings:?}"
    );
    assert!(!has_escalation(&same_status));

    // Release: a status change away from `doing`, combined with a rating.
    let releasing = id_of(env.json(
        &sci,
        &["add", "Releasing", "-p", "2", "--complexity", "low"],
    ));
    escalate(&releasing);
    as_agent(&env, &sci, "agent-a")
        .args(["start", &releasing])
        .assert()
        .success();
    chmod(0o500);
    let out = as_agent(&env, &sci, "agent-a")
        .args([
            "edit",
            &releasing,
            "--status",
            "todo",
            "--complexity",
            "mid",
        ])
        .output()
        .unwrap();
    std::fs::set_permissions(&state_dir, original).unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let warnings = warnings_of(&out);
    assert!(
        !warnings
            .iter()
            .any(|w| w.contains("cleared the escalation")),
        "{warnings:?}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains(&format!("rerun `tasks edit {releasing} --complexity mid`"))),
        "{warnings:?}"
    );
    assert!(
        has_escalation(&releasing),
        "the store write failed, so the escalation still stands"
    );

    let v = env.json(&sci, &["edit", &releasing, "--complexity", "mid"]);
    let retry_warnings: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect();
    assert!(
        retry_warnings
            .iter()
            .any(|w| w.contains("cleared the escalation")),
        "the retry clears it once the store can be written again: {retry_warnings:?}"
    );
    assert!(!has_escalation(&releasing));
}

#[test]
fn quiet_judges_the_copy_it_would_hand_out() {
    let mut env = TestEnv::new();
    let main = env.init("sci");
    let (_keep, wt) = unregistered_checkout("sci");
    let copy = |id: &str| {
        std::fs::copy(
            main.join(format!("tasks/{id}.md")),
            wt.join(format!("tasks/{id}.md")),
        )
        .unwrap()
    };
    let park = |env: &TestEnv, id: &str| {
        as_agent(env, &wt, "agent-a")
            .args([
                "park",
                id,
                "bench",
                "--waiting-on",
                "user",
                "--reason",
                "quiet",
                "--minutes",
                "20",
            ])
            .assert()
            .success()
    };
    let a = id_of(env.json(&main, &["add", "A", "-p", "1"]));
    copy(&a);
    env.json(&wt, &["edit", &a, "--defer", "2099-01-02"]);
    park(&env, &a);
    let b = id_of(env.json(&main, &["add", "B", "-p", "1"]));
    copy(&b);
    env.json(&main, &["edit", &b, "--defer", "2099-01-02"]);
    park(&env, &b);
    let v = env.json(&main, &["quiet"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![b.as_str()], "{v}");
    assert!(v["tasks"][0]["deferred"].is_null(), "{v}");
    assert_eq!(
        v["tasks"][0]["park"]["worktree"],
        wt.to_string_lossy().as_ref()
    );
}

#[test]
fn list_parked_applies_the_filter_and_keeps_shelved_in_its_pool() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let small = id_of(env.json(&sci, &["add", "Small", "--size", "s"]));
    let shelved = id_of(env.json(&sci, &["add", "Shelved", "--size", "s"]));
    env.json(&sci, &["shelve", &shelved, "--defer", "30d", "later"]);
    let large = id_of(env.json(&sci, &["add", "Large", "--size", "l"]));
    let root = sci.display().to_string();
    for id in [&small, &shelved, &large] {
        write_park(&env, "sci", id, "agent-a", "agent", &root);
    }
    // A park whose task no scan holds: an unresolved row.
    write_park(&env, "sci", "sci-ffffff", "agent-a", "agent", &root);

    let all = list_ids(&env.json(&sci, &["list", "--parked"]));
    assert_eq!(all.len(), 4, "{all:?}");
    assert!(all.contains(&shelved), "shelved stays in the parked pool");
    assert!(all.contains(&"sci-ffffff".to_string()));

    let mut small_rows = list_ids(&env.json(&sci, &["list", "--parked", "--size", "s"]));
    small_rows.sort();
    let mut expected = vec![small.clone(), shelved.clone()];
    expected.sort();
    assert_eq!(
        small_rows, expected,
        "the unresolved row drops once a filter is given"
    );

    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parked", "-p", "2", "--size", "l"])),
        std::slice::from_ref(&large)
    );
}

#[test]
fn list_parked_waiting_on_narrows_to_who_the_park_waits_on() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let agent = id_of(env.json(&sci, &["add", "Agent work", "--size", "s"]));
    let user = id_of(env.json(&sci, &["add", "User work", "--size", "s"]));
    let large = id_of(env.json(&sci, &["add", "Large user work", "--size", "l"]));
    let root = sci.display().to_string();
    write_park(&env, "sci", &agent, "agent-a", "agent", &root);
    write_park(&env, "sci", &user, "agent-a", "user", &root);
    write_park(&env, "sci", &large, "agent-a", "user", &root);
    // A park whose task no scan holds still records who it waits on.
    write_park(&env, "sci", "sci-ffffff", "agent-a", "user", &root);

    let mut waiting = list_ids(&env.json(&sci, &["list", "--parked", "--waiting-on", "user"]));
    waiting.sort();
    let mut expected = vec![user.clone(), large.clone(), "sci-ffffff".to_string()];
    expected.sort();
    assert_eq!(
        waiting, expected,
        "the unresolved park filters on its own record"
    );
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--parked", "--waiting-on", "agent"])),
        std::slice::from_ref(&agent)
    );
    assert_eq!(
        list_ids(&env.json(
            &sci,
            &["list", "--parked", "--waiting-on", "user", "--size", "s"]
        )),
        std::slice::from_ref(&user),
        "a record filter narrows further and drops the unresolved row"
    );
    assert_eq!(
        list_ids(&env.json(
            &sci,
            &["search", "large", "--parked", "--waiting-on", "user"]
        )),
        std::slice::from_ref(&large)
    );

    let err = env.usage(&sci, &["list", "--waiting-on", "user"]);
    assert!(err.contains("--parked"), "{err}");
    let err = env.usage(&sci, &["list", "--parked", "--waiting-on", "nobody"]);
    assert!(
        err.contains("--waiting-on") && err.contains("nobody"),
        "{err}"
    );
}

#[test]
fn list_parked_waiting_on_reads_every_project_and_skips_left_out_parks() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let in_sci = id_of(env.json(&sci, &["add", "Sci review"]));
    let in_fam = id_of(env.json(&fam, &["add", "Fam review"]));
    write_park(
        &env,
        "sci",
        &in_sci,
        "agent-a",
        "user",
        &sci.display().to_string(),
    );
    write_park(
        &env,
        "fam",
        &in_fam,
        "agent-a",
        "user",
        &fam.display().to_string(),
    );
    // An agent park recorded in a checkout that no longer exists warns when it is read.
    write_park(
        &env,
        "sci",
        "sci-eeeeee",
        "agent-a",
        "agent",
        "/nonexistent/checkout",
    );

    let all = env.json(&sci, &["list", "--parked", "--all-projects"]);
    assert!(all["warnings"].to_string().contains("sci-eeeeee"), "{all}");

    let queue = env.json(
        &sci,
        &["list", "--parked", "--waiting-on", "user", "--all-projects"],
    );
    let mut ids = list_ids(&queue);
    ids.sort();
    let mut expected = vec![in_sci.clone(), in_fam.clone()];
    expected.sort();
    assert_eq!(ids, expected, "{queue}");
    assert!(
        !queue["warnings"].to_string().contains("sci-eeeeee"),
        "a park the filter leaves out is never read: {queue}"
    );
    assert_eq!(
        list_ids(&env.json(
            &sci,
            &[
                "list",
                "--parked",
                "--waiting-on",
                "user",
                "--project",
                "fam"
            ]
        )),
        std::slice::from_ref(&in_fam)
    );
}

/// Make `prefix`'s claim store directory read-only; false when it stays writable (root).
fn claims_read_only(env: &TestEnv, prefix: &str, read_only: bool) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let claims = env.claim_store(prefix).parent().unwrap().to_path_buf();
    let mode = if read_only { 0o555 } else { 0o755 };
    std::fs::set_permissions(&claims, std::fs::Permissions::from_mode(mode)).unwrap();
    if read_only && std::fs::write(claims.join("probe"), "").is_ok() {
        std::fs::remove_file(claims.join("probe")).unwrap();
        claims_read_only(env, prefix, false);
        eprintln!("skipped: a read-only directory is writable here (running as root)");
        return false;
    }
    true
}

fn parked_notes(env: &TestEnv, dir: &std::path::Path, id: &str) -> usize {
    env.json(dir, &["show", id])["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|note| note["text"].as_str().unwrap().starts_with("parked "))
        .count()
}

fn stored_park(env: &TestEnv, prefix: &str, id: &str) -> Option<toml::Value> {
    let store: toml::Value =
        toml::from_str(&std::fs::read_to_string(env.claim_store(prefix)).unwrap()).unwrap();
    store.get("parks").and_then(|parks| parks.get(id)).cloned()
}

#[test]
fn park_store_failure_after_the_note_names_the_rerun() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    json_as(&env, &sci, "agent-a", &["start", &id]);
    if !claims_read_only(&env, "sci", true) {
        return;
    }
    let error = error_as(&env, &sci, "agent-a", &["park", &id, "next step"]);
    claims_read_only(&env, "sci", false);
    assert_eq!(error["error"]["kind"], "io", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.ends_with(&format!(
            "; the note on {id} landed but it was not parked; rerun the same `tasks park` \
             command"
        )),
        "{detail}"
    );
    assert_eq!(parked_notes(&env, &sci, &id), 1);
    assert!(stored_park(&env, "sci", &id).is_none());
    assert!(stored_claim(&env, "sci", &id).get("session").is_some());

    json_as(&env, &sci, "agent-a", &["park", &id, "next step"]);
    assert_eq!(parked_notes(&env, &sci, &id), 2);
    assert!(stored_park(&env, "sci", &id).is_some());
    assert!(env.json(&sci, &["show", &id])["claim"].is_null());
}

/// A park entry for `id` naming `worktree`, written straight into the claim store.
fn park_in(env: &TestEnv, prefix: &str, id: &str, worktree: &std::path::Path) {
    let path = env.claim_store(prefix);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    text.push_str(&format!(
        "[parks.\"{id}\"]\nowner = \"someone\"\nsession = \"s\"\nhost = \"h\"\n\
         worktree = \"{}\"\nat = \"2026-01-02T00:00:00Z\"\nnext_step = \"next\"\n\
         waiting_on = \"user\"\ntitle = \"T\"\n",
        worktree.display()
    ));
    std::fs::write(&path, text).unwrap();
}

/// Sets `reviewed_at` on a record that `note --reviewed` already stamped.
fn backdate_review(dir: &std::path::Path, id: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("\nreviewed_at: ").unwrap() + "\nreviewed_at: ".len();
    let end = start + text[start..].find('\n').unwrap();
    std::fs::write(
        &path,
        format!("{}2026-01-01T00:00:00Z{}", &text[..start], &text[end..]),
    )
    .unwrap();
}

#[test]
fn parked_review_state_follows_the_copy_each_row_shows() {
    let mut env = TestEnv::new();
    let (main, side, dependency) = repo_with_worktree(&mut env);
    // A exists in both checkouts; the registered copy wins.
    let a = id_of(env.json(&main, &["add", "A", "--status", "idea"]));
    env.json(&main, &["dep", &a, "--on", &dependency]);
    env.json(&main, &["note", &a, "--reviewed", "scope: briefed"]);
    backdate_review(&main, &a);
    std::fs::copy(
        main.join(format!("tasks/{a}.md")),
        side.join(format!("tasks/{a}.md")),
    )
    .unwrap();
    // B exists only in the worktree.
    let b = id_of(env.json(&side, &["add", "B", "--status", "idea"]));
    env.json(&side, &["dep", &b, "--on", &dependency]);
    env.json(&side, &["note", &b, "--reviewed", "scope: briefed"]);
    backdate_review(&side, &b);
    // The dependency is done in the worktree's copy only.
    env.json(&side, &["done", &dependency]);
    park_in(&env, "sci", &a, &side);
    park_in(&env, "sci", &b, &side);
    for args in [["list", "--parked"].as_slice(), ["prime"].as_slice()] {
        let out = env.json(&main, args).to_string();
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        let rows = if args[0] == "prime" {
            &parsed["parked"]
        } else {
            &parsed["tasks"]
        };
        let row = |id: &str| {
            rows.as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} missing: {out}"))
        };
        assert_eq!(
            row(&a)["needs_review"],
            false,
            "A follows main's open copy: {out}"
        );
        assert_eq!(
            row(&b)["review_reason"],
            "woken",
            "B follows the worktree's done copy: {out}"
        );
    }
    let queue = env.json(&main, &["list", "--needs-review"]).to_string();
    assert!(!queue.contains(&a), "{queue}");
}

fn park_entry(key: &str, at: &str) -> String {
    format!(
        "[parks.\"{key}\"]\nowner = \"someone\"\nsession = \"s\"\nhost = \"h\"\n\
         worktree = \"/gone\"\nat = \"{at}\"\nnext_step = \"resume it\"\n\
         waiting_on = \"agent\"\ntitle = \"Ghost {key}\"\n"
    )
}

fn append_parks(env: &TestEnv, prefix: &str, entries: &[String]) {
    let path = env.claim_store(prefix);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    for entry in entries {
        text.push_str(entry);
    }
    std::fs::write(&path, text).unwrap();
}

fn git_project(env: &TestEnv, root: &std::path::Path, name: &str) -> std::path::PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    std::fs::write(dir.join("README.md"), format!("{name}\n")).unwrap();
    git(&dir, &["add", "README.md"]);
    git(&dir, &["commit", "-qm", "seed"]);
    env.json(&dir, &["init", "--prefix", name]);
    let config = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[git]\ncommit = true\n");
    std::fs::write(&config, text).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "init tasks"]);
    dir
}

#[test]
fn list_parked_by_project_limits_before_grouping_and_handles_displaced_and_malformed_keys() {
    let env = TestEnv::new();
    let root = tempfile::tempdir().unwrap();
    let root = root.path().canonicalize().unwrap();
    // `prd` retires for `suc`, then the two-step handoff reclaims the name: `prd -> prd1`,
    // `suc -> prd`. An old `prd-<hex>` id now belongs to `prd1`, not to the live `prd`.
    let prd = git_project(&env, &root, "prd");
    let suc = git_project(&env, &root, "suc");
    let old = id_of(env.json(&prd, &["add", "Displaced predecessor task"]));
    let old_hex = old.split_once('-').unwrap().1.to_string();
    env.json(&prd, &["start", &old]);
    env.json(&prd, &["done", &old, "Done before retirement"]);
    env.json(
        &prd,
        &["retire", "--successor", "suc", "--reason", "Replaced"],
    );
    git(&prd, &["add", "-A"]);
    git(&prd, &["commit", "-qm", "retire prd"]);
    env.json(&prd, &["rename", "prd", "prd1"]);
    env.json(&prd, &["commit", "-m", "rename prd -> prd1"]);
    env.json(&suc, &["rename", "suc", "prd"]);
    git(&prd, &["add", "-A"]);
    git(&prd, &["commit", "-qm", "handoff predecessor config"]);
    env.json(&suc, &["commit", "-m", "rename suc -> prd"]);
    let live = id_of(env.json(&suc, &["add", "Live successor task"]));
    let other = git_project(&env, &root, "aaa");
    let first = id_of(env.json(&other, &["add", "First project task"]));

    // Most recently parked first: aaa (newest), the displaced key, the live prd task, the
    // malformed key (oldest).
    let displaced_key = format!("prd-{old_hex}");
    append_parks(&env, "aaa", &[park_entry(&first, "2026-01-05T00:00:00Z")]);
    append_parks(
        &env,
        "prd",
        &[
            park_entry(&displaced_key, "2026-01-04T00:00:00Z"),
            park_entry(&live, "2026-01-03T00:00:00Z"),
            park_entry("not an id", "2026-01-02T00:00:00Z"),
        ],
    );
    // The displaced task's record is gone, so its park stays unresolved under its raw key.
    std::fs::remove_file(prd.join(format!("tasks/prd1-{old_hex}.md"))).unwrap();

    let nowhere = tempfile::tempdir().unwrap();
    let ids = [first.as_str(), &displaced_key, &live, "not an id"];
    let out = env
        .cmd(nowhere.path())
        .args([
            "--pretty",
            "list",
            "--parked",
            "--all-projects",
            "--by-project",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        by_project_layout(&text, &ids),
        strings(&[
            "aaa",
            &first,
            "",
            "prd",
            &live,
            "",
            "prd1",
            &displaced_key,
            "",
            "unresolved (invalid id)",
            "not an id",
        ]),
        "{text}"
    );
    assert!(
        stderr.contains("\"not an id\" is not a task id"),
        "{stderr}"
    );
    // One set of fixed widths across every section: each title starts at one column.
    let titles: Vec<usize> = text
        .lines()
        .filter(|line| line.contains("resume it"))
        .map(|line| {
            ["First project", "Live successor", "Ghost "]
                .iter()
                .find_map(|title| line.find(title))
                .unwrap()
        })
        .collect();
    assert_eq!(titles.len(), 4, "{text}");
    assert!(titles.windows(2).all(|pair| pair[0] == pair[1]), "{text}");

    // -n keeps the newest parks before grouping.
    let limited = env.pretty(
        nowhere.path(),
        &[
            "list",
            "--parked",
            "--all-projects",
            "--by-project",
            "-n",
            "2",
        ],
    );
    assert_eq!(
        by_project_layout(&limited, &ids),
        strings(&["aaa", &first, "", "prd1", &displaced_key]),
        "{limited}"
    );
}
