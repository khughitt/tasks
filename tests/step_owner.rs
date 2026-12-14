//! Step owner notes: `check` counts an effective `step owner: <id> <heading>` note on a
//! plan's linking task as coverage for that heading, and reports the declarations that
//! cannot do their job as `step_owner_invalid`.

mod common;
use common::{TestEnv, findings_of, id_of, write_doc};
use std::path::Path;

const PLAN: &str = "docs/plans/2026-12-14-p.md";
const T1: &str = "Task 1: one";
const T2: &str = "Task 2: two";

fn plan(dir: &Path, headings: &[&str]) {
    let body: String = headings.iter().map(|h| format!("### {h}\n\n")).collect();
    write_doc(dir, PLAN, &body);
}

fn add(env: &TestEnv, dir: &Path, args: &[&str]) -> String {
    let mut all = vec!["add", "X", "--tldr", "X"];
    all.extend_from_slice(args);
    id_of(env.json(dir, &all))
}

fn note(env: &TestEnv, dir: &Path, id: &str, text: &str) {
    env.json(dir, &["note", id, text]);
}

/// `kind` findings as "<id or file> <detail>", sorted.
fn found(check: &serde_json::Value, kind: &str) -> Vec<String> {
    let mut rows: Vec<String> = findings_of(check, "warnings", kind)
        .iter()
        .map(|w| {
            let at = w["id"].as_str().or(w["file"].as_str()).unwrap();
            format!("{at} {}", w["detail"].as_str().unwrap())
        })
        .collect();
    rows.sort();
    rows
}

fn unlinked(heading: &str, names: &str) -> String {
    format!("{PLAN} heading {heading:?} has no task{names}")
}

#[test]
fn a_declared_owner_anywhere_covers_its_heading_and_a_mentioned_id_does_not() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let far = add(&env, &fam, &[]);
    plan(
        &sci,
        &[T1, T2, &format!("Task 3: blocked on {far}"), "Task 4: four"],
    );
    let goal = add(&env, &sci, &["--plan", "p"]);
    let stepped = add(
        &env,
        &sci,
        &[
            "--plan",
            "p",
            "--step",
            "Task 4: four",
            "--complexity",
            "low",
        ],
    );
    let other = add(&env, &sci, &[]);
    let second = add(&env, &sci, &["--plan", "p"]);
    // a foreign owner, and a local task that already holds another step
    note(&env, &sci, &goal, &format!("step owner: {far} {T1}"));
    note(&env, &sci, &goal, &format!("step owner: {stepped} {T2}"));
    // a heading linked by a local step and also declared is covered once
    note(
        &env,
        &sci,
        &goal,
        &format!("step owner: {far} Task 4: four"),
    );
    // a declaration on a task that does not link the plan is ignored
    note(
        &env,
        &sci,
        &other,
        &format!("step owner: {far} Task 3: blocked on {far}"),
    );
    // a broken declaration on a heading another declaration covers is still reported
    note(&env, &sci, &second, "step owner: zz-000000 Task 4: four");

    let check = env.check(&sci);
    assert_eq!(
        found(&check, "unlinked_step"),
        [unlinked(&format!("Task 3: blocked on {far}"), "")],
        "{check}"
    );
    assert_eq!(
        found(&check, "step_owner_invalid"),
        [format!(
            "{second} step owner note names zz-000000 for \"Task 4: four\": project zz is not reachable here"
        )],
        "{check}"
    );
}

#[test]
fn each_unresolved_owner_names_its_cause_in_both_findings() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let gone = add(&env, &fam, &[]);
    let garbage = add(&env, &fam, &[]);
    let moving = add(&env, &sci, &[]);
    let moved_to = id_of(env.json(&sci, &["move", &moving, "--to", "fam"]));
    std::fs::remove_file(fam.join(format!("tasks/{gone}.md"))).unwrap();
    std::fs::write(fam.join(format!("tasks/{garbage}.md")), "garbage").unwrap();
    plan(&sci, &[T1, T2, "Task 3: three", "Task 4: four"]);
    let a = add(&env, &sci, &["--plan", "p"]);
    let b = add(&env, &sci, &["--plan", "p"]);
    note(&env, &sci, &a, &format!("step owner: zz-000000 {T1}"));
    note(&env, &sci, &a, &format!("step owner: {gone} {T2}"));
    note(
        &env,
        &sci,
        &a,
        &format!("step owner: {moving} Task 3: three"),
    );
    note(
        &env,
        &sci,
        &a,
        &format!("step owner: {garbage} Task 4: four"),
    );
    // a second linker's broken declaration for the same heading follows in task order
    note(&env, &sci, &b, &format!("step owner: zz-111111 {T1}"));

    let check = env.check(&sci);
    let t1_names = if a < b {
        " (names zz-000000: project zz is not reachable here; zz-111111: project zz is not reachable here)"
    } else {
        " (names zz-111111: project zz is not reachable here; zz-000000: project zz is not reachable here)"
    };
    let unlinked_rows = found(&check, "unlinked_step");
    assert_eq!(unlinked_rows.len(), 4, "{check}");
    assert!(unlinked_rows.contains(&unlinked(T1, t1_names)), "{check}");
    assert!(
        unlinked_rows.contains(&unlinked(T2, &format!(" (names {gone}: no such task)"))),
        "{check}"
    );
    assert!(
        unlinked_rows.contains(&unlinked(
            "Task 3: three",
            &format!(" (names {moving}: moved to {moved_to})")
        )),
        "{check}"
    );
    assert!(
        unlinked_rows.iter().any(|row| row.starts_with(&unlinked(
            "Task 4: four",
            &format!(" (names {garbage}: lookup failed: ")
        ))),
        "{check}"
    );
    let invalid = found(&check, "step_owner_invalid");
    assert_eq!(invalid.len(), 5, "{check}");
    assert!(
        invalid.contains(&format!(
            "{a} step owner note names zz-000000 for {T1:?}: project zz is not reachable here"
        )),
        "{check}"
    );
    assert!(
        invalid.contains(&format!(
            "{a} step owner note names {gone} for {T2:?}: no such task"
        )),
        "{check}"
    );
}

#[test]
fn the_latest_declaration_on_a_task_is_the_effective_one() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    plan(&sci, &[T1, T2]);
    let owner = add(&env, &sci, &[]);
    let a = add(&env, &sci, &["--plan", "p"]);
    let b = add(&env, &sci, &["--plan", "p"]);
    // a broken declaration corrected by a later one on the same task
    note(&env, &sci, &a, &format!("step owner: sci-000000 {T1}"));
    note(&env, &sci, &a, &format!("step owner: {owner} {T1}"));
    // a mistyped heading retracted; the retraction is not itself stale
    note(&env, &sci, &a, &format!("step owner: {owner} Task 2: tow"));
    note(&env, &sci, &a, "step owner: none Task 2: tow");
    // a retraction on one task leaves another task's declaration standing
    note(&env, &sci, &b, &format!("step owner: {owner} {T2}"));
    note(&env, &sci, &a, &format!("step owner: none {T2}"));

    let check = env.check(&sci);
    assert_eq!(
        found(&check, "unlinked_step"),
        Vec::<String>::new(),
        "{check}"
    );
    assert_eq!(
        found(&check, "step_owner_invalid"),
        Vec::<String>::new(),
        "{check}"
    );

    // retracting the only owner uncovers the heading; a stale heading is reported
    note(&env, &sci, &b, &format!("step owner: none {T2}"));
    note(&env, &sci, &b, &format!("step owner: {owner} Task 9: nine"));
    let check = env.check(&sci);
    assert_eq!(
        found(&check, "unlinked_step"),
        [unlinked(T2, "")],
        "{check}"
    );
    assert_eq!(
        found(&check, "step_owner_invalid"),
        [format!(
            "{b} step owner note names \"Task 9: nine\", which is not a step heading of {PLAN}"
        )],
        "{check}"
    );
}

#[test]
fn a_malformed_declaration_is_refused_on_write_and_reported_when_hand_edited() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = add(&env, &sci, &[]);
    for bad in [
        "step owner:sci-123456 Task 1: x",
        "step owner: sci-12345 Task 1: x",
        "step owner: sci-123456",
    ] {
        assert_eq!(env.fail(&sci, &["note", &id, bad]), "validation", "{bad}");
        let out = env
            .cmd(&sci)
            .args(["note", &id, "--stdin"])
            .write_stdin(format!("{bad}\n"))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{bad}: {out:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "validation", "{bad}: {error}");
    }
    let path = sci.join(format!("tasks/{id}.md"));
    let raw = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("{raw}- 2026-12-14T00:00:00Z (main): step owner: sci-12345 Task 1: x\n"),
    )
    .unwrap();
    let check = env.check(&sci);
    let invalid = found(&check, "step_owner_invalid");
    assert_eq!(invalid.len(), 1, "{check}");
    assert!(
        invalid[0].starts_with(&format!(
            "{id} malformed step owner note \"step owner: sci-12345 Task 1: x\": "
        )),
        "{check}"
    );
}

#[test]
fn a_plan_whose_coverage_is_not_audited_judges_no_declaration() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    plan(&sci, &[T1]);
    let goal = add(&env, &sci, &["--plan", "p"]);
    note(&env, &sci, &goal, &format!("step owner: zz-000000 {T1}"));
    note(&env, &sci, &goal, "step owner: sci-000000 Task 9: nine");
    env.json(&sci, &["done", &goal]);
    let check = env.check(&sci);
    assert_eq!(
        found(&check, "unlinked_step"),
        Vec::<String>::new(),
        "{check}"
    );
    assert_eq!(
        found(&check, "step_owner_invalid"),
        Vec::<String>::new(),
        "{check}"
    );
}
