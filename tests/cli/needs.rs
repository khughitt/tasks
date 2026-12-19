//! End-to-end CLI tests for `needs` vocabularies, `--without`, and exclusive holds.

use crate::cli_env::{declare_needs, error_as, hold_vocab, json_as};
use crate::common;
use crate::common::{
    REAP, TestEnv, as_agent, editor_script, err_detail, err_kind, id_of, reap, shim_env,
    wait_bounded, warnings_of, write_claim,
};
use std::fs::File;
use std::time::{Duration, Instant};

/// Writes `needs: [<list>]` into a record by hand, ahead of `created`. Fixture-only: it
/// reaches records the flags never write, such as an undeclared or since-removed need.
fn seed_needs(dir: &std::path::Path, id: &str, list: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\ncreated: "), "{text}");
    std::fs::write(
        &path,
        text.replacen("\ncreated: ", &format!("\nneeds: [{list}]\ncreated: "), 1),
    )
    .unwrap();
}

#[test]
fn needs_record_reaches_show_ready_and_parked_rows_and_stays_sparse() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let plain = id_of(env.json(&sci, &["add", "Plain"]));
    let needy = id_of(env.json(&sci, &["add", "Needy"]));
    seed_needs(&sci, &needy, "quiet, owner");

    let show = env.json(&sci, &["show", &needy]);
    assert_eq!(show["task"]["needs"], serde_json::json!(["quiet", "owner"]));
    assert!(
        env.json(&sci, &["show", &plain])["task"]
            .get("needs")
            .is_none(),
        "sparse on Task"
    );

    let ready = env.json(&sci, &["ready"]);
    let row = |id: &str| {
        ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(
        row(needy.as_str())["needs"],
        serde_json::json!(["quiet", "owner"])
    );
    assert!(
        row(plain.as_str()).get("needs").is_none(),
        "sparse on TaskSummary"
    );

    // An unrelated edit keeps the list and writes it in its place: with no size,
    // complexity, process, or parallel set, directly after priority.
    env.json(&sci, &["edit", &needy, "-p", "1"]);
    let raw = env.read(&sci, &format!("tasks/{needy}.md"));
    assert!(
        raw.contains("\npriority: 1\nneeds: [quiet, owner]\ncreated: "),
        "{raw}"
    );

    env.json(&sci, &["park", &needy, "Resume the capture"]);
    let parked = env.json(&sci, &["list", "--parked"]);
    assert_eq!(
        parked["tasks"][0]["needs"],
        serde_json::json!(["quiet", "owner"]),
        "{parked}"
    );
}

#[test]
fn needs_check_errors_on_an_undeclared_need_on_every_record() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let declared = id_of(env.json(&sci, &["add", "Declared"]));
    let stale = id_of(env.json(&sci, &["add", "Stale"]));
    let closed = id_of(env.json(&sci, &["add", "Closed"]));
    env.json(&sci, &["done", &closed, "landed"]);
    seed_needs(&sci, &declared, "quiet");
    seed_needs(&sci, &stale, "quiet, gpu");
    seed_needs(&sci, &closed, "gpu");

    // Reads stay lenient: the record lists with its undeclared need.
    let listed = env.json(&sci, &["list"]);
    let row = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == stale.as_str())
        .unwrap();
    assert_eq!(row["needs"], serde_json::json!(["quiet", "gpu"]));

    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let mut errors: Vec<(String, String)> = report["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["kind"].as_str().unwrap().to_string(),
                f["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    errors.sort();
    let mut expected = vec![
        ("unknown_need".to_string(), stale.clone()),
        ("unknown_need".to_string(), closed.clone()),
    ];
    expected.sort();
    assert_eq!(errors, expected, "{report}");
    assert!(
        report["errors"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["detail"].as_str().unwrap().contains("\"gpu\"")),
        "{report}"
    );
}

#[test]
fn needs_flags_set_append_remove_and_clear() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(
        &sci,
        &[
            ("quiet", "an idle host", true),
            ("owner", "the owner judges an image", false),
            ("gpu", "the GPU", true),
        ],
    );
    let id = id_of(env.json(
        &sci,
        &[
            "add", "Capture", "--need", "quiet", "--need", "owner", "--need", "quiet",
        ],
    ));
    let needs = |env: &TestEnv| env.json(&sci, &["show", &id])["task"]["needs"].clone();
    assert_eq!(
        needs(&env),
        serde_json::json!(["quiet", "owner"]),
        "repeats are no-ops"
    );
    assert!(
        env.read(&sci, &format!("tasks/{id}.md"))
            .contains("\nneeds: [quiet, owner]\n")
    );

    env.json(&sci, &["edit", &id, "--need", "gpu"]);
    assert_eq!(
        needs(&env),
        serde_json::json!(["quiet", "owner", "gpu"]),
        "--need appends"
    );

    env.json(&sci, &["edit", &id, "--rm-need", "owner"]);
    assert_eq!(needs(&env), serde_json::json!(["quiet", "gpu"]));
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--rm-need", "owner"]),
        "validation"
    );

    env.json(&sci, &["edit", &id, "--no-needs", "--need", "owner"]);
    assert_eq!(
        needs(&env),
        serde_json::json!(["owner"]),
        "--no-needs --need replaces"
    );

    env.json(&sci, &["edit", &id, "--no-needs"]);
    assert!(
        env.json(&sci, &["show", &id])["task"]
            .get("needs")
            .is_none()
    );
    assert!(
        !env.read(&sci, &format!("tasks/{id}.md")).contains("needs"),
        "the key is dropped, not written empty"
    );

    env.usage(&sci, &["edit", &id, "--rm-need", "quiet", "--no-needs"]);
}

#[test]
fn needs_flags_refuse_an_undeclared_or_malformed_name() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let _fam = env.init("fam");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);

    assert_eq!(
        env.fail(&sci, &["add", "Typo", "--need", "gpu"]),
        "unknown_need"
    );
    assert_eq!(
        env.fail(&sci, &["add", "Upper", "--need", "Quiet"]),
        "validation"
    );
    // Validated against the target project: fam declares nothing.
    assert_eq!(
        env.fail(
            &sci,
            &["add", "Elsewhere", "--project", "fam", "--need", "quiet"]
        ),
        "unknown_need"
    );
    assert!(
        env.json(&sci, &["list", "--all-projects"])["tasks"]
            .as_array()
            .unwrap()
            .is_empty(),
        "nothing was written"
    );

    let id = id_of(env.json(&sci, &["add", "Capture"]));
    let before = env.read(&sci, &format!("tasks/{id}.md"));
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--need", "gpu"]),
        "unknown_need"
    );
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), before);

    // An editor save may add only declared names.
    let undeclared = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\nneeds: [gpu]/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &undeclared)
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "unknown_need");
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), before);
    let declared = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\nneeds: [quiet]/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &declared)
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["needs"],
        serde_json::json!(["quiet"])
    );
}

#[test]
fn needs_flags_a_need_dropped_from_the_vocabulary_still_lists_but_fails_check() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let id = id_of(env.json(&sci, &["add", "Capture", "--need", "quiet"]));
    std::fs::write(
        sci.join("tasks/.config.toml"),
        "prefix = \"sci\"\nstage = \"experimental\"\n",
    )
    .unwrap();

    let listed = env.json(&sci, &["list"]);
    assert_eq!(listed["tasks"][0]["needs"], serde_json::json!(["quiet"]));
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["errors"][0]["kind"], "unknown_need", "{report}");

    // Edits that add nothing are not held to the vocabulary, and the stale name can go.
    env.json(&sci, &["edit", &id, "-p", "1"]);
    env.json(&sci, &["edit", &id, "--rm-need", "quiet"]);
    let report = env.check(&sci);
    assert!(report["errors"].as_array().unwrap().is_empty(), "{report}");
}

#[test]
fn needs_status_flags_conflict_with_every_needs_flag_on_edit() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let id = id_of(env.json(&sci, &["add", "Capture", "--need", "quiet"]));
    let path = format!("tasks/{id}.md");
    let before = env.read(&sci, &path);
    let needs_flags: [&[&str]; 3] = [
        &["--need", "quiet"],
        &["--rm-need", "quiet"],
        &["--no-needs"],
    ];
    for needs in needs_flags {
        let mut args = vec!["edit", id.as_str(), "--status", "doing"];
        args.extend_from_slice(needs);
        let err = env.usage(&sci, &args);
        assert!(err.contains("--status"), "{needs:?}: {err}");
        assert_eq!(env.read(&sci, &path), before, "{needs:?} wrote nothing");
    }
    // Separately, each lands.
    env.json(&sci, &["edit", &id, "--status", "blocked"]);
    env.json(&sci, &["edit", &id, "--no-needs"]);
    let task = env.json(&sci, &["show", &id])["task"].clone();
    assert_eq!(task["status"], "blocked");
    assert!(task.get("needs").is_none());
}

#[test]
fn needs_status_editor_save_cannot_change_status_and_needs_together() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let id = id_of(env.json(&sci, &["add", "Capture", "--status", "idea"]));
    let path = format!("tasks/{id}.md");
    let before = env.read(&sci, &path);

    let both = editor_script(
        &sci,
        "sed -i -e 's/^status: idea$/status: todo/' -e 's/^priority: 2$/priority: 2\\nneeds: [quiet]/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &both)
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "validation");
    assert!(
        err_detail(&out).contains(
            "a save that changes the status cannot also change needs; change the status first, then the needs"
        ),
        "{}",
        err_detail(&out)
    );
    assert_eq!(env.read(&sci, &path), before, "the record is unchanged");

    let status = editor_script(&sci, "sed -i 's/^status: idea$/status: todo/' \"$1\"");
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &status)
        .assert()
        .success();
    let needs = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\nneeds: [quiet]/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &needs)
        .assert()
        .success();
    let task = env.json(&sci, &["show", &id])["task"].clone();
    assert_eq!(task["status"], "todo");
    assert_eq!(task["needs"], serde_json::json!(["quiet"]));
}

/// The `id` of every row of a `{tasks: [...]}` payload, in payload order.
fn task_ids(v: &serde_json::Value) -> Vec<String> {
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn needs_filter_list_ready_and_parked_select_all_of() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(
        &sci,
        &[
            ("quiet", "an idle host", true),
            ("owner", "the owner judges", false),
        ],
    );
    let quiet = id_of(env.json(&sci, &["add", "Quiet", "--need", "quiet"]));
    let both = id_of(env.json(&sci, &["add", "Both", "--need", "quiet", "--need", "owner"]));
    env.json(&sci, &["add", "Plain"]);
    let sorted = |v: serde_json::Value| {
        let mut ids = task_ids(&v);
        ids.sort();
        ids
    };
    let mut either = vec![quiet.clone(), both.clone()];
    either.sort();
    assert_eq!(sorted(env.json(&sci, &["list", "--need", "quiet"])), either);
    assert_eq!(
        sorted(env.json(&sci, &["ready", "--need", "quiet"])),
        either
    );
    assert_eq!(
        sorted(env.json(&sci, &["list", "--need", "quiet", "--need", "owner"])),
        std::slice::from_ref(&both),
        "repeats narrow, like --tag"
    );
    assert_eq!(
        sorted(env.json(&sci, &["ready", "--need", "quiet", "--need", "owner"])),
        std::slice::from_ref(&both)
    );
    env.json(&sci, &["park", &quiet, "Rerun"]);
    env.json(&sci, &["park", &both, "Judge"]);
    assert_eq!(
        sorted(env.json(&sci, &["list", "--parked", "--need", "owner"])),
        std::slice::from_ref(&both)
    );
}

#[test]
fn needs_without_hides_needy_steps_from_ready_next_and_prime() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(
        &sci,
        &[
            ("quiet", "an idle host", true),
            ("owner", "the owner judges", false),
        ],
    );
    let quiet = id_of(env.json(&sci, &["add", "Capture", "-p", "0", "--need", "quiet"]));
    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));

    assert_eq!(
        task_ids(&env.json(&sci, &["ready"])),
        [quiet.clone(), plain.clone()]
    );
    let v = env.json(&sci, &["ready", "--without", "quiet"]);
    assert_eq!(task_ids(&v), [plain.as_str()]);
    assert!(
        warnings_of(&v).contains(&"without quiet: 1 task(s) hidden".to_string()),
        "{v}"
    );
    assert_eq!(
        env.json(&sci, &["next"])["next"]["task"]["id"],
        quiet.as_str()
    );
    assert_eq!(
        env.json(&sci, &["next", "--without", "quiet"])["next"]["task"]["id"],
        plain.as_str()
    );
    let prime = env.json(&sci, &["prime", "--without", "quiet"]);
    let ready: Vec<&str> = prime["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ready, [plain.as_str()], "{prime}");

    // A parked candidate goes through the same gate: next takes it first until hidden.
    let parked = id_of(env.json(&sci, &["add", "Recapture", "-p", "3", "--need", "quiet"]));
    env.json(&sci, &["park", &parked, "Rerun the capture"]);
    assert_eq!(
        env.json(&sci, &["next"])["next"]["task"]["id"],
        parked.as_str()
    );
    assert_eq!(
        env.json(&sci, &["next", "--without", "quiet"])["next"]["task"]["id"],
        plain.as_str()
    );
    // Withholding a need nothing ready uses hides nothing, and says nothing.
    let v = env.json(&sci, &["ready", "--without", "owner"]);
    assert_eq!(task_ids(&v).len(), 3);
    assert!(
        !warnings_of(&v).iter().any(|w| w.starts_with("without ")),
        "{v}"
    );
}

#[test]
fn needs_without_refuses_a_name_no_project_in_scope_declares() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    env.json(&sci, &["add", "Capture", "--need", "quiet"]);
    let fam_task = id_of(env.json(&fam, &["add", "Fam work"]));

    for command in ["ready", "next", "prime"] {
        assert_eq!(
            env.fail(&fam, &[command, "--without", "quiet"]),
            "unknown_need",
            "{command}: fam declares no needs"
        );
        assert_eq!(
            env.fail(&sci, &[command, "--without", "gpu"]),
            "unknown_need",
            "{command}: a typo"
        );
        assert_eq!(
            env.fail(&sci, &[command, "--project", "fam", "--without", "quiet"]),
            "unknown_need",
            "{command}: the scope, not the cwd, supplies the vocabulary"
        );
    }
    // Under --all-projects one declaring project is enough; only its task is hidden.
    let v = env.json(&fam, &["ready", "--all-projects", "--without", "quiet"]);
    assert_eq!(task_ids(&v), [fam_task.as_str()]);
    assert_eq!(
        env.json(&fam, &["next", "--all-projects", "--without", "quiet"])["next"]["task"]["id"],
        fam_task.as_str()
    );
    env.json(&fam, &["prime", "--all-projects", "--without", "quiet"]);
}

#[test]
fn needs_without_variable_is_lenient_trimmed_and_joins_the_flag() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    declare_needs(
        &sci,
        &[
            ("quiet", "an idle host", true),
            ("owner", "the owner judges", false),
        ],
    );
    let quiet = id_of(env.json(&sci, &["add", "Capture", "--need", "quiet"]));
    let owner = id_of(env.json(&sci, &["add", "Review", "--need", "owner"]));
    let plain = id_of(env.json(&sci, &["add", "Plain"]));
    let fam_task = id_of(env.json(&fam, &["add", "Fam work"]));
    let with_env = |dir: &std::path::Path, value: &str, args: &[&str]| -> serde_json::Value {
        let out = env
            .cmd(dir)
            .env("TASKS_WITHOUT", value)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let sorted = |v: serde_json::Value| {
        let mut ids = task_ids(&v);
        ids.sort();
        ids
    };

    let mut expected = vec![owner.clone(), plain.clone()];
    expected.sort();
    assert_eq!(sorted(with_env(&sci, ",quiet, ", &["ready"])), expected);
    let prime = with_env(&sci, "quiet", &["prime"]);
    assert!(
        !prime["ready"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == quiet.as_str()),
        "{prime}"
    );
    assert_eq!(
        sorted(with_env(&sci, "", &["ready"])).len(),
        3,
        "empty hides nothing"
    );

    // A project that never declares the name: nothing hidden, no error, on every view.
    assert_eq!(
        sorted(with_env(&fam, "quiet", &["ready"])),
        [fam_task.as_str()]
    );
    assert_eq!(
        with_env(&fam, "quiet", &["next"])["next"]["task"]["id"],
        fam_task.as_str()
    );
    with_env(&fam, "quiet", &["prime"]);

    // The union: the variable withholds owner, the flag adds quiet.
    assert_eq!(
        sorted(with_env(&sci, "owner", &["ready", "--without", "quiet"])),
        [plain.as_str()]
    );
    // The flag stays strict under the variable.
    let out = env
        .cmd(&sci)
        .env("TASKS_WITHOUT", "quiet")
        .args(["ready", "--without", "gpu"])
        .output()
        .unwrap();
    assert_eq!(err_kind(&out), "unknown_need");
}

#[test]
fn needs_without_hides_only_where_the_owning_project_declares_the_name() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let capture = id_of(env.json(&sci, &["add", "Capture", "-p", "0", "--need", "quiet"]));
    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));
    // fam declares no needs, yet its record still names quiet (say, from a vocabulary
    // since dropped). The union of the scope's vocabularies declares quiet; fam's does not.
    let stale = id_of(env.json(&fam, &["add", "Stale", "-p", "1"]));
    seed_needs(&fam, &stale, "quiet");
    let run = |variable: Option<&str>, args: &[&str]| -> serde_json::Value {
        let mut cmd = env.cmd(&fam);
        if let Some(value) = variable {
            cmd.env("TASKS_WITHOUT", value);
        }
        let out = cmd.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };

    // In fam alone the variable hides nothing, on every view.
    assert_eq!(task_ids(&run(Some("quiet"), &["ready"])), [stale.as_str()]);
    assert_eq!(
        run(Some("quiet"), &["next"])["next"]["task"]["id"],
        stale.as_str()
    );
    let prime = run(Some("quiet"), &["prime"]);
    assert!(
        prime["ready"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == stale.as_str()),
        "{prime}"
    );

    // Across both projects the variable and the flag each hide sci's capture, and only it.
    assert_eq!(
        run(None, &["next", "--all-projects"])["next"]["task"]["id"],
        capture.as_str()
    );
    let mut expected = vec![plain.clone(), stale.clone()];
    expected.sort();
    for (source, variable, args) in [
        ("variable", Some("quiet"), &["--all-projects"][..]),
        ("flag", None, &["--all-projects", "--without", "quiet"][..]),
    ] {
        let v = run(variable, &[&["ready"][..], args].concat());
        let mut ids = task_ids(&v);
        ids.sort();
        assert_eq!(ids, expected, "{source}: {v}");
        assert!(
            warnings_of(&v).contains(&"without quiet: 1 task(s) hidden".to_string()),
            "{source}: {v}"
        );
        assert_eq!(
            run(variable, &[&["next"][..], args].concat())["next"]["task"]["id"],
            stale.as_str(),
            "{source}"
        );
        let prime = run(variable, &[&["prime"][..], args].concat());
        let ready: Vec<&str> = prime["ready"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert!(!ready.contains(&capture.as_str()), "{source}: {prime}");
        assert!(ready.contains(&stale.as_str()), "{source}: {prime}");
    }
}

/// The `holds` of the claim `show` reports on `id`: null when there is no claim or it
/// holds nothing (the key is sparse).
fn holds_of(env: &TestEnv, dir: &std::path::Path, id: &str) -> serde_json::Value {
    env.json(dir, &["show", id])["claim"]["holds"].clone()
}

/// A claim written straight into `prefix`'s store, holding `holds`.
fn write_hold(env: &TestEnv, prefix: &str, id: &str, session: &str, live: bool, holds: &[&str]) {
    write_claim(env, prefix, id, session, live);
    let path = env.claim_store(prefix);
    let mut text = std::fs::read_to_string(&path).unwrap();
    let list = holds
        .iter()
        .map(|need| format!("{need:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    // `write_claim` ends inside the claim's table, so this key lands in that entry.
    text.push_str(&format!("holds = [{list}]\n"));
    std::fs::write(&path, text).unwrap();
}

// ---- Exclusive holds (docs/user-guide.md) ----

#[test]
fn every_acquire_path_records_the_tasks_exclusive_needs_as_holds() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let started = id_of(env.json(
        &sci,
        &[
            "add", "Capture", "-p", "2", "--need", "quiet", "--need", "owner",
        ],
    ));
    let flagged = id_of(env.json(&sci, &["add", "Flagged", "-p", "2", "--need", "quiet"]));
    let edited = id_of(env.json(&sci, &["add", "Edited", "-p", "2", "--need", "quiet"]));
    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2", "--need", "owner"]));

    json_as(&env, &sci, "agent-a", &["start", &started]);
    json_as(
        &env,
        &sci,
        "agent-a",
        &["edit", &flagged, "--status", "doing"],
    );
    let editor = editor_script(&sci, "sed -i 's/status: todo/status: doing/' \"$1\"");
    let out = as_agent(&env, &sci, "agent-a")
        .env("EDITOR", editor)
        .args(["edit", &edited, "--editor"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    json_as(&env, &sci, "agent-a", &["start", &plain]);

    for id in [&started, &flagged, &edited] {
        assert_eq!(
            holds_of(&env, &sci, id),
            serde_json::json!(["quiet"]),
            "{id}"
        );
    }
    // A non-exclusive need is no hold, and an empty `holds` is absent everywhere.
    assert!(holds_of(&env, &sci, &plain).is_null());
    let store = std::fs::read_to_string(env.claim_store("sci")).unwrap();
    assert_eq!(store.matches("holds = [\"quiet\"]").count(), 3, "{store}");
}

#[test]
fn every_acquire_path_refuses_a_need_another_session_holds() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let holding = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let started = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    let flagged = id_of(env.json(&sci, &["add", "Sweep", "-p", "2", "--need", "quiet"]));
    let edited = id_of(env.json(&sci, &["add", "Trace", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &holding]);
    let records: Vec<(String, String)> = [&started, &flagged, &edited]
        .iter()
        .map(|id| (id.to_string(), env.read(&sci, &format!("tasks/{id}.md"))))
        .collect();

    let error = error_as(&env, &sci, "agent-b", &["start", &started]);
    assert_eq!(error["error"]["kind"], "need_held", "{error}");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains(&format!("held by {holding} (agent-a)")),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("tasks start {started} --force --reason")),
        "{detail}"
    );

    let error = error_as(
        &env,
        &sci,
        "agent-b",
        &["edit", &flagged, "--status", "doing"],
    );
    assert_eq!(error["error"]["kind"], "need_held", "{error}");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(&format!("tasks start {flagged} --force --reason")),
        "{error}"
    );

    let editor = editor_script(&sci, "sed -i 's/status: todo/status: doing/' \"$1\"");
    let out = as_agent(&env, &sci, "agent-b")
        .env("EDITOR", editor)
        .args(["edit", &edited, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_kind(&out), "need_held");
    assert!(err_detail(&out).contains(&format!("tasks start {edited} --force --reason")));

    for (id, before) in &records {
        assert_eq!(&env.read(&sci, &format!("tasks/{id}.md")), before, "{id}");
        assert!(env.json(&sci, &["show", id])["claim"].is_null(), "{id}");
    }
}

#[test]
fn a_holding_session_takes_more_and_a_takeover_of_the_held_task_is_not_held_back() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &first]);

    // A claim on the target itself never holds it back: --force alone takes it over.
    json_as(&env, &sci, "agent-b", &["start", &first, "--force"]);
    let shown = env.json(&sci, &["show", &first]);
    assert_eq!(shown["claim"]["session"], "agent-b");
    assert_eq!(shown["claim"]["holds"], serde_json::json!(["quiet"]));

    // The session that now holds quiet may start more work that needs it.
    json_as(&env, &sci, "agent-b", &["start", &second]);
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
}

#[test]
fn a_park_releases_the_hold() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &first]);
    assert_eq!(
        error_as(&env, &sci, "agent-b", &["start", &second])["error"]["kind"],
        "need_held"
    );
    json_as(
        &env,
        &sci,
        "agent-a",
        &["park", &first, "wait for the idle host"],
    );
    json_as(&env, &sci, "agent-b", &["start", &second]);
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
}

#[test]
fn a_claim_without_a_pid_holds_until_its_ttl() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    // TASKS_SESSION without TASKS_SESSION_PID: the claim lives by its TTL alone.
    env.cmd(&sci)
        .env("TASKS_SESSION", "ttl-agent")
        .args(["start", &first])
        .assert()
        .success();
    assert!(env.json(&sci, &["show", &first])["claim"]["pid"].is_null());
    assert_eq!(
        error_as(&env, &sci, "agent-b", &["start", &second])["error"]["kind"],
        "need_held"
    );

    // Past the TTL the claim is stale, and a stale claim holds nothing.
    let store = env.claim_store("sci");
    let aged: String = std::fs::read_to_string(&store)
        .unwrap()
        .lines()
        .map(|line| {
            if line.starts_with("seen = ") {
                "seen = \"2026-01-01T00:00:00Z\"\n".to_string()
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    std::fs::write(&store, aged).unwrap();
    json_as(&env, &sci, "agent-b", &["start", &second]);
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
}

/// These pass before the gate exists; they keep it from over-reaching.
#[test]
fn claims_that_cannot_hold_do_not_hold_back_an_acquire() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let dead = id_of(env.json(&sci, &["add", "Dead", "-p", "2", "--need", "quiet"]));
    let older = id_of(env.json(&sci, &["add", "Older", "-p", "2", "--need", "quiet"]));
    let targets: Vec<String> = (0..3)
        .map(|n| {
            id_of(env.json(
                &sci,
                &["add", &format!("T{n}"), "-p", "2", "--need", "quiet"],
            ))
        })
        .collect();

    // A dead claim holds nothing.
    write_hold(&env, "sci", &dead, "ghost", false, &["quiet"]);
    json_as(&env, &sci, "agent-b", &["start", &targets[0]]);
    // A live entry written before holds existed holds nothing.
    write_claim(&env, "sci", &older, "agent-old", true);
    json_as(&env, &sci, "agent-b", &["start", &targets[1]]);
    // A store left behind by an unregistered prefix is never read.
    write_hold(&env, "old", "old-a00001", "ghost", true, &["quiet"]);
    json_as(&env, &sci, "agent-b", &["start", &targets[2]]);
    for id in &targets {
        assert_eq!(
            holds_of(&env, &sci, id),
            serde_json::json!(["quiet"]),
            "{id}"
        );
    }
}

#[test]
fn a_forced_start_past_a_held_need_needs_a_reason_and_notes_both_tasks() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &first]);
    let path = format!("tasks/{second}.md");
    let before = env.read(&sci, &path);

    // --force without --reason is refused when the task is held back.
    let error = error_as(&env, &sci, "agent-b", &["start", &second, "--force"]);
    assert_eq!(error["error"]["kind"], "validation", "{error}");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("requires --reason"),
        "{error}"
    );
    assert_eq!(env.read(&sci, &path), before);
    assert!(env.json(&sci, &["show", &second])["claim"].is_null());

    let out = json_as(
        &env,
        &sci,
        "agent-b",
        &["start", &second, "--force", "--reason", "capture window"],
    );
    assert!(
        !warnings_of(&out)
            .iter()
            .any(|w| w.contains("--reason was unused")),
        "{out}"
    );
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
    let target = env.read(&sci, &path);
    assert!(
        target.contains(&format!(
            "need override: acquired while quiet held by {first} (agent-a): capture window"
        )),
        "{target}"
    );
    let holder = env.read(&sci, &format!("tasks/{first}.md"));
    assert!(
        holder.contains(&format!(
            "need override: {second} acquired quiet by agent-b while this task held it: \
             capture window"
        )),
        "{holder}"
    );
}

#[test]
fn a_need_override_notes_a_holder_only_in_the_same_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    hold_vocab(&sci);
    hold_vocab(&fam);
    let holding = id_of(env.json(&fam, &["add", "Fam capture", "-p", "2", "--need", "quiet"]));
    let target = id_of(env.json(&sci, &["add", "Sci capture", "-p", "2", "--need", "quiet"]));
    json_as(&env, &fam, "agent-a", &["start", &holding]);
    let holder_path = format!("tasks/{holding}.md");
    let holder_before = env.read(&fam, &holder_path);

    assert_eq!(
        error_as(&env, &sci, "agent-b", &["start", &target])["error"]["kind"],
        "need_held"
    );
    json_as(
        &env,
        &sci,
        "agent-b",
        &["start", &target, "--force", "--reason", "owner asked"],
    );
    assert!(
        env.read(&sci, &format!("tasks/{target}.md"))
            .contains(&format!(
                "need override: acquired while quiet held by {holding} (agent-a): owner asked"
            ))
    );
    // A cross-project write would need fam's lock, so fam's record is untouched.
    assert_eq!(env.read(&fam, &holder_path), holder_before);
}

#[test]
fn a_refused_status_and_needs_change_leaves_the_record_and_start_resolves_the_hold() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &first]);
    let path = format!("tasks/{second}.md");
    let before = env.read(&sci, &path);

    env.usage(
        &sci,
        &["edit", &second, "--status", "doing", "--need", "owner"],
    );
    assert_eq!(env.read(&sci, &path), before);

    let editor = editor_script(
        &sci,
        "sed -i -e 's/status: todo/status: doing/' \
         -e 's/^needs: \\[quiet\\]/needs: [owner, quiet]/' \"$1\"",
    );
    let out = as_agent(&env, &sci, "agent-b")
        .env("EDITOR", editor)
        .args(["edit", &second, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        err_detail(&out).contains("cannot also change needs"),
        "{out:?}"
    );
    assert_eq!(env.read(&sci, &path), before);

    // The recorded needs are what the recovery acquires.
    assert_eq!(
        error_as(&env, &sci, "agent-b", &["start", &second])["error"]["kind"],
        "need_held"
    );
    json_as(
        &env,
        &sci,
        "agent-b",
        &["start", &second, "--force", "--reason", "capture window"],
    );
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
}

#[test]
fn a_restart_of_an_own_live_claim_is_not_held_back_by_an_override_holder() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let first = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &first]);
    json_as(
        &env,
        &sci,
        "agent-b",
        &["start", &second, "--force", "--reason", "capture window"],
    );

    // Both sessions now hold quiet. A re-start continues the caller's own claim and
    // acquires nothing new, so neither is held back by the other's hold.
    json_as(&env, &sci, "agent-b", &["start", &second]);
    json_as(&env, &sci, "agent-a", &["start", &first]);
    assert_eq!(holds_of(&env, &sci, &second), serde_json::json!(["quiet"]));
    assert_eq!(holds_of(&env, &sci, &first), serde_json::json!(["quiet"]));
    // Only the forced start's pair of notes: one on each task.
    for id in [&second, &first] {
        let record = env.read(&sci, &format!("tasks/{id}.md"));
        assert_eq!(
            record.matches("need override:").count(),
            1,
            "a continuation records no new override: {record}"
        );
    }
}

#[test]
fn needs_changes_under_another_sessions_live_claim_are_refused_and_other_edits_are_not() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let id = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "owner"]));
    json_as(&env, &sci, "agent-b", &["start", &id]);
    let path = format!("tasks/{id}.md");
    let before = env.read(&sci, &path);

    for args in [
        vec!["edit", id.as_str(), "--need", "quiet"],
        vec!["edit", id.as_str(), "--rm-need", "owner"],
        vec!["edit", id.as_str(), "--no-needs"],
    ] {
        assert_eq!(
            error_as(&env, &sci, "agent-a", &args)["error"]["kind"],
            "claimed",
            "{args:?}"
        );
    }
    let editor = editor_script(
        &sci,
        "sed -i 's/^needs: \\[owner\\]/needs: [owner, quiet]/' \"$1\"",
    );
    let out = as_agent(&env, &sci, "agent-a")
        .env("EDITOR", editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_kind(&out), "claimed");
    assert_eq!(env.read(&sci, &path), before);

    // A field edit that leaves needs alone keeps today's behaviour: no claim check.
    json_as(
        &env,
        &sci,
        "agent-a",
        &["edit", &id, "-p", "1", "--tag", "capture"],
    );
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["priority"], 1);
    assert_eq!(shown["task"]["needs"], serde_json::json!(["owner"]));
    assert_eq!(shown["claim"]["session"], "agent-b");
}

#[test]
fn removing_a_need_under_ones_own_claim_drops_it_from_holds() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let mine = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let theirs = id_of(env.json(&sci, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &mine]);
    assert_eq!(
        error_as(&env, &sci, "agent-b", &["start", &theirs])["error"]["kind"],
        "need_held"
    );

    json_as(
        &env,
        &sci,
        "agent-a",
        &["edit", &mine, "--rm-need", "quiet"],
    );
    assert!(holds_of(&env, &sci, &mine).is_null());
    assert_eq!(
        env.json(&sci, &["show", &mine])["claim"]["session"],
        "agent-a"
    );
    json_as(&env, &sci, "agent-b", &["start", &theirs]);
}

#[test]
fn adding_an_exclusive_need_under_ones_own_claim_is_an_acquire() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let mine = id_of(env.json(&sci, &["add", "Mine", "-p", "2", "--need", "owner"]));
    let other = id_of(env.json(&sci, &["add", "Other", "-p", "2", "--need", "owner"]));
    let theirs = id_of(env.json(&sci, &["add", "Theirs", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &mine]);
    json_as(&env, &sci, "agent-a", &["start", &other]);
    json_as(&env, &sci, "agent-b", &["start", &theirs]);
    let path = format!("tasks/{mine}.md");
    let before = env.read(&sci, &path);

    let error = error_as(&env, &sci, "agent-a", &["edit", &mine, "--need", "quiet"]);
    assert_eq!(error["error"]["kind"], "need_held", "{error}");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(&format!("tasks edit {mine} --need quiet --force --reason")),
        "{error}"
    );
    assert_eq!(env.read(&sci, &path), before);
    assert_eq!(
        error_as(
            &env,
            &sci,
            "agent-a",
            &["edit", &mine, "--need", "quiet", "--force"]
        )["error"]["kind"],
        "validation"
    );
    assert_eq!(env.read(&sci, &path), before);
    assert!(holds_of(&env, &sci, &mine).is_null());

    let out = json_as(
        &env,
        &sci,
        "agent-a",
        &[
            "edit",
            &mine,
            "--need",
            "quiet",
            "--force",
            "--reason",
            "share the capture",
        ],
    );
    assert!(
        !warnings_of(&out)
            .iter()
            .any(|w| w.contains("--reason was unused"))
    );
    assert_eq!(holds_of(&env, &sci, &mine), serde_json::json!(["quiet"]));
    assert!(env.read(&sci, &path).contains(&format!(
        "need override: acquired while quiet held by {theirs} (agent-b): share the capture"
    )));
    assert!(env.read(&sci, &format!("tasks/{theirs}.md")).contains(&format!(
        "need override: {mine} acquired quiet by agent-a while this task held it: share the \
         capture"
    )));

    // An editor save has no flags: it refuses and names the edit form.
    let editor = editor_script(
        &sci,
        "sed -i 's/^needs: \\[owner\\]/needs: [owner, quiet]/' \"$1\"",
    );
    let out = as_agent(&env, &sci, "agent-a")
        .env("EDITOR", editor)
        .args(["edit", &other, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(err_kind(&out), "need_held");
    assert!(
        err_detail(&out).contains(&format!("tasks edit {other} --need quiet --force --reason"))
    );
    assert!(holds_of(&env, &sci, &other).is_null());
}

#[test]
fn edit_force_and_reason_are_only_for_adding_a_held_need() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let id = id_of(env.json(&sci, &["add", "Capture", "-p", "2"]));
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--reason", "why", "-p", "1"]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--force", "-p", "1"]),
        "validation"
    );
    assert_eq!(
        env.fail(
            &sci,
            &["edit", &id, "--force", "--reason", "why", "-p", "1"]
        ),
        "validation"
    );
    assert_eq!(
        env.fail(
            &sci,
            &[
                "edit", &id, "--need", "quiet", "--force", "--reason", "a\nb"
            ]
        ),
        "validation"
    );
    // No claim: adding the need acquires nothing, so the reason goes unused.
    let out = env.json(
        &sci,
        &["edit", &id, "--need", "quiet", "--force", "--reason", "why"],
    );
    assert!(
        warnings_of(&out)
            .iter()
            .any(|w| w.contains("--reason was unused")),
        "{out}"
    );
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["needs"], serde_json::json!(["quiet"]));
    assert!(shown["claim"].is_null());
}

#[test]
fn a_need_override_that_save_refuses_leaves_both_records_and_the_claim_store_unchanged() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let mine = id_of(env.json(&sci, &["add", "Mine", "-p", "2", "--need", "owner"]));
    let theirs = id_of(env.json(&sci, &["add", "Theirs", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &mine]);
    json_as(&env, &sci, "agent-b", &["start", &theirs]);
    let records: Vec<(String, String)> = [&mine, &theirs]
        .iter()
        .map(|id| (id.to_string(), env.read(&sci, &format!("tasks/{id}.md"))))
        .collect();
    let store = std::fs::read(env.claim_store("sci")).unwrap();

    // Every hold check passes (--force --reason under agent-a's own claim). Only `save`
    // refuses, on a parent check no earlier step makes: a task cannot be its own parent.
    let error = error_as(
        &env,
        &sci,
        "agent-a",
        &[
            "edit", &mine, "--need", "quiet", "--force", "--reason", "share", "--parent", &mine,
        ],
    );
    assert_eq!(error["error"]["kind"], "cycle", "{error}");
    // No "acquired quiet" note on the holder, no note on the target, no claim change.
    for (id, before) in &records {
        assert_eq!(&env.read(&sci, &format!("tasks/{id}.md")), before, "{id}");
    }
    assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store);
}

#[test]
fn views_hide_work_held_back_by_another_sessions_hold_across_projects() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    hold_vocab(&sci);
    hold_vocab(&fam);
    let holding = id_of(env.json(&sci, &["add", "Sci capture", "-p", "2", "--need", "quiet"]));
    let sci_waiting = id_of(env.json(&sci, &["add", "Sci rerun", "-p", "2", "--need", "quiet"]));
    let first = id_of(env.json(&fam, &["add", "Fam capture", "-p", "1", "--need", "quiet"]));
    let second = id_of(env.json(
        &fam,
        &[
            "add",
            "Fam sweep",
            "-p",
            "1",
            "--need",
            "quiet",
            "--need",
            "owner",
        ],
    ));
    let free = id_of(env.json(&fam, &["add", "Fam docs", "-p", "3", "--need", "owner"]));
    let parked = id_of(env.json(&fam, &["add", "Fam resume", "-p", "0", "--need", "quiet"]));
    // A parked-agent candidate, parked before the hold exists: `next` would take it first.
    json_as(&env, &fam, "agent-d", &["start", &parked]);
    json_as(
        &env,
        &fam,
        "agent-d",
        &["park", &parked, "rerun the capture"],
    );
    json_as(&env, &sci, "agent-a", &["start", &holding]);

    let wait =
        |count: usize| format!("{count} task(s) wait for quiet, held by {holding} (agent-a)");
    let ids = |rows: &serde_json::Value| -> Vec<String> {
        rows.as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    };
    let waits = |value: &serde_json::Value| -> Vec<String> {
        warnings_of(value)
            .into_iter()
            .filter(|warning| warning.contains("wait for"))
            .collect()
    };

    let ready = json_as(&env, &fam, "agent-c", &["ready"]);
    assert_eq!(ids(&ready["tasks"]), [free.as_str()]);
    assert_eq!(waits(&ready), [wait(2)]);

    let next = json_as(&env, &fam, "agent-c", &["next"]);
    assert_eq!(next["next"]["task"]["id"], free.as_str(), "{next}");
    assert_eq!(waits(&next), [wait(3)]);

    let prime = json_as(&env, &fam, "agent-c", &["prime"]);
    assert_eq!(ids(&prime["ready"]), [free.as_str()]);
    assert_eq!(waits(&prime), [wait(2)]);

    // One warning per need and holder, however many projects the held tasks are in.
    let all = json_as(&env, &fam, "agent-c", &["ready", "--all-projects"]);
    assert_eq!(ids(&all["tasks"]), [free.as_str()]);
    assert!(!ids(&all["tasks"]).contains(&sci_waiting));
    assert_eq!(waits(&all), [wait(3)]);

    // The holding session is already using the resource: nothing is held back from it.
    let own = json_as(&env, &fam, "agent-a", &["ready"]);
    for id in [&first, &second, &free] {
        assert!(ids(&own["tasks"]).contains(id), "{own}");
    }
    assert!(waits(&own).is_empty(), "{own}");
}

#[test]
fn an_unreadable_claim_store_leaves_hold_state_unknown_without_failing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let _fam = env.init("fam");
    hold_vocab(&sci);
    let id = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let store = env.claim_store("fam");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "claims = [not toml").unwrap();

    for command in ["ready", "next", "prime"] {
        let out = env.json(&sci, &[command]);
        assert!(out.to_string().contains(&id), "{command}: {out}");
        assert!(
            warnings_of(&out)
                .iter()
                .any(|w| w.starts_with("hold state unknown for fam")),
            "{command}: {out}"
        );
    }
    let started = env.json(&sci, &["start", &id]);
    assert!(
        warnings_of(&started)
            .iter()
            .any(|w| w.starts_with("hold state unknown for fam")),
        "{started}"
    );
    assert_eq!(holds_of(&env, &sci, &id), serde_json::json!(["quiet"]));
}

#[test]
fn a_view_whose_identity_cannot_resolve_counts_every_hold_as_foreign() {
    // Current contract (docs/task-model.md): when a read view cannot resolve "this session", every hold counts as
    // another session's, even one this process could prove by pid. Claim natively with
    // proof, enable relay, then remove the relay registry so identity cannot resolve.
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    hold_vocab(&dir);
    let first = id_of(env.json(&dir, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let second = id_of(env.json(&dir, &["add", "Rerun", "-p", "2", "--need", "quiet"]));
    env.frozen_relay();
    let state = env.home.path().join("relay-state");
    let script = format!(
        "set -e\n{}\nwrite_registry\n\
         CLAUDE_CODE_SESSION_ID=c1 CLAUDE_PID=$$ \"$TASKS_BIN\" start {first}\n\
         mkdir -p \"$HOME/.config/tasks\"\n\
         printf '[identity]\\nrelay = true\\n' > \"$HOME/.config/tasks/config.toml\"\n\
         rm \"$RELAY_STATE_DIR/agents.json\"\n\
         CLAUDE_CODE_SESSION_ID=c1 \"$TASKS_BIN\" ready > \"$HOME/ready.json\"\n",
        shim_env(&state, "claude-code", "c1"),
    );
    let out = common::harness_shim(&dir, env.home.path(), "claude", &script);
    assert_eq!(
        out.status.code(),
        Some(0),
        "ready must still answer when identity cannot resolve: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ready: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(env.home.path().join("ready.json")).unwrap())
            .unwrap();
    assert!(
        !ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == second.as_str()),
        "an unresolved view must not use process proof to treat the hold as its own: {ready}"
    );
    assert!(
        warnings_of(&ready)
            .iter()
            .any(|w| w.contains("wait for quiet") && w.contains(first.as_str())),
        "{ready}"
    );
    assert!(
        warnings_of(&ready).iter().any(|w| {
            w.starts_with("session identity unresolved (")
                && w.ends_with("); every hold counts as another session's")
        }),
        "the view must say why its own hold counts as foreign: {ready}"
    );
}

/// Holds the host-wide holds lock, as a concurrent acquire in another project would.
fn hold_holds_lock(env: &TestEnv) -> File {
    let path = env.claim_store("sci").with_file_name(".holds.lock");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .unwrap();
    file.lock().unwrap();
    file
}

/// Waits, bounded, until another process holds `prefix`'s project lock. A probe that gets
/// the lock drops it at once and tries again. It observes only and never asserts, so no
/// child is stranded by a panic here.
fn wait_for_project_lock_holder(env: &TestEnv, prefix: &str, limit: Duration) {
    let path = env
        .claim_store(prefix)
        .with_file_name(format!("{prefix}.lock"));
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if let Ok(probe) = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            && let Err(std::fs::TryLockError::WouldBlock) = probe.try_lock()
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `tasks <args>` spawned as `session` (with the runner's live pid), output piped.
fn spawn_as(
    env: &TestEnv,
    dir: &std::path::Path,
    session: &str,
    args: &[&str],
) -> std::process::Child {
    let mut cmd = env.raw(dir);
    cmd.args(args)
        .env("TASKS_SESSION", session)
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    cmd.spawn().unwrap()
}

#[test]
fn an_acquire_that_records_holds_waits_for_the_holds_lock_and_one_that_does_not_never_does() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    hold_vocab(&sci);
    let quiet = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    // In another project: the blocked start above holds sci's project lock.
    let plain = id_of(env.json(&fam, &["add", "Docs", "-p", "2"]));

    let held = hold_holds_lock(&env);
    let mut holding = spawn_as(&env, &sci, "agent-a", &["start", &quiet]);
    let mut free = spawn_as(&env, &fam, "agent-b", &["start", &plain]);
    // Observations only while the lock is held.
    let free_finished = wait_bounded(&mut free, Duration::from_secs(10));
    let holding_still_blocked = !wait_bounded(&mut holding, Duration::from_millis(300));
    drop(held);

    let free = reap(free, REAP);
    let holding = reap(holding, REAP);
    assert!(
        free_finished,
        "a start that records no holds must not take the holds lock"
    );
    assert!(
        holding_still_blocked,
        "a start that records holds must wait for the holds lock"
    );
    assert!(free.expect("the plain start never exited").status.success());
    let holding = holding.expect("the holding start never exited after the release");
    assert!(
        holding.status.success(),
        "{}",
        String::from_utf8_lossy(&holding.stderr)
    );
    assert_eq!(holds_of(&env, &sci, &quiet), serde_json::json!(["quiet"]));
}

#[test]
fn concurrent_starts_in_two_projects_contending_for_one_need_have_one_winner() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    hold_vocab(&sci);
    hold_vocab(&fam);
    let in_sci = id_of(env.json(&sci, &["add", "Sci capture", "-p", "2", "--need", "quiet"]));
    let in_fam = id_of(env.json(&fam, &["add", "Fam capture", "-p", "2", "--need", "quiet"]));

    let held = hold_holds_lock(&env);
    let sci_start = spawn_as(&env, &sci, "agent-a", &["start", &in_sci]);
    let fam_start = spawn_as(&env, &fam, "agent-b", &["start", &in_fam]);
    wait_for_project_lock_holder(&env, "sci", Duration::from_secs(10));
    wait_for_project_lock_holder(&env, "fam", Duration::from_secs(10));
    drop(held);

    // Reap both before asserting anything.
    let reaped = [reap(sci_start, REAP), reap(fam_start, REAP)];
    assert!(
        reaped.iter().all(Option::is_some),
        "a queued start never exited"
    );
    let outs: Vec<_> = reaped.into_iter().flatten().collect();
    assert_eq!(
        outs.iter().filter(|out| out.status.success()).count(),
        1,
        "exactly one session may take the idle host: {outs:?}"
    );
    let loser = outs.iter().find(|out| !out.status.success()).unwrap();
    assert_eq!(err_kind(loser), "need_held");
    let holding = [(&sci, &in_sci), (&fam, &in_fam)]
        .into_iter()
        .filter(|(dir, id)| holds_of(&env, dir, id) == serde_json::json!(["quiet"]))
        .count();
    assert_eq!(holding, 1);
}

#[test]
fn a_project_whose_prefix_is_holds_can_start_a_task_that_needs_an_exclusive_resource() {
    let mut env = TestEnv::new();
    let holds = env.init("holds");
    hold_vocab(&holds);
    let id = id_of(env.json(&holds, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    // Its project lock is `holds.lock`. Were the host-wide lock that same file, this start
    // would wait on itself forever; `reap` kills it instead of hanging the suite.
    let out = reap(
        spawn_as(&env, &holds, "agent-a", &["start", &id]),
        Duration::from_secs(30),
    );
    let out = out.expect("start waited on its own lock");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(holds_of(&env, &holds, &id), serde_json::json!(["quiet"]));
}

#[test]
fn a_hold_removal_whose_record_write_fails_keeps_the_holds_lock_through_its_rollback() {
    use std::os::unix::fs::PermissionsExt;
    struct Restore(std::path::PathBuf, std::fs::Permissions);
    impl Drop for Restore {
        fn drop(&mut self) {
            std::fs::set_permissions(&self.0, self.1.clone()).unwrap();
        }
    }

    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    hold_vocab(&sci);
    hold_vocab(&fam);
    let mine = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let theirs = id_of(env.json(&fam, &["add", "Fam capture", "-p", "2", "--need", "quiet"]));
    json_as(&env, &sci, "agent-a", &["start", &mine]);
    let store_before = std::fs::read(env.claim_store("sci")).unwrap();
    let record_before = env.read(&sci, &format!("tasks/{mine}.md"));

    // The removal's record write fails: reads still work, `atomic_write` cannot create its
    // temp file.
    let tasks_dir = sci.join("tasks");
    let original = std::fs::metadata(&tasks_dir).unwrap().permissions();
    std::fs::set_permissions(&tasks_dir, std::fs::Permissions::from_mode(0o500)).unwrap();
    let restore = Restore(tasks_dir, original);

    let held = hold_holds_lock(&env);
    let mut removal = spawn_as(
        &env,
        &sci,
        "agent-a",
        &["edit", &mine, "--rm-need", "quiet"],
    );
    let acquire = spawn_as(&env, &fam, "agent-b", &["start", &theirs]);
    // Observations only while the lock is held: both children are past their project
    // lock, and the removal has not published, failed and rolled back on its own.
    wait_for_project_lock_holder(&env, "sci", Duration::from_secs(10));
    wait_for_project_lock_holder(&env, "fam", Duration::from_secs(10));
    let removal_waited = !wait_bounded(&mut removal, Duration::from_millis(300));
    drop(held);

    // Reap both, and restore the directory, before asserting anything.
    let [removal, acquire] = [reap(removal, REAP), reap(acquire, REAP)];
    drop(restore);
    assert!(
        removal_waited,
        "removing a hold must take the holds lock before save publishes the reduced claim"
    );
    let removal = removal.expect("the removal never exited after the release");
    let acquire = acquire.expect("the acquire never exited after the release");
    assert_eq!(
        removal.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&removal.stderr)
    );
    assert_eq!(err_kind(&removal), "io");
    // Before the removal, or after its rollback restored the hold: never in between.
    assert_eq!(
        acquire.status.code(),
        Some(1),
        "the acquire saw quiet released: {}",
        String::from_utf8_lossy(&acquire.stdout)
    );
    assert_eq!(err_kind(&acquire), "need_held");
    assert_eq!(std::fs::read(env.claim_store("sci")).unwrap(), store_before);
    assert_eq!(env.read(&sci, &format!("tasks/{mine}.md")), record_before);
    assert!(env.json(&fam, &["show", &theirs])["claim"].is_null());
}
