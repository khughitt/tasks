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

fn find_parked_row<'a>(rows: &'a [Value], id: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("parked row for {id} not found in {rows:?}"))
}

fn parked_row(env: &TestEnv, dir: &Path, id: &str) -> Value {
    let out = ok_json(env, dir, &["list", "--parked"]);
    find_parked_row(out["tasks"].as_array().unwrap(), id).clone()
}

fn write_legacy_park(
    env: &TestEnv,
    prefix: &str,
    task_id: &str,
    worktree: &Path,
    waiting_on: &str,
    reason: Option<&str>,
    next_step: &str,
) {
    let store_path = env.claim_store(prefix);
    std::fs::create_dir_all(store_path.parent().unwrap()).unwrap();
    let mut existing = std::fs::read_to_string(&store_path).unwrap_or_default();
    let reason_line = reason
        .map(|r| format!("reason = \"{r}\"\n"))
        .unwrap_or_default();
    let entry = format!(
        "\n[parks.{task_id}]\nowner = \"worker\"\nsession = \"sid:1\"\nhost = \"host-a\"\nworktree = \"{}\"\nat = \"2026-10-30T10:00:00Z\"\nnext_step = \"{}\"\nwaiting_on = \"{waiting_on}\"\n{reason_line}title = \"Legacy {task_id}\"\n",
        worktree.display(),
        next_step.replace('"', "\\\"")
    );
    existing.push_str(&entry);
    std::fs::write(&store_path, existing).unwrap();
}

#[test]
fn seven_audit_patterns_match_spec_table() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");

    // 1. All-closed recorded dependencies -> wait.state == "met", pretty renders "recorded dependencies met"
    let t1 = add_task(&env, &aa, "All closed dep park");
    let dep1 = add_task(&env, &aa, "Closed dep 1");
    let dep2 = add_task(&env, &aa, "Dropped dep 2");
    ok_json(&env, &aa, &["dep", &t1, "--on", &dep1, "--on", &dep2]);
    ok_json(
        &env,
        &aa,
        &["park", &t1, "resume after deps", "--reason", "dependency"],
    );
    ok_json(&env, &aa, &["done", &dep1]);
    ok_json(&env, &aa, &["drop", &dep2, "superseded"]);

    // 2. Empty legacy dependency park -> wait.state == "unbound"; fresh dependency park refused
    let t2 = add_task(&env, &aa, "Empty legacy dep park");
    write_legacy_park(
        &env,
        "aa",
        &t2,
        &aa,
        "agent",
        Some("dependency"),
        "waiting on upstream",
    );

    // 3. Empty legacy dependency park citing downstream ID only in prose -> wait.state == "unbound" (no prose inference)
    let t3 = add_task(&env, &aa, "Prose-only legacy dep park");
    let prose_target = add_task(&env, &bb, "Prose target");
    write_legacy_park(
        &env,
        "aa",
        &t3,
        &aa,
        "agent",
        Some("dependency"),
        &format!("Wait for {prose_target} to land"),
    );

    // 4. Unrelated open edge -> wait.state == "open"
    let t4 = add_task(&env, &aa, "Open edge dep park");
    let open_dep = add_task(&env, &bb, "Still open dep");
    ok_json(&env, &aa, &["dep", &t4, "--on", &open_dep]);
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &t4,
            "resume after open dep",
            "--reason",
            "dependency",
        ],
    );

    // 5. Single closed edge -> wait.state == "met"
    let t5 = add_task(&env, &aa, "Single closed edge dep park");
    let single_dep = add_task(&env, &aa, "Single dep");
    ok_json(&env, &aa, &["dep", &t5, "--on", &single_dep]);
    ok_json(
        &env,
        &aa,
        &["park", &t5, "resume after single", "--reason", "dependency"],
    );
    ok_json(&env, &aa, &["done", &single_dep]);

    // 6. External wait via --reason environment -> omits wait
    let t6 = add_task(&env, &aa, "External environment park");
    ok_json(
        &env,
        &aa,
        &["park", &t6, "wait for CI runner", "--reason", "environment"],
    );

    // 7. Calendar/date route (defer) -> omits wait
    let t7 = add_task(&env, &aa, "Calendar deferred park");
    ok_json(&env, &aa, &["edit", &t7, "--defer", "2027-01-15"]);
    ok_json(
        &env,
        &aa,
        &["park", &t7, "recheck on 2027-01-15", "--reason", "session"],
    );

    let listed = ok_json(&env, &aa, &["list", "--parked"]);
    let rows = listed["tasks"].as_array().unwrap();

    let r1 = find_parked_row(rows, &t1);
    assert_eq!(r1["wait"]["state"], "met", "{r1}");
    assert_eq!(r1["wait"]["tasks"].as_array().unwrap().len(), 2);

    let r2 = find_parked_row(rows, &t2);
    assert_eq!(r2["wait"]["state"], "unbound", "{r2}");
    let err = err_json(
        &env,
        &aa,
        &["park", &t2, "retry dep", "--reason", "dependency"],
    );
    assert_eq!(err["error"]["kind"], "validation", "{err}");

    let r3 = find_parked_row(rows, &t3);
    assert_eq!(r3["wait"]["state"], "unbound", "{r3}");
    assert!(r3["wait"]["tasks"].as_array().unwrap().is_empty(), "{r3}");

    let r4 = find_parked_row(rows, &t4);
    assert_eq!(r4["wait"]["state"], "open", "{r4}");
    assert_eq!(r4["wait"]["tasks"][0]["id"], open_dep);
    assert_eq!(r4["wait"]["tasks"][0]["state"], "open");

    let r5 = find_parked_row(rows, &t5);
    assert_eq!(r5["wait"]["state"], "met", "{r5}");
    assert_eq!(r5["wait"]["tasks"][0]["id"], single_dep);
    assert_eq!(r5["wait"]["tasks"][0]["state"], "met");

    let r6 = find_parked_row(rows, &t6);
    assert!(r6.get("wait").is_none(), "{r6}");

    let r7 = find_parked_row(rows, &t7);
    assert!(r7.get("wait").is_none(), "{r7}");

    // Pretty output renders "recorded dependencies met" for met parks.
    let pretty = env
        .cmd(&aa)
        .args(["list", "--parked", "--pretty"])
        .output()
        .unwrap();
    assert!(pretty.status.success());
    let pretty_text = String::from_utf8_lossy(&pretty.stdout);
    assert!(
        pretty_text.contains("recorded dependencies met"),
        "expected met summary in pretty output:\n{pretty_text}"
    );
}

#[test]
fn dynamic_edge_lifecycle_add_remove_partial_reopen() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let a = add_task(&env, &aa, "Task A");
    let b = add_task(&env, &aa, "Task B");
    let c = add_task(&env, &aa, "Task C");
    let e = add_task(&env, &aa, "Task E");
    let user_task = add_task(&env, &aa, "User dep task");

    ok_json(&env, &aa, &["dep", &a, "--on", &b, "--on", &c]);
    ok_json(
        &env,
        &aa,
        &["park", &a, "wait on B and C", "--reason", "dependency"],
    );
    ok_json(&env, &aa, &["dep", &user_task, "--on", &b]);
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &user_task,
            "user wait on B",
            "--waiting-on",
            "user",
            "--reason",
            "dependency",
        ],
    );

    // Close B -> A still open (B=met, C=open); user_task wait is met but stays waiting_on=user.
    ok_json(&env, &aa, &["done", &b]);
    let rows = ok_json(&env, &aa, &["list", "--parked"])["tasks"]
        .as_array()
        .unwrap()
        .clone();
    let ra = find_parked_row(&rows, &a);
    assert_eq!(ra["wait"]["state"], "open");
    assert!(
        ra["wait"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == b && t["state"] == "met")
    );
    assert!(
        ra["wait"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == c && t["state"] == "open")
    );
    let ru = find_parked_row(&rows, &user_task);
    assert_eq!(ru["wait"]["state"], "met");
    assert_eq!(ru["park"]["waiting_on"], "user");
    let ready = ok_json(&env, &aa, &["ready"]);
    assert!(
        !ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == user_task),
        "user dependency park must remain user-held even when wait is met: {ready}"
    );

    // Add E -> open with E=open.
    ok_json(&env, &aa, &["dep", &a, "--on", &e]);
    let rows = ok_json(&env, &aa, &["list", "--parked"])["tasks"]
        .as_array()
        .unwrap()
        .clone();
    let ra = find_parked_row(&rows, &a);
    assert_eq!(ra["wait"]["state"], "open");
    assert!(
        ra["wait"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == e && t["state"] == "open")
    );

    // Close C, remove E -> wait becomes met.
    ok_json(&env, &aa, &["done", &c]);
    ok_json(&env, &aa, &["dep", &a, "--rm", &e]);
    let rows = ok_json(&env, &aa, &["list", "--parked"])["tasks"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(find_parked_row(&rows, &a)["wait"]["state"], "met");

    // Remove B and C -> wait becomes unbound.
    ok_json(&env, &aa, &["dep", &a, "--rm", &b, "--rm", &c]);
    let rows = ok_json(&env, &aa, &["list", "--parked"])["tasks"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(find_parked_row(&rows, &a)["wait"]["state"], "unbound");

    // Reopen B and re-add -> wait returns to open.
    ok_json(&env, &aa, &["edit", &b, "--status", "todo"]);
    ok_json(&env, &aa, &["dep", &a, "--on", &b]);
    let rows = ok_json(&env, &aa, &["list", "--parked"])["tasks"]
        .as_array()
        .unwrap()
        .clone();
    let ra = find_parked_row(&rows, &a);
    assert_eq!(ra["wait"]["state"], "open");
    assert_eq!(ra["wait"]["tasks"][0]["id"], b);
    assert_eq!(ra["wait"]["tasks"][0]["state"], "open");
}

#[test]
fn mismatched_authority_aliases_and_move_chains() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let cc = env.init("cc");
    let aa_wt = env.init_forced("aa");

    // Add an alias `oldbb` -> `bb` in registry projects.toml.
    let projects_toml = env.home.path().join(".config/tasks/projects.toml");
    let reg_text = std::fs::read_to_string(&projects_toml).unwrap();
    let reg_updated = if reg_text.contains("[aliases]") {
        reg_text.replacen("[aliases]", "[aliases]\noldbb = \"bb\"", 1)
    } else {
        format!("{reg_text}\n[aliases]\noldbb = \"bb\"\n")
    };
    std::fs::write(&projects_toml, reg_updated).unwrap();

    // Create task b in bb, open decision D1 on it, then create a task b_to_move we link before moving to cc.
    let b = add_task(&env, &bb, "Aliased dep target");
    let b_hex = b.split_once('-').unwrap().1.to_string();
    let b_alias = format!("oldbb-{b_hex}");
    open_question(&env, &bb, &b, D1);

    let b_to_move = add_task(&env, &bb, "Moved dep target");

    // Create task a in aa_wt (a second checkout/worktree of aa) with different local depends
    // from aa main, to prove recorded-worktree authority vs registered foreign authority.
    let a = add_task(&env, &aa_wt, "Worktree parked task");
    let wt_dep = add_task(&env, &aa_wt, "Worktree local open dep");
    ok_json(
        &env,
        &aa_wt,
        &["dep", &a, "--on", &wt_dep, "--on", &b_to_move],
    );
    // Move b_to_move -> cc AFTER linking so a's depends holds the historical moved ID.
    let moved = ok_json(&env, &bb, &["move", &b_to_move, "--to", "cc"]);
    let moved_id = moved["id"].as_str().unwrap().to_string();
    // Park with alias prefix on --on-decision -> must resolve & store canonical bb-<hex>.
    ok_json(
        &env,
        &aa_wt,
        &[
            "park",
            &a,
            "wait on alias decision and moved dep",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b_alias}:{D1}"),
        ],
    );
    let shown = ok_json(&env, &aa_wt, &["show", &a]);
    assert_eq!(shown["park"]["awaited_decision"]["task"], b, "{shown}");

    // Copy a into main checkout aa WITHOUT wt_dep in depends (stale main copy).
    // Evaluating from aa main must still read a from its recorded worktree aa_wt,
    // finding wt_dep=open and moved_id=open (via move chain).
    std::fs::copy(
        aa_wt.join(format!("tasks/{a}.md")),
        aa.join(format!("tasks/{a}.md")),
    )
    .unwrap();
    let main_a_path = aa.join(format!("tasks/{a}.md"));
    let main_a = std::fs::read_to_string(&main_a_path).unwrap();
    std::fs::write(&main_a_path, main_a.replace(&wt_dep, &moved_id)).unwrap();

    let listed = ok_json(&env, &aa, &["list", "--parked", "--all-projects"]);
    let row = find_parked_row(listed["tasks"].as_array().unwrap(), &a);
    assert_eq!(row["wait"]["state"], "open", "{row}");
    let task_ids: Vec<&str> = row["wait"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(
        task_ids.contains(&wt_dep.as_str()),
        "expected recorded worktree edge {wt_dep}, got {row}"
    );
    assert_eq!(row["wait"]["decision"]["task"], b);
    assert_eq!(row["wait"]["decision"]["state"], "open");

    // Close moved target in cc -> moved edge transitions to met through registered authority.
    ok_json(&env, &cc, &["done", &moved_id]);
    let listed2 = ok_json(&env, &aa, &["list", "--parked", "--all-projects"]);
    let row2 = find_parked_row(listed2["tasks"].as_array().unwrap(), &a);
    assert!(
        row2["wait"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["state"] == "met"),
        "{row2}"
    );

    // `tasks check` ignores host-local parks (clean exit, zero errors).
    let chk = env.check(&aa);
    assert!(chk["errors"].as_array().unwrap().is_empty(), "{chk}");
}

#[test]
fn unreadable_source_with_resolved_decision_watch_reports_unknown() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let a = add_task(&env, &aa, "Vanishing worktree task");
    let b = add_task(&env, &bb, "Decision owner");
    open_question(&env, &bb, &b, D1);

    // Park in a temporary worktree checkout of aa that we then delete.
    let ephemeral_wt = env.home.path().join("ephemeral-aa-wt");
    std::fs::create_dir_all(&ephemeral_wt).unwrap();
    ok_json(&env, &ephemeral_wt, &["init", "--prefix", "aa", "--force"]);
    // Re-register aa back to original main checkout so registry points to aa,
    // while the park's recorded worktree points to ephemeral_wt.
    let projects_toml = env.home.path().join(".config/tasks/projects.toml");
    let reg_raw = std::fs::read_to_string(&projects_toml).unwrap();
    std::fs::write(
        &projects_toml,
        reg_raw.replace(
            &ephemeral_wt.display().to_string(),
            &aa.display().to_string(),
        ),
    )
    .unwrap();
    std::fs::copy(
        aa.join(format!("tasks/{a}.md")),
        ephemeral_wt.join(format!("tasks/{a}.md")),
    )
    .unwrap();
    ok_json(
        &env,
        &ephemeral_wt,
        &[
            "park",
            &a,
            "wait on B decision",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{b}:{D1}"),
        ],
    );
    // Resolve the foreign decision so the watch itself is met.
    ok_json(
        &env,
        &bb,
        &[
            "decision", "answer", &b, D1, "--reply", "go", "--by", "user",
        ],
    );
    // Remove the recorded worktree AND remove the task file from main so source is unreadable.
    std::fs::remove_dir_all(&ephemeral_wt).unwrap();
    std::fs::remove_file(aa.join(format!("tasks/{a}.md"))).unwrap();

    for (cmd_args, key) in [
        (&["list", "--parked"][..], "tasks"),
        (&["prime"][..], "parked"),
    ] {
        let out = ok_json(&env, &aa, cmd_args);
        let row = find_parked_row(out[key].as_array().unwrap(), &a);
        assert_eq!(row["wait"]["state"], "unknown", "{cmd_args:?}: {row}");
        assert_eq!(row["wait"]["decision"]["state"], "met", "{row}");
        let diags = row["wait"]["diagnostics"].as_array().unwrap();
        assert!(
            diags.iter().any(|d| d["code"] == "source_unreadable"
                && d["task"] == a
                && d["worktree"].as_str().unwrap().contains("ephemeral-aa-wt")),
            "expected source_unreadable diagnostic naming task and worktree: {row}"
        );
    }
}

#[test]
fn shared_open_edge_cycle_fixtures_close_drop_reopen() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");

    let a = add_task(&env, &aa, "Cycle A");
    let b = add_task(&env, &bb, "Cycle B");
    let c = add_task(&env, &bb, "Cycle C");
    let x = add_task(&env, &aa, "Downstream caller X");
    let m = add_task(&env, &aa, "Missing dep caller M");
    let sess = add_task(&env, &aa, "Session park in cycle");

    // Link X -> B before injecting the C -> A cycle edge on disk.
    ok_json(&env, &aa, &["dep", &x, "--on", &b]);
    // Cross-project cycle A -> B -> C -> A.
    ok_json(&env, &aa, &["dep", &a, "--on", &b]);
    ok_json(&env, &bb, &["dep", &b, "--on", &c]);
    let c_path = bb.join(format!("tasks/{c}.md"));
    let c_raw = std::fs::read_to_string(&c_path).unwrap();
    std::fs::write(
        &c_path,
        c_raw.replace("depends: []", &format!("depends: [{a}]")),
    )
    .unwrap();

    // With C done: park A, read shows B=open and no cycle.
    ok_json(&env, &bb, &["done", "--force", &c]);
    ok_json(
        &env,
        &aa,
        &["park", &a, "wait on B", "--reason", "dependency"],
    );
    let row = parked_row(&env, &aa, &a);
    assert_eq!(row["wait"]["state"], "open", "{row}");
    assert!(row["wait"].get("cycle").is_none(), "{row}");

    // With C dropped: same.
    ok_json(&env, &bb, &["edit", &c, "--status", "todo"]);
    ok_json(&env, &bb, &["drop", &c, "dropped"]);
    let row = parked_row(&env, &aa, &a);
    assert_eq!(row["wait"]["state"], "open", "{row}");
    assert!(row["wait"].get("cycle").is_none(), "{row}");

    // Reopen C -> read reports cycle [A, B, C, A], and new park refuses with cycle.
    ok_json(&env, &bb, &["edit", &c, "--status", "todo"]);
    let row = parked_row(&env, &aa, &a);
    assert_eq!(row["wait"]["state"], "cycle", "{row}");
    let cyc: Vec<&str> = row["wait"]["cycle"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(cyc, vec![a.as_str(), b.as_str(), c.as_str(), a.as_str()]);
    let err = err_json(&env, &aa, &["park", &a, "retry", "--reason", "dependency"]);
    assert_eq!(err["error"]["kind"], "cycle", "{err}");

    // Multi-project member cycle: B parked in bb shows cycle even when listing bb alone.
    write_legacy_park(&env, "bb", &b, &bb, "agent", Some("dependency"), "wait C");
    let row_b = parked_row(&env, &bb, &b);
    assert_eq!(row_b["wait"]["state"], "cycle", "{row_b}");

    // Downstream-only cycle: X -> B (where B -> C -> A -> B) -> X gets downstream_cycle diagnostic.
    ok_json(&env, &aa, &["park", &x, "wait B", "--reason", "dependency"]);
    let row_x = parked_row(&env, &aa, &x);
    assert_eq!(row_x["wait"]["state"], "open", "{row_x}");
    assert!(
        row_x["wait"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "downstream_cycle"),
        "{row_x}"
    );

    // Downstream unknown: M -> N -> missing zz-999999 -> M gets downstream_unknown diagnostic.
    let n = add_task(&env, &aa, "Intermediate N");
    ok_json(&env, &aa, &["dep", &m, "--on", &n]);
    let n_path = aa.join(format!("tasks/{n}.md"));
    let n_raw = std::fs::read_to_string(&n_path).unwrap();
    std::fs::write(
        &n_path,
        n_raw.replace("depends: []", "depends: [zz-999999]"),
    )
    .unwrap();
    ok_json(&env, &aa, &["park", &m, "wait N", "--reason", "dependency"]);
    let row_m = parked_row(&env, &aa, &m);
    assert_eq!(row_m["wait"]["state"], "open", "{row_m}");
    assert!(
        row_m["wait"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "downstream_unknown" && d["task"] == "zz-999999"),
        "{row_m}"
    );

    // Non-dependency park (session) in a 2-node open-edge cycle still surfaces wait.state == "cycle".
    let sess2 = add_task(&env, &aa, "Session cycle peer");
    ok_json(&env, &aa, &["dep", &sess, "--on", &sess2]);
    let s2_path = aa.join(format!("tasks/{sess2}.md"));
    let s2_raw = std::fs::read_to_string(&s2_path).unwrap();
    std::fs::write(
        &s2_path,
        s2_raw.replace("depends: []", &format!("depends: [{sess}]")),
    )
    .unwrap();
    ok_json(
        &env,
        &aa,
        &["park", &sess, "session pause", "--reason", "session"],
    );
    let row_s = parked_row(&env, &aa, &sess);
    assert_eq!(row_s["wait"]["state"], "cycle", "{row_s}");
}

#[test]
fn decision_watch_picker_pools_actions_summary_and_superseding_parks() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");

    let todo_watcher = add_task(&env, &aa, "Todo parked watcher");
    let doing_watcher = add_task(&env, &aa, "Doing parked watcher");
    let owner = add_task(&env, &bb, "Foreign decision owner");
    open_question(&env, &bb, &owner, D1);
    open_question(&env, &bb, &owner, D2);

    // Park todo_watcher (todo status) on owner:D1, and doing_watcher (doing status) on owner:D2.
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &todo_watcher,
            "wait on D1",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{owner}:{D1}"),
        ],
    );
    ok_json(&env, &aa, &["start", &doing_watcher]);
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &doing_watcher,
            "wait on D2",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{owner}:{D2}"),
        ],
    );

    // Both pools must hold their respective watchers!
    let ready = ok_json(&env, &aa, &["ready"]);
    assert!(
        !ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == todo_watcher),
        "ready must exclude open decision-watch todo park: {ready}"
    );
    let next = ok_json(&env, &aa, &["next"]);
    assert_ne!(
        next["next"]["id"], doing_watcher,
        "next must exclude open decision-watch doing park: {next}"
    );
    let lanes = ok_json(&env, &aa, &["lanes"]);
    for lane_arr in [&lanes["active"], &lanes["ready"]] {
        if let Some(arr) = lane_arr.as_array() {
            assert!(
                !arr.iter()
                    .any(|r| r["id"] == todo_watcher || r["id"] == doing_watcher),
                "lanes active/ready must not include decision-watch held tasks: {lanes}"
            );
        }
    }

    // show, list --actions, search --actions, list --parked --actions all carry park_wait in reasons[].
    for (label, actions) in [
        (
            "show",
            ok_json(&env, &aa, &["show", &todo_watcher])["actions"].clone(),
        ),
        (
            "list --actions",
            ok_json(&env, &aa, &["list", "--actions"])["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"] == todo_watcher)
                .unwrap()["actions"]
                .clone(),
        ),
        (
            "search --actions",
            ok_json(&env, &aa, &["search", "Todo parked", "--actions"])["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["id"] == todo_watcher)
                .unwrap()["actions"]
                .clone(),
        ),
        (
            "list --parked --actions",
            find_parked_row(
                ok_json(&env, &aa, &["list", "--parked", "--actions"])["tasks"]
                    .as_array()
                    .unwrap(),
                &todo_watcher,
            )["actions"]
                .clone(),
        ),
    ] {
        let pick_up = actions
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["action"] == "pick_up")
            .unwrap_or_else(|| panic!("{label}: missing pick_up in {actions}"));
        assert_eq!(pick_up["available"], false, "{label}: {pick_up}");
        assert!(
            pick_up["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["code"] == "park_wait"),
            "{label}: expected park_wait in reasons: {pick_up}"
        );
    }

    // prime --summary preserves wait and summary.full recovery route.
    let summary = ok_json(&env, &aa, &["prime", "--summary"]);
    let srow = find_parked_row(summary["parked"].as_array().unwrap(), &todo_watcher);
    assert_eq!(srow["wait"]["state"], "open", "{srow}");
    assert!(summary["summary"]["full"].is_array(), "{summary}");

    // Resolve D1 via reply and D2 via withdraw -> both release their holds; park_wait moves to signals[].
    ok_json(
        &env,
        &bb,
        &[
            "decision", "answer", &owner, D1, "--reply", "proceed", "--by", "user",
        ],
    );
    ok_json(
        &env,
        &bb,
        &[
            "decision",
            "withdraw",
            &owner,
            D2,
            "--reason",
            "superseded",
            "--by",
            "user",
        ],
    );
    let ready_after = ok_json(&env, &aa, &["ready"]);
    assert!(
        ready_after["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == todo_watcher),
        "ready must admit todo_watcher after D1 resolved: {ready_after}"
    );
    let show_after = ok_json(&env, &aa, &["show", &todo_watcher]);
    let pick_up_after = show_after["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["action"] == "pick_up")
        .unwrap();
    assert_eq!(pick_up_after["available"], true, "{pick_up_after}");
    assert!(
        pick_up_after["signals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["code"] == "park_wait"),
        "expected met park_wait in signals: {pick_up_after}"
    );

    // Unknown watch (closed owner without resolving D3, plus newer UUID D4) keeps hold!
    let owner2 = add_task(&env, &bb, "Closing owner");
    let d3 = "33333333-3333-4333-8333-333333333333";
    let d4 = "44444444-4444-4444-8444-444444444444";
    open_question(&env, &bb, &owner2, d3);
    let unknown_watcher = add_task(&env, &aa, "Unknown watch task");
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &unknown_watcher,
            "wait on D3",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{owner2}:{d3}"),
        ],
    );
    open_question(&env, &bb, &owner2, d4);
    ok_json(&env, &bb, &["done", &owner2]);
    let row_u = parked_row(&env, &aa, &unknown_watcher);
    assert_eq!(row_u["wait"]["state"], "unknown", "{row_u}");
    let ready_u = ok_json(&env, &aa, &["ready"]);
    assert!(
        !ready_u["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == unknown_watcher),
        "unknown decision watch must keep hold in ready: {ready_u}"
    );

    // Newer user park supersedes agent watch and keeps its own linked decision; resolving foreign
    // decision never transfers or clears the user park.
    let d_user = "55555555-5555-4555-8555-555555555555";
    let d_foreign = "66666666-6666-4666-8666-666666666666";
    open_question(&env, &bb, &owner, d_foreign);
    open_question(&env, &aa, &todo_watcher, d_user);
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &todo_watcher,
            "watch foreign",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{owner}:{d_foreign}"),
        ],
    );
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &todo_watcher,
            "user review now",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision",
            d_user,
        ],
    );
    ok_json(
        &env,
        &bb,
        &[
            "decision", "answer", &owner, d_foreign, "--reply", "done", "--by", "user",
        ],
    );
    let shown_u = ok_json(&env, &aa, &["show", &todo_watcher]);
    assert_eq!(shown_u["park"]["waiting_on"], "user", "{shown_u}");
    assert_eq!(shown_u["park"]["decision_id"], d_user, "{shown_u}");
    assert!(shown_u["park"].get("awaited_decision").is_none());
}

#[test]
fn read_only_projection_isolates_existing_same_task_repair() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");

    let same_task = add_task(&env, &aa, "Same-task linked user park");
    let foreign_watcher = add_task(&env, &aa, "Foreign decision watcher");
    let foreign_owner = add_task(&env, &bb, "Foreign owner");

    open_question(&env, &aa, &same_task, D1);
    open_question(&env, &bb, &foreign_owner, D2);

    ok_json(
        &env,
        &aa,
        &[
            "park",
            &same_task,
            "review D1",
            "--waiting-on",
            "user",
            "--reason",
            "review",
            "--decision",
            D1,
        ],
    );
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &foreign_watcher,
            "wait foreign D2",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{foreign_owner}:{D2}"),
        ],
    );

    // Resolve both decisions.
    ok_json(
        &env,
        &aa,
        &[
            "decision", "answer", &same_task, D1, "--reply", "ok", "--by", "user",
        ],
    );
    ok_json(
        &env,
        &bb,
        &[
            "decision",
            "answer",
            &foreign_owner,
            D2,
            "--reply",
            "ok",
            "--by",
            "user",
        ],
    );

    // Snapshot foreign_watcher task file bytes before reads.
    let fw_path = aa.join(format!("tasks/{foreign_watcher}.md"));
    let fw_bytes_before = std::fs::read(&fw_path).unwrap();

    // Observe-only reads: prime, list --parked, show, tree --deps --frontier.
    let _ = ok_json(&env, &aa, &["prime"]);
    let _ = ok_json(&env, &aa, &["list", "--parked"]);
    let _ = ok_json(&env, &aa, &["show", &foreign_watcher]);
    let _ = ok_json(
        &env,
        &aa,
        &["tree", "--deps", "--frontier", &foreign_watcher],
    );

    // Verify foreign_watcher task file is byte-identical and its park entry still exists with awaited_decision intact!
    assert_eq!(std::fs::read(&fw_path).unwrap(), fw_bytes_before);
    let store_after = std::fs::read_to_string(env.claim_store("aa")).unwrap();
    assert!(
        store_after.contains(&format!("[parks.{foreign_watcher}]")),
        "foreign awaited_decision park must NEVER be auto-repaired or removed by reads:\n{store_after}"
    );
    assert!(
        store_after.contains(D2),
        "awaited_decision UUID must remain untouched in store:\n{store_after}"
    );

    // Verify existing same-task linked user park repair behavior is untouched:
    // linked user park flips to waiting_on: "agent" and clears decision_id on resolution/read.
    let shown_same = ok_json(&env, &aa, &["show", &same_task]);
    assert_eq!(
        shown_same["park"]["waiting_on"], "agent",
        "same-task linked user park should follow existing repair contract: {shown_same}"
    );
    assert!(
        shown_same["park"].get("decision_id").is_none(),
        "repaired same-task park should clear decision_id: {shown_same}"
    );
}

#[test]
fn round_trip_and_refusal_atomicity() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let cc = env.init("cc");

    let old_parked = add_task(&env, &aa, "Old park without awaited_decision");
    let watch_parked = add_task(&env, &aa, "New park with awaited_decision");
    let unrelated = add_task(&env, &aa, "Unrelated task");
    let owner = add_task(&env, &bb, "Foreign owner");
    open_question(&env, &bb, &owner, D1);

    ok_json(
        &env,
        &aa,
        &["park", &old_parked, "session pause", "--reason", "session"],
    );
    ok_json(
        &env,
        &aa,
        &[
            "park",
            &watch_parked,
            "watch owner:D1",
            "--reason",
            "dependency",
            "--on-decision",
            &format!("{owner}:{D1}"),
        ],
    );

    // Unrelated start/park/done saves in the same prefix store must preserve both parks intact.
    ok_json(&env, &aa, &["start", &unrelated]);
    ok_json(
        &env,
        &aa,
        &["park", &unrelated, "pause", "--reason", "session"],
    );
    ok_json(&env, &aa, &["done", &unrelated]);

    let s_old = ok_json(&env, &aa, &["show", &old_parked]);
    assert_eq!(s_old["park"]["reason"], "session");
    assert!(s_old["park"].get("awaited_decision").is_none());
    let s_watch = ok_json(&env, &aa, &["show", &watch_parked]);
    assert_eq!(s_watch["park"]["awaited_decision"]["task"], owner);
    assert_eq!(s_watch["park"]["awaited_decision"]["decision"], D1);

    // tasks move preserves awaited_decision on the moved task's destination store!
    let moved = ok_json(&env, &aa, &["move", &watch_parked, "--to", "cc"]);
    let moved_id = moved["id"].as_str().unwrap().to_string();
    let s_moved = ok_json(&env, &cc, &["show", &moved_id]);
    assert_eq!(
        s_moved["park"]["awaited_decision"]["task"], owner,
        "tasks move must preserve awaited_decision: {s_moved}"
    );
    assert_eq!(s_moved["park"]["awaited_decision"]["decision"], D1);

    // tasks rename on the parked project (cc -> cc2) re-prefixes the parked entry AND preserves awaited_decision.
    ok_json(&env, &cc, &["rename", "cc", "cc2"]);
    let moved_hex = moved_id.split_once('-').unwrap().1;
    let renamed_moved = format!("cc2-{moved_hex}");
    let s_renamed = ok_json(&env, &cc, &["show", &renamed_moved]);
    assert_eq!(
        s_renamed["park"]["awaited_decision"]["task"], owner,
        "{s_renamed}"
    );
    assert_eq!(
        s_renamed["park"]["awaited_decision"]["decision"], D1,
        "{s_renamed}"
    );
    let listed_cc2 = ok_json(&env, &cc, &["list", "--parked"]);
    let row_cc2 = find_parked_row(listed_cc2["tasks"].as_array().unwrap(), &renamed_moved);
    assert_eq!(row_cc2["wait"]["state"], "open", "{row_cc2}");
    assert_eq!(row_cc2["wait"]["decision"]["task"], owner, "{row_cc2}");
    assert_eq!(row_cc2["wait"]["decision"]["state"], "open", "{row_cc2}");

    // tasks migrate carries parks (including awaited_decision) cleanly into successor project dd.
    let dd = env.init("dd");
    let draft_path = env.home.path().join("migrate-cc2-to-dd.toml");
    ok_json(
        &env,
        &cc,
        &[
            "migrate",
            "--to",
            "dd",
            "--draft",
            &draft_path.display().to_string(),
        ],
    );
    let draft_raw = std::fs::read_to_string(&draft_path).unwrap();
    std::fs::write(
        &draft_path,
        draft_raw.replace("decision = \"\"", "decision = \"carry\""),
    )
    .unwrap();
    let migrated = ok_json(&env, &cc, &["migrate", &draft_path.display().to_string()]);
    let carried_id = migrated["carried"][0]["id"].as_str().unwrap().to_string();
    let s_migrated = ok_json(&env, &dd, &["show", &carried_id]);
    assert_eq!(
        s_migrated["park"]["awaited_decision"]["task"], owner,
        "tasks migrate must preserve awaited_decision: {s_migrated}"
    );
    assert_eq!(
        s_migrated["park"]["awaited_decision"]["decision"], D1,
        "{s_migrated}"
    );
}
