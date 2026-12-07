//! End-to-end tests for park wait reconciliation, `--on-decision`, write validation,
//! open-edge cycle search, picker holds, action explanations, repair isolation, and round-trips.

mod common;

use common::TestEnv;
use serde_json::Value;
use std::path::Path;

const D1: &str = "11111111-1111-4111-8111-111111111111";
const D2: &str = "22222222-2222-4222-8222-222222222222";

fn ok_json(env: &TestEnv, dir: &Path, args: &[&str]) -> Value {
    let out = env.cmd(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "command failed {args:?}\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout not json ({e}): {}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn err_json(env: &TestEnv, dir: &Path, args: &[&str]) -> Value {
    let out = env.cmd(dir).args(args).output().unwrap();
    assert!(
        !out.status.success(),
        "expected failure for {args:?}\nstdout: {}",
        String::from_utf8_lossy(&out.stdout)
    );
    serde_json::from_slice(&out.stderr).unwrap_or_else(|e| {
        panic!(
            "stderr not json ({e}): {}",
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn add_task(env: &TestEnv, dir: &Path, title: &str) -> String {
    ok_json(env, dir, &["add", title])["id"]
        .as_str()
        .unwrap()
        .to_string()
}

fn open_question(env: &TestEnv, dir: &Path, task_id: &str, uuid: &str) {
    ok_json(
        env,
        dir,
        &[
            "decision", "open", task_id, "--id", uuid, "--kind", "question", "--origin",
            "workflow", "--text", "Proceed?",
        ],
    );
}

#[test]
fn park_dependency_requires_open_edge_or_valid_decision_watch() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let a = add_task(&env, &aa, "Task A");
    let b = add_task(&env, &aa, "Task B");
    let c = add_task(&env, &aa, "Task C");
    let d = add_task(&env, &aa, "Task D");

    // Empty depends + --reason dependency refuses for both agent and user, naming remedies.
    for who in ["agent", "user"] {
        let err = err_json(
            &env,
            &aa,
            &[
                "park",
                &a,
                "wait for B",
                "--waiting-on",
                who,
                "--reason",
                "dependency",
            ],
        );
        assert_eq!(err["error"]["kind"], "validation", "{err}");
        let detail = err["error"]["detail"].as_str().unwrap();
        assert!(detail.contains("tasks dep"), "{detail}");
    }

    // All-closed (done + dropped) depends without --on-decision refuses.
    ok_json(&env, &aa, &["dep", &a, "--on", &b, "--on", &c]);
    ok_json(&env, &aa, &["done", &b]);
    ok_json(&env, &aa, &["drop", &c, "no longer needed"]);
    let err = err_json(&env, &aa, &["park", &a, "wait", "--reason", "dependency"]);
    assert_eq!(err["error"]["kind"], "validation", "{err}");

    // Unresolvable direct dependency refuses even when an open edge or valid watch is present.
    let task_path = aa.join(format!("tasks/{a}.md"));
    let text = std::fs::read_to_string(&task_path).unwrap();
    let injected = text.replace(
        &format!("depends: [{b}, {c}]"),
        &format!("depends: [{b}, {d}, zz-999999]"),
    );
    assert_ne!(text, injected);
    std::fs::write(&task_path, injected).unwrap();
    open_question(&env, &aa, &d, D1);
    let err = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{d}:{D1}"),
        ],
    );
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("zz-999999"),
        "{err}"
    );

    // Fix depends to open d -> user dependency park succeeds and stays waiting_on: user.
    std::fs::write(
        &task_path,
        text.replace(&format!("depends: [{b}, {c}]"), &format!("depends: [{d}]")),
    )
    .unwrap();
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "check with user",
            "--waiting-on",
            "user",
            "--reason",
            "dependency",
        ],
    );
    let shown = ok_json(&env, &aa, &["show", &a]);
    assert_eq!(shown["park"]["waiting_on"], "user");
    assert_eq!(shown["park"]["reason"], "dependency");
}

#[test]
fn park_on_decision_validation_and_repark_clear() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let a = add_task(&env, &aa, "Task A");
    let b = add_task(&env, &bb, "Task B");
    let closed_owner = add_task(&env, &bb, "Closed owner");
    open_question(&env, &aa, &a, D1);
    open_question(&env, &bb, &b, D1);
    open_question(&env, &bb, &b, D2);
    open_question(&env, &bb, &closed_owner, D1);
    ok_json(&env, &bb, &["done", &closed_owner]);

    // Refuses without --reason dependency
    let e = err_json(
        &env,
        &aa,
        &["park", &a, "wait", "--on-decision", &format!("{b}:{D1}")],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");

    // Refuses with --waiting-on user
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--waiting-on",
            "user",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{D1}"),
        ],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");

    // Refuses malformed target / bad UUIDv4
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            "bad",
        ],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:not-a-uuid"),
        ],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");

    // Refuses same-task target
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{a}:{D1}"),
        ],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");

    // Refuses closed owner
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{closed_owner}:{D1}"),
        ],
    );
    assert_eq!(e["error"]["kind"], "validation", "{e}");

    // Refuses missing decision
    let missing_uuid = "33333333-3333-4333-8333-333333333333";
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{missing_uuid}"),
        ],
    );
    assert_eq!(e["error"]["kind"], "decision_not_found", "{e}");

    // Succeeds on cross-project open owner with open decision D1
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "read decision D1",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{D1}"),
        ],
    );
    let shown = ok_json(&env, &aa, &["show", &a]);
    assert_eq!(shown["park"]["awaited_decision"]["task"], b);
    assert_eq!(shown["park"]["awaited_decision"]["decision"], D1);

    // Re-parking with D2 replaces it
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "read decision D2",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{D2}"),
        ],
    );
    let shown = ok_json(&env, &aa, &["show", &a]);
    assert_eq!(shown["park"]["awaited_decision"]["decision"], D2);

    // Re-parking without --on-decision clears it
    ok_json(
        &env,
        &aa,
        &["park", &a, "pause session", "--reason", "session"],
    );
    let shown = ok_json(&env, &aa, &["show", &a]);
    assert!(shown["park"].get("awaited_decision").is_none());

    // Refuses already-resolved decision
    ok_json(
        &env,
        &bb,
        &[
            "decision", "answer", &b, D1, "--reply", "answered", "--by", "user",
        ],
    );
    let e = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "wait",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{D1}"),
        ],
    );
    assert_eq!(e["error"]["kind"], "decision_conflict", "{e}");
}

#[test]
fn park_refuses_return_cycle_even_with_downstream_defect_branch() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let a = add_task(&env, &aa, "Task A");
    let b = add_task(&env, &bb, "Task B");
    let c = add_task(&env, &bb, "Task C");
    let x = add_task(&env, &aa, "Task X");

    // A -> B -> C -> A with C done allows A to park (even with downstream defect branch A -> X -> zz-999999)
    ok_json(&env, &aa, &["dep", &a, "--on", &x]);
    ok_json(&env, &aa, &["dep", &a, "--on", &b]);
    ok_json(&env, &bb, &["dep", &b, "--on", &c]);
    let x_path = aa.join(format!("tasks/{x}.md"));
    let x_raw = std::fs::read_to_string(&x_path).unwrap();
    std::fs::write(
        &x_path,
        x_raw.replace("depends: []", "depends: [zz-999999]"),
    )
    .unwrap();
    let c_path = bb.join(format!("tasks/{c}.md"));
    let c_raw = std::fs::read_to_string(&c_path).unwrap();
    std::fs::write(
        &c_path,
        c_raw.replace("depends: []", &format!("depends: [{a}]")),
    )
    .unwrap();
    ok_json(&env, &bb, &["done", "--force", &c]);
    ok_json(
        &env,
        &aa,
        &["park", &a, "wait for B", "--reason", "dependency"],
    );

    // Also allowed when C is dropped
    ok_json(&env, &bb, &["edit", &c, "--status", "todo"]);
    ok_json(&env, &bb, &["drop", &c, "dropped for test"]);
    ok_json(
        &env,
        &aa,
        &["park", &a, "wait for B again", "--reason", "dependency"],
    );

    // Reopen C: with broken downstream branch A -> X -> zz-999999 already present,
    // park MUST still refuse A with cycle A -> B -> C -> A!
    ok_json(&env, &bb, &["edit", &c, "--status", "todo"]);

    let err = err_json(&env, &aa, &["park", &a, "wait", "--reason", "dependency"]);
    assert_eq!(err["error"]["kind"], "cycle", "{err}");
    let detail = err["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains(&a) && detail.contains(&b) && detail.contains(&c),
        "{detail}"
    );
}

#[test]
fn refused_dependency_park_preserves_prior_park_claim_notes_and_related() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let a = add_task(&env, &aa, "Task A");
    let b = add_task(&env, &aa, "Task B");
    ok_json(
        &env,
        &aa,
        &["park", &a, "initial session pause", "--reason", "session"],
    );

    let task_path = aa.join(format!("tasks/{a}.md"));
    let store_path = env.claim_store("aa");
    let before_task = std::fs::read(&task_path).unwrap();
    let before_store = std::fs::read(&store_path).unwrap();

    // Refused unbound dependency park mentioning b in prose must NOT touch notes, related, or store
    let err = err_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            &format!("waiting on {b}"),
            "--reason",
            "dependency",
        ],
    );
    assert_eq!(err["error"]["kind"], "validation", "{err}");
    assert_eq!(std::fs::read(&task_path).unwrap(), before_task);
    assert_eq!(std::fs::read(&store_path).unwrap(), before_store);
}

#[test]
fn dependency_park_stop_note_records_open_direct_prereqs_only() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let a = add_task(&env, &aa, "Task A");
    let open_dep = add_task(&env, &aa, "Open dep");
    let done_dep = add_task(&env, &aa, "Done dep");
    let watcher = add_task(&env, &aa, "Decision owner");
    open_question(&env, &aa, &watcher, D1);
    ok_json(
        &env,
        &aa,
        &["dep", &a, "--on", &open_dep, "--on", &done_dep],
    );
    ok_json(&env, &aa, &["done", &done_dep]);

    ok_json(
        &env,
        &aa,
        &[
            "park",
            &a,
            "resume once ready",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{watcher}:{D1}"),
        ],
    );
    let shown = ok_json(&env, &aa, &["show", &a]);
    let notes = shown["task"]["notes"].as_array().unwrap();
    let last = notes.last().unwrap()["text"].as_str().unwrap();
    assert!(
        last.contains(&open_dep),
        "expected open dep in stop note: {last}"
    );
    assert!(
        !last.contains(&done_dep),
        "closed dep must be omitted from stop note: {last}"
    );
    assert!(
        last.contains(&format!("{watcher}:{D1}")),
        "expected watched decision in stop note: {last}"
    );
}
