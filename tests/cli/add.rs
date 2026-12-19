//! End-to-end CLI tests for `add`, creation notes, `source`, `origin`, `agent`, and doc roots.

use crate::cli_env::{add_with_env, overview_value, run_ok, shown_task};
use crate::common::{
    REAP, TestEnv, editor_script, err_detail, error_of, feedback_env, hold_project_lock, id_of,
    reap, wait_bounded, warnings_of, write_doc,
};
use std::time::Duration;

#[test]
fn add_project_creates_in_the_named_project_from_anywhere() {
    let mut env = TestEnv::new();
    let ops = env.init("ops");
    let fam = env.init("fam");
    write_doc(&fam, "docs/specs/fam-thing.md", "# Fam thing\n");
    let goal = id_of(env.json(&ops, &["add", "Cross-cutting goal"]));
    let groundwork = id_of(env.json(&ops, &["add", "Groundwork"]));
    let fam_parent = id_of(env.json(&fam, &["add", "Fam goal"]));
    let nowhere = tempfile::tempdir().unwrap();

    // a foreign --depends resolves through the registry from the target's point of view
    let id = id_of(env.json(
        nowhere.path(),
        &[
            "add",
            "Fam piece",
            "--project",
            "fam",
            "--parent",
            &fam_parent,
            "--spec",
            "fam-thing",
            "--depends",
            &groundwork,
            "--tag",
            "audit",
        ],
    ));
    assert!(id.starts_with("fam-"), "{id}");
    let shown = env.json(&fam, &["show", &id]);
    assert_eq!(shown["task"]["parent"], fam_parent);
    assert_eq!(shown["task"]["spec"], "docs/specs/fam-thing.md");
    assert_eq!(shown["task"]["depends"][0], groundwork);
    assert_eq!(shown["task"]["tags"][0], "audit");
    assert_eq!(shown["task"]["status"], "todo");

    // validated against the target, not the caller: ops has no such spec or parent
    assert_eq!(
        env.fail(&ops, &["add", "x", "--project", "fam", "--spec", "nope"]),
        "doc_not_found"
    );
    assert_eq!(
        env.fail(&ops, &["add", "x", "--project", "fam", "--parent", &goal]),
        "validation"
    );
    // an explicit prefix targets the registry root, not a displaced checkout with the
    // same prefix
    let displaced = tempfile::tempdir().unwrap();
    std::fs::create_dir(displaced.path().join("tasks")).unwrap();
    std::fs::write(
        displaced.path().join("tasks/.config.toml"),
        "prefix = \"ops\"\n",
    )
    .unwrap();
    let registered = id_of(env.json(displaced.path(), &["add", "Local", "--project", "ops"]));
    assert!(registered.starts_with("ops-"));
    assert!(ops.join(format!("tasks/{registered}.md")).is_file());
    assert!(
        !displaced
            .path()
            .join(format!("tasks/{registered}.md"))
            .exists()
    );
    // an unknown prefix is config, since a person typed it
    assert_eq!(
        env.fail(nowhere.path(), &["add", "x", "--project", "zzz"]),
        "config"
    );
    // the wire-up: the goal depends on the piece, leaves ready while it is open, and
    // returns once it closes
    env.json(&ops, &["dep", &goal, "--on", &id]);
    let in_ready = |env: &TestEnv| {
        env.json(&ops, &["ready"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == goal)
    };
    assert!(!in_ready(&env));
    env.json(&ops, &["done", &groundwork]);
    env.json(&fam, &["done", &id]);
    assert!(in_ready(&env), "the goal is the verify-and-close step now");
}

#[test]
fn add_writes_a_valid_file_and_show_reads_it_back() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let v = env.json(
        &dir,
        &[
            "add",
            "Bank the ledger",
            "-p",
            "1",
            "--size",
            "m",
            "--tag",
            "ledger",
            "--tag",
            "cut-12",
            "-b",
            "Body text",
        ],
    );
    let id = v["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("sci-") && id.len() == 10, "{id}");
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    assert!(
        raw.starts_with(&format!(
            "---\nid: {id}\ntitle: Bank the ledger\nstatus: todo\npriority: 1\nsize: m\n"
        )),
        "{raw}"
    );
    assert!(raw.contains("tags: [ledger, cut-12]\n"));
    assert!(raw.contains("---\n\nBody text\n\n## Notes\n\n- "), "{raw}");
    assert!(raw.ends_with("(add): created\n"), "{raw}");
    let s = env.json(&dir, &["show", &id]);
    assert_eq!(s["task"]["title"], "Bank the ledger");
    assert_eq!(s["task"]["body"], "Body text");
    assert_eq!(s["task"]["size"], "m");
    assert_eq!(s["task"]["owner"], serde_json::Value::Null);
    assert_eq!(s["task"]["notes"].as_array().unwrap().len(), 1);
    assert_eq!(s["task"]["notes"][0]["text"], "created");
    assert_eq!(s["spec_path"], serde_json::Value::Null);
    assert_eq!(s["step_found"], serde_json::Value::Null);
    assert!(s.get("depends_on").is_none());
    assert_eq!(s["warnings"], serde_json::json!([]));
}

#[test]
fn body_leading_whitespace_survives_routine_writes() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let body = "\n    indented first line\n\n  indented second line";
    let id = env.json(&dir, &["add", "Indented", "--body", body])["id"]
        .as_str()
        .unwrap()
        .to_string();

    assert_eq!(env.json(&dir, &["show", &id])["task"]["body"], body);
    env.json(&dir, &["note", &id, "routine write"]);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["body"], body);
}

#[test]
fn add_unresolved_citation_warning_names_the_created_id() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    env.init("bb");
    let args = ["add", "Citer", "--body", "see bb-ffffff"];
    let out = env.json(&dir, &args);
    let id = out["id"].as_str().unwrap();
    let warning =
        |id: &str| format!("{id} cites bb-ffffff, which resolves to no task here; not linked");
    assert!(warnings_of(&out).contains(&warning(id)), "{out}");
    assert!(
        env.json(&dir, &["show", id])["task"]
            .get("related")
            .is_none()
    );

    let pretty = env.cmd(&dir).args(args).arg("--pretty").output().unwrap();
    assert!(pretty.status.success(), "{pretty:?}");
    let stdout = String::from_utf8(pretty.stdout).unwrap();
    let stderr = String::from_utf8(pretty.stderr).unwrap();
    assert!(stderr.contains(&warning(stdout.trim())), "{stdout}{stderr}");
}

#[test]
fn add_validates_before_writing() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // a value outside a closed set is a usage error, refused before anything runs
    let err = env.usage(&dir, &["add", "x", "-p", "9"]);
    assert!(err.contains("--priority") && err.contains("'9'"), "{err}");
    let err = env.usage(&dir, &["add", "x", "--size", "huge"]);
    assert!(err.contains("--size") && err.contains("huge"), "{err}");
    let err = env.usage(&dir, &["add", "x", "--status", "done"]);
    assert!(err.contains("--status") && err.contains("done"), "{err}");
    assert_eq!(
        env.fail(&dir, &["add", "x", "--depends", "sci-ffffff"]),
        "unresolvable_id"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--depends", "zzz-ffffff"]),
        "unresolvable_id"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--spec", "nothing"]),
        "doc_not_found"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--step", "Task 1"]),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "-b", "a\n## Notes\nb"]),
        "validation"
    );
    let n = std::fs::read_dir(dir.join("tasks"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "md")
        })
        .count();
    assert_eq!(n, 0, "no task files should have been written");
}

#[test]
fn add_resolves_spec_plan_and_step() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(
        &dir,
        "docs/specs/2026-08-24-holdings-design.md",
        "# Holdings\n",
    );
    write_doc(
        &dir,
        "docs/specs/2026-08-25-holdings-v2-design.md",
        "# Holdings v2\n",
    );
    write_doc(
        &dir,
        "docs/plans/2026-08-24-holdings.md",
        "# Plan\n\n### Task 1: emit rows\n\n### Task 2: verify\n",
    );
    assert_eq!(env.fail(&dir, &["add", "x", "--plan", ""]), "validation");
    assert_eq!(
        env.fail(&dir, &["add", "x", "--spec", "holdings"]),
        "ambiguous"
    );
    assert_eq!(
        env.fail(
            &dir,
            &["add", "x", "--plan", "holdings", "--step", "Task 9: nope"]
        ),
        "validation"
    );
    assert_eq!(
        env.fail(
            &dir,
            &["add", "x", "--spec", "docs/plans/2026-08-24-holdings.md"]
        ),
        "validation"
    );
    assert_eq!(
        env.fail(
            &dir,
            &[
                "add",
                "x",
                "--spec",
                "docs/specs/../plans/2026-08-24-holdings.md"
            ]
        ),
        "validation"
    );
    let v = env.json(
        &dir,
        &[
            "add",
            "x",
            "--spec",
            "holdings-v2",
            "--plan",
            "holdings",
            "--step",
            "Task 1: emit rows",
        ],
    );
    let id = v["id"].as_str().unwrap();
    let s = env.json(&dir, &["show", id]);
    assert_eq!(
        s["task"]["spec"],
        "docs/specs/2026-08-25-holdings-v2-design.md"
    );
    assert_eq!(s["task"]["plan"], "docs/plans/2026-08-24-holdings.md");
    assert_eq!(s["step_found"], true);
    assert!(
        s["spec_path"]
            .as_str()
            .unwrap()
            .ends_with("docs/specs/2026-08-25-holdings-v2-design.md")
    );
    write_doc(
        &dir,
        "docs/plans/2026-08-24-holdings.md",
        "# Plan\n\n### Task 1: emit the rows\n",
    );
    let s = env.json(&dir, &["show", id]);
    assert_eq!(s["step_found"], false);

    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "show", id])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("\x1b[31mMISSING\x1b[0m"),
        "no painted step marker: {text:?}"
    );
}

#[test]
fn add_resolves_specs_from_supported_directories() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for (topic, rel) in [
        ("root-specs", "docs/specs/2026-09-02-root-specs-design.md"),
        (
            "root-designs",
            "docs/designs/2026-09-02-root-designs-design.md",
        ),
        (
            "superpowers-specs",
            "docs/superpowers/specs/2026-09-02-superpowers-specs-design.md",
        ),
        (
            "superpowers-designs",
            "docs/superpowers/designs/2026-09-02-superpowers-designs-design.md",
        ),
    ] {
        write_doc(&dir, rel, "# Design\n");
        let id = env.json(&dir, &["add", topic, "--spec", topic])["id"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(env.json(&dir, &["show", &id])["task"]["spec"], rel);
    }
}

#[test]
fn add_resolves_plans_from_supported_directories() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for (topic, rel) in [
        ("root-plans", "docs/plans/2026-09-04-root-plans.md"),
        (
            "superpowers-plans",
            "docs/superpowers/plans/2026-09-04-superpowers-plans.md",
        ),
    ] {
        write_doc(&dir, rel, "# Plan\n\n### Task 1: bank\n");
        let id = env.json(
            &dir,
            &["add", topic, "--plan", topic, "--step", "Task 1: bank"],
        )["id"]
            .as_str()
            .unwrap()
            .to_string();
        let shown = env.json(&dir, &["show", &id]);
        assert_eq!(shown["task"]["plan"], rel);
        assert_eq!(shown["step_found"], true);
    }
}

#[test]
fn bare_spec_names_are_ambiguous_across_supported_directories() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(&dir, "docs/specs/2026-09-02-shared-design.md", "# Specs\n");
    write_doc(
        &dir,
        "docs/designs/2026-09-02-shared-design.md",
        "# Designs\n",
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--spec", "shared"]),
        "ambiguous"
    );
}

#[test]
fn configured_doc_roots_replace_the_defaults() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    std::fs::write(
        dir.join("tasks/.config.toml"),
        "prefix = \"sci\"\nstage = \"experimental\"\nspec_dirs = [\"design/\", \"rfcs\"]\nplan_dirs = [\"planning\"]\n",
    )
    .unwrap();
    write_doc(&dir, "design/2026-09-03-ledger-design.md", "# Design\n");
    write_doc(&dir, "rfcs/0001-index.md", "# RFC\n");
    write_doc(
        &dir,
        "planning/2026-09-03-ledger.md",
        "# Plan\n\n### Task 1: bank\n",
    );
    write_doc(&dir, "docs/specs/2026-09-03-old-design.md", "# Old\n");

    let id = env.json(
        &dir,
        &[
            "add",
            "Bank",
            "--spec",
            "ledger",
            "--plan",
            "ledger",
            "--step",
            "Task 1: bank",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["task"]["spec"], "design/2026-09-03-ledger-design.md");
    assert_eq!(shown["task"]["plan"], "planning/2026-09-03-ledger.md");
    assert_eq!(shown["step_found"], true);

    let id = env.json(&dir, &["add", "Index", "--spec", "rfcs/0001-index.md"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["spec"],
        "rfcs/0001-index.md"
    );

    assert_eq!(
        env.fail(
            &dir,
            &["add", "x", "--spec", "docs/specs/2026-09-03-old-design.md"]
        ),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--spec", "old"]),
        "doc_not_found"
    );
    let check = env.check(&dir);
    assert_eq!(check["errors"].as_array().unwrap().len(), 0, "{check}");
}

#[test]
fn doc_root_rejections_name_the_config_key_that_sets_the_roots() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(&dir, "docs/plans/2026-09-24-ledger-design.md", "# Design\n");
    write_doc(&dir, "docs/specs/2026-09-24-ledger-plan.md", "# Plan\n");
    let id = env.json(&dir, &["add", "Ledger"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (args, kind, key) in [
        (
            ["--spec", "docs/plans/2026-09-24-ledger-design.md"],
            "validation",
            "spec_dirs",
        ),
        (["--spec", "missing"], "doc_not_found", "spec_dirs"),
        (
            ["--plan", "docs/specs/2026-09-24-ledger-plan.md"],
            "validation",
            "plan_dirs",
        ),
        (["--plan", "missing"], "doc_not_found", "plan_dirs"),
    ] {
        let error = error_of(&env, &dir, &[&["edit", &id][..], &args[..]].concat());
        assert_eq!(error["error"]["kind"], kind, "{error}");
        let detail = error["error"]["detail"].as_str().unwrap();
        assert!(
            detail.contains(key) && detail.contains("tasks/.config.toml"),
            "{args:?}: {detail}"
        );
    }

    // Following the hint attaches the document the rejection refused.
    std::fs::write(
        dir.join("tasks/.config.toml"),
        "prefix = \"sci\"\nspec_dirs = [\"docs/specs\", \"docs/plans\"]\n",
    )
    .unwrap();
    env.json(
        &dir,
        &[
            "edit",
            &id,
            "--spec",
            "docs/plans/2026-09-24-ledger-design.md",
        ],
    );
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["spec"],
        "docs/plans/2026-09-24-ledger-design.md"
    );
}

#[test]
fn malformed_doc_roots_are_a_config_error() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for config in [
        "prefix = \"sci\"\nspec_dirs = []\n",
        "prefix = \"sci\"\nplan_dirs = [\"../plans\"]\n",
        "prefix = \"sci\"\nspec_dirs = [\"/abs/specs\"]\n",
        "prefix = \"sci\"\nspec_dirs = \"docs/specs\"\n",
    ] {
        std::fs::write(dir.join("tasks/.config.toml"), config).unwrap();
        assert_eq!(env.fail(&dir, &["list"]), "config", "{config}");
    }
}

#[test]
fn add_body_from_stdin_round_trips_multiline_text() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let out = env
        .cmd(&dir)
        .args(["add", "From stdin", "--body", "-"])
        .write_stdin("First line\n\nSecond line: café\n")
        .assert()
        .success();
    let id = id_of(serde_json::from_slice(&out.get_output().stdout).unwrap());
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["body"],
        "First line\n\nSecond line: café"
    );
}

#[test]
fn source_is_set_by_add_replaced_and_cleared_by_edit() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    let id = id_of(env.json(
        &dir,
        &["add", "From mail", "--source", "mail:<42@example.org>"],
    ));
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["source"],
        "mail:<42@example.org>"
    );
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    assert!(
        raw.contains("tags: []\nsource: \"mail:<42@example.org>\"\n"),
        "{raw}"
    );
    let pretty = env.pretty(&dir, &["show", &id]);
    assert!(
        overview_value(&pretty, "source").as_deref() == Some("mail:<42@example.org>"),
        "{pretty}"
    );

    env.json(
        &dir,
        &["edit", &id, "--source", "https://example.org/issues/7"],
    );
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["source"],
        "https://example.org/issues/7"
    );

    env.json(&dir, &["edit", &id, "--no-source"]);
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["source"],
        serde_json::Value::Null
    );
    assert!(
        !env.read(&dir, &format!("tasks/{id}.md"))
            .contains("source:")
    );

    // Unset source is omitted.
    let plain = id_of(env.json(&dir, &["add", "Plain"]));
    let shown = env.json(&dir, &["show", &plain]);
    assert!(shown["task"].get("source").is_none(), "{shown}");
    assert_eq!(shown["task"]["source"], serde_json::Value::Null);

    // empty and multi-line are validation errors on both write paths
    assert_eq!(
        env.fail(&dir, &["add", "Bad", "--source", ""]),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["add", "Bad", "--source", "a\nb"]),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["edit", &plain, "--source", ""]),
        "validation"
    );
    // clap rejects the conflicting pair before any command runs
    env.cmd(&dir)
        .args(["edit", &plain, "--source", "x", "--no-source"])
        .assert()
        .code(2);

    // a repository with sourced tasks passes check
    let check = env.check(&dir);
    assert_eq!(check["errors"], serde_json::json!([]), "{check}");

    // the flag completes; nothing in complete.rs mentions it
    let flags = env.complete(&dir, "bash", 3, &["tasks", "add", "T", "--sou"]);
    assert_eq!(flags, ["--source"]);
    let flags = env.complete(&dir, "bash", 3, &["tasks", "edit", &plain, "--no-so"]);
    assert_eq!(flags, ["--no-source"]);

    // summary rows carry it too, so `list` can answer "what came from this reference"
    let sourced = id_of(env.json(&dir, &["add", "Sourced", "--source", "note:abc"]));
    let rows = env.json(&dir, &["list"]);
    let row = rows["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == sourced)
        .unwrap();
    assert_eq!(row["source"], "note:abc");
    let plain_row = rows["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == plain)
        .unwrap();
    assert!(plain_row.get("source").is_none());
    let ready = env.json(&dir, &["ready"]);
    assert!(
        ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| if r["id"] == sourced {
                r["source"] == "note:abc"
            } else {
                r.get("source").is_none()
            }),
        "{ready}"
    );
}

#[test]
fn a_sourced_add_reuses_the_record_that_origin_and_title_already_made() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    let first = env.json(&dir, &["add", "Ship it", "--source", "note:abc", "-p", "1"]);
    assert_eq!(first["action"], "created", "{first}");
    let id = id_of(first);

    // same origin, same title: the existing id comes back and nothing is written
    let again = env.json(&dir, &["add", "Ship it", "--source", "note:abc", "-p", "4"]);
    assert_eq!(again["action"], "reused", "{again}");
    assert_eq!(again["id"], id);
    assert!(
        again["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("already carries this source")),
        "{again}"
    );
    // reuse is not a merge: the second call's fields are ignored, not applied
    assert_eq!(env.json(&dir, &["show", &id])["task"]["priority"], 1);
    assert_eq!(
        env.json(&dir, &["list"])["tasks"].as_array().unwrap().len(),
        1
    );

    // a closed task still counts; refiling what is already done is the duplicate
    env.json(&dir, &["done", &id, "shipped"]);
    let after_done = env.json(&dir, &["add", "Ship it", "--source", "note:abc"]);
    assert_eq!(after_done["action"], "reused", "{after_done}");
    assert_eq!(after_done["id"], id);

    // either half differing files afresh, and an unsourced add never dedupes
    let other_source = env.json(&dir, &["add", "Ship it", "--source", "note:xyz"]);
    assert_eq!(other_source["action"], "created", "{other_source}");
    let other_title = env.json(&dir, &["add", "Ship it later", "--source", "note:abc"]);
    assert_eq!(other_title["action"], "created", "{other_title}");
    let plain = id_of(env.json(&dir, &["add", "Twice"]));
    let plain_again = env.json(&dir, &["add", "Twice"]);
    assert_eq!(plain_again["action"], "created", "{plain_again}");
    assert_ne!(plain_again["id"], plain);

    // the check follows `--project` to the project actually written
    let fam = env.init("fam");
    let piece = env.json(
        &dir,
        &["add", "Piece", "--project", "fam", "--source", "note:abc"],
    );
    assert_eq!(piece["action"], "created", "{piece}");
    let piece_again = env.json(
        &dir,
        &["add", "Piece", "--project", "fam", "--source", "note:abc"],
    );
    assert_eq!(piece_again["action"], "reused", "{piece_again}");
    assert_eq!(piece_again["id"], piece["id"]);
    assert_eq!(
        env.json(&fam, &["list"])["tasks"].as_array().unwrap().len(),
        1
    );

    // pretty: the id on stdout as ever, the reuse on stderr, exit 0 either way
    let out = env
        .cmd(&dir)
        .args(["--pretty", "add", "Ship it", "--source", "note:abc"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), id);
    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(stderr.contains("reused it, wrote nothing"), "{stderr}");
}

#[test]
fn add_revalidates_local_config_and_registered_routing_after_locking() {
    for (registered, sourced) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut env = TestEnv::new();
        let local = env.init("sci");
        let root = env.init_forced("sci");
        let held = hold_project_lock(&env, "sci");
        let mut command = env.raw(&local);
        command.args(["add", "Waiting"]);
        if sourced {
            command.args(["--source", "test"]);
        }
        if registered {
            command.args(["--project", "sci"]);
        }
        let mut child = command.spawn().unwrap();
        let blocked = !wait_bounded(&mut child, Duration::from_millis(300));
        let target = if registered { &root } else { &local };
        std::fs::write(target.join("tasks/.config.toml"), "prefix = \"fresh\"\n").unwrap();
        if registered {
            let path = env.home.path().join(".config/tasks/projects.toml");
            std::fs::write(
                path,
                format!(
                    "[projects]\nfresh = {:?}\n[aliases]\nsci = \"fresh\"\n",
                    root.to_str().unwrap()
                ),
            )
            .unwrap();
        }
        drop(held);
        let out = reap(child, REAP).unwrap();
        assert!(blocked, "add ignored the project lock");
        assert!(out.status.success(), "{out:?}");
        let output: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let id = output["id"].as_str().unwrap();
        assert!(id.starts_with("fresh-"), "{output}");
        assert!(target.join(format!("tasks/{id}.md")).exists());
        let other = if registered { &local } else { &root };
        assert!(!other.join(format!("tasks/{id}.md")).exists());
    }
}

#[test]
fn id_writer_revalidates_doc_roots_even_when_identity_is_unchanged() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Original"]));
    std::fs::create_dir(dir.join("changed")).unwrap();
    std::fs::write(dir.join("changed/new-spec.md"), "# New spec\n").unwrap();
    let held = hold_project_lock(&env, "sci");
    let mut child = env
        .raw(&dir)
        .args(["edit", &id, "--spec", "new-spec"])
        .spawn()
        .unwrap();
    let blocked = !wait_bounded(&mut child, Duration::from_millis(300));
    std::fs::write(
        dir.join("tasks/.config.toml"),
        "prefix = \"sci\"\nspec_dirs = [\"changed\"]\n",
    )
    .unwrap();
    drop(held);
    let out = reap(child, REAP).unwrap();
    assert!(blocked);
    assert!(
        out.status.success(),
        "writer used stale document roots: {out:?}"
    );
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["spec"],
        "changed/new-spec.md"
    );
}

#[test]
fn add_stamps_agent_from_the_flag_then_the_variable_and_absence_records_nothing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let from_env = id_of(
        serde_json::from_slice(
            &env.cmd(&sci)
                .args(["add", "Env", "-p", "2"])
                .env("TASKS_AGENT", "crush/kimi-k3")
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap(),
    );
    assert_eq!(
        env.json(&sci, &["show", &from_env])["task"]["agent"],
        "crush/kimi-k3"
    );
    assert!(
        env.read(&sci, &format!("tasks/{from_env}.md"))
            .contains("\nagent: crush/kimi-k3\n")
    );

    let from_flag = id_of(
        serde_json::from_slice(
            &env.cmd(&sci)
                .args(["add", "Flag", "-p", "2", "--agent", "codex/gpt-6"])
                .env("TASKS_AGENT", "crush/kimi-k3")
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap(),
    );
    assert_eq!(
        env.json(&sci, &["show", &from_flag])["task"]["agent"],
        "codex/gpt-6"
    );

    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));
    let shown = env.json(&sci, &["show", &plain]);
    assert!(
        shown["task"].get("agent").is_none(),
        "unset agent must be omitted: {shown}"
    );
    assert!(shown["task"]["agent"].is_null());

    let empty = id_of(
        serde_json::from_slice(
            &env.cmd(&sci)
                .args(["add", "Empty", "-p", "2"])
                .env("TASKS_AGENT", "")
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap(),
    );
    assert!(env.json(&sci, &["show", &empty])["task"]["agent"].is_null());
}

#[test]
fn invalid_tasks_agent_fails_add_unless_the_flag_names_a_valid_agent() {
    use std::os::unix::ffi::OsStrExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let before = std::fs::read_dir(sci.join("tasks")).unwrap().count();

    let out = env
        .cmd(&sci)
        .args(["add", "Bad", "-p", "2"])
        .env("TASKS_AGENT", std::ffi::OsStr::from_bytes(b"\xff\xfe"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        err_detail(&out).contains("TASKS_AGENT is not valid Unicode"),
        "{}",
        err_detail(&out)
    );

    let out = env
        .cmd(&sci)
        .args(["add", "Bad", "-p", "2"])
        .env("TASKS_AGENT", "a\nb")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        err_detail(&out).contains("TASKS_AGENT must be a single line"),
        "{}",
        err_detail(&out)
    );
    assert_eq!(
        std::fs::read_dir(sci.join("tasks")).unwrap().count(),
        before,
        "a failed add writes nothing"
    );

    for bad in [
        std::ffi::OsStr::from_bytes(b"\xff\xfe"),
        std::ffi::OsStr::new("a\nb"),
    ] {
        let id = id_of(
            serde_json::from_slice(
                &env.cmd(&sci)
                    .args(["add", "Good", "-p", "2", "--agent", "codex/gpt-6"])
                    .env("TASKS_AGENT", bad)
                    .assert()
                    .success()
                    .get_output()
                    .stdout,
            )
            .unwrap(),
        );
        assert_eq!(
            env.json(&sci, &["show", &id])["task"]["agent"],
            "codex/gpt-6"
        );
    }
}

#[test]
fn summary_rows_and_parked_rows_carry_agent() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let stamped = id_of(
        serde_json::from_slice(
            &env.cmd(&sci)
                .args(["add", "Stamped", "-p", "2"])
                .env("TASKS_AGENT", "codex/gpt-6")
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap(),
    );
    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));

    for view in [vec!["list"], vec!["ready"]] {
        let rows = env.json(&sci, &view);
        let rows = rows["tasks"].as_array().unwrap();
        let row = rows.iter().find(|row| row["id"] == stamped).unwrap();
        assert_eq!(row["agent"], "codex/gpt-6", "{view:?}");
        let row = rows.iter().find(|row| row["id"] == plain).unwrap();
        assert!(row.get("agent").is_none(), "{view:?}");
    }

    env.json(&sci, &["park", &stamped, "resume here"]);
    let prime = env.json(&sci, &["prime"]);
    let parked = prime["parked"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == stamped)
        .unwrap()
        .clone();
    assert_eq!(parked["agent"], "codex/gpt-6");

    let out = env
        .cmd(&sci)
        .args(["--pretty", "show", &stamped])
        .assert()
        .success();
    let text = String::from_utf8_lossy(&out.get_output().stdout);
    assert_eq!(
        overview_value(&text, "agent").as_deref(),
        Some("codex/gpt-6")
    );
    let out = env.cmd(&sci).args(["--pretty", "list"]).assert().success();
    let text = String::from_utf8_lossy(&out.get_output().stdout);
    assert!(
        !text.contains("codex/gpt-6"),
        "tables gain no column: {text}"
    );
}

#[test]
fn add_writes_one_stamped_creation_note() {
    type Case<'a> = (
        &'a [(&'a str, &'a str)],
        Option<(&'a str, &'a str)>,
        Option<&'a str>,
    );
    let cases: &[Case<'_>] = &[
        (
            &[("CLAUDE_CODE_SESSION_ID", "native-a")],
            Some(("claude-code:native-a", "CLAUDE_CODE_SESSION_ID")),
            None,
        ),
        (
            &[("CODEX_THREAD_ID", "native-a")],
            Some(("codex:native-a", "CODEX_THREAD_ID")),
            None,
        ),
        (
            &[("CODEX_THREAD_ID", "w"), ("CODEX_SESSION_ID", "r")],
            Some(("codex:w", "CODEX_THREAD_ID")),
            Some("codex:r"),
        ),
        (&[], None, None),
        (
            &[
                ("CLAUDE_CODE_SESSION_ID", "secret-claude"),
                ("CODEX_THREAD_ID", "secret-codex"),
            ],
            None,
            None,
        ),
    ];
    for (vars, pair, root) in cases {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let out = add_with_env(&env, &dir, vars, &["add", "Created", "--tldr", "Created"]);
        let id = out["id"].as_str().unwrap();
        let shown = env.json(&dir, &["show", id])["task"].clone();
        let notes = shown["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1, "{vars:?}: {notes:?}");
        let note = &notes[0];
        assert_eq!(note["text"], "created");
        assert_eq!(note["by"], "add");
        assert_eq!(note["at"], shown["created"]);
        assert_eq!(note["at"], out["at"]);
        match pair {
            Some((session, source)) => {
                assert_eq!(note["harness_session"], *session, "{vars:?}");
                assert_eq!(note["harness_session_source"], *source);
            }
            None => assert!(note.get("harness_session").is_none(), "{note}"),
        }
        match root {
            Some(root) => assert_eq!(note["root_session"], *root),
            None => assert!(note.get("root_session").is_none(), "{note}"),
        }
        let has_codex = vars.iter().any(|(k, _)| *k == "CODEX_THREAD_ID");
        if has_codex {
            assert_eq!(shown["agent"], "codex", "{vars:?}");
        }
        let warnings = out["warnings"].as_array().unwrap();
        if vars.len() == 2 && pair.is_none() {
            assert_eq!(warnings.len(), 2, "{warnings:?}");
            assert_eq!(warnings[0], "model resolver missing");
            let text = warnings[1].as_str().unwrap();
            assert!(text.contains("CLAUDE_CODE_SESSION_ID") && text.contains("CODEX_THREAD_ID"));
            assert!(!text.contains("secret"), "{text}");
        } else if has_codex {
            assert_eq!(
                warnings,
                &vec![serde_json::json!("model resolver missing")],
                "{warnings:?}"
            );
        } else {
            assert!(warnings.is_empty(), "{warnings:?}");
        }
    }
}

#[test]
fn reused_add_writes_nothing_and_has_no_at() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let args = ["add", "Once", "--source", "S"];
    let first = add_with_env(&env, &dir, &[("CLAUDE_CODE_SESSION_ID", "A")], &args);
    assert_eq!(first["action"], "created");
    let path = dir.join(format!("tasks/{}.md", first["id"].as_str().unwrap()));
    let before = std::fs::read(&path).unwrap();
    let second = add_with_env(&env, &dir, &[("CLAUDE_CODE_SESSION_ID", "B")], &args);
    assert_eq!(second["action"], "reused");
    assert!(second.get("at").is_none(), "{second}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let shown = env.json(&dir, &["show", first["id"].as_str().unwrap()])["task"].clone();
    let notes = shown["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["harness_session"], "claude-code:A");
}

#[test]
fn add_into_other_project_writes_creation_note() {
    let mut env = TestEnv::new();
    let here = env.init("sci");
    let other = env.init("oth");
    let out = add_with_env(
        &env,
        &here,
        &[("CLAUDE_CODE_SESSION_ID", "A")],
        &["add", "Elsewhere", "--project", "oth"],
    );
    let task = env.json(&other, &["show", out["id"].as_str().unwrap()])["task"].clone();
    let notes = task["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["text"], "created");
    assert_eq!(notes[0]["by"], "add");
    assert_eq!(notes[0]["harness_session"], "claude-code:A");
    assert_eq!(notes[0]["at"], out["at"]);
}

#[test]
fn add_records_origin_on_field_and_creation_note() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let out = run_ok(
        &env,
        &dir,
        &[],
        &[
            "add",
            "Asked",
            "--origin",
            "user",
            "--origin-session",
            "claude-code:old",
        ],
    );
    let task = shown_task(&env, &dir, out["id"].as_str().unwrap());
    assert_eq!(task["origin"], "user");
    assert_eq!(task["notes"][0]["origin"], "user");
    assert_eq!(task["notes"][0]["origin_session"], "claude-code:old");

    let out = run_ok(&env, &dir, &[], &["add", "Plain"]);
    let task = shown_task(&env, &dir, out["id"].as_str().unwrap());
    assert!(!task.to_string().contains("origin"), "{task}");
}

#[test]
fn bad_origin_inputs_are_refused_before_writing() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let err = env.usage(&dir, &["add", "T", "--origin", "maybe"]);
    assert!(err.contains("--origin") && err.contains("maybe"), "{err}");
    assert_eq!(
        env.fail(&dir, &["add", "T", "--origin-session", "slack:x"]),
        "validation"
    );
    assert_eq!(
        env.fail(
            &dir,
            &[
                "feedback",
                "--project",
                "sci",
                "Bad origin session",
                "--category",
                "gap",
                "--origin-session",
                "slack:x"
            ]
        ),
        "validation"
    );
    assert_eq!(
        std::fs::read_dir(dir.join("tasks"))
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "md")
            })
            .count(),
        0
    );

    let id = id_of(env.json(&dir, &["add", "Valid"]));
    for flag in ["--origin=user", "--no-origin"] {
        let err = env.usage(&dir, &["edit", &id, "--editor", flag]);
        assert!(err.contains("--editor"), "{err}");
    }

    let path = dir.join(format!("tasks/{id}.md"));
    let original = std::fs::read_to_string(&path).unwrap();
    for bad in [
        original.replace("tags: []\n", "tags: []\norigin: maybe\n"),
        format!("{original}  provenance: {{\"origin\":\"maybe\"}}\n"),
        format!("{original}  provenance: {{\"origin_session\":\"slack:x\"}}\n"),
    ] {
        std::fs::write(&path, &bad).unwrap();
        let out = env.cmd(&dir).args(["check"]).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{bad}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["errors"][0]["kind"], "parse", "{report}");
    }
    std::fs::write(&path, original).unwrap();
}

#[test]
fn origin_session_accepts_agy_keys() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T", "--origin-session", "agy:x"]));
    let task = shown_task(&env, &dir, &id);
    assert_eq!(task["notes"][0]["origin_session"], "agy:x");

    add_with_env(
        &env,
        &dir,
        &[("ANTIGRAVITY_CONVERSATION_ID", "c1")],
        &["note", &id, "x", "--stamp"],
    );
    let task = shown_task(&env, &dir, &id);
    let notes = task["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[1]["text"], "x");
    assert_eq!(notes[1]["harness_session"], "agy:c1");
    assert_eq!(
        notes[1]["harness_session_source"],
        "ANTIGRAVITY_CONVERSATION_ID"
    );
}

#[test]
fn recurrence_combines_origin_per_rule() {
    let (env, target, reporter) = feedback_env();
    let file = |extra: &[&str]| {
        let mut args = vec![
            "feedback",
            "--project",
            "tasks",
            "combine me",
            "--category",
            "gap",
        ];
        args.extend_from_slice(extra);
        run_ok(&env, &reporter, &[], &args)
    };
    let origin_of = |id: &str| shown_task(&env, &target, id).get("origin").cloned();
    let id = file(&["--origin", "user"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(origin_of(&id), Some("user".into()));
    let out = file(&["--recur", &id]);
    assert_eq!(
        origin_of(&id),
        Some("user".into()),
        "absent occurrence keeps the field"
    );
    assert!(
        !out["warnings"].to_string().contains("origin unchanged"),
        "{out}"
    );
    file(&["--recur", &id, "--origin", "agent"]);
    assert_eq!(origin_of(&id), Some("mixed".into()));
    file(&["--recur", &id, "--origin", "user"]);
    assert_eq!(origin_of(&id), Some("mixed".into()));

    let same = file(&["--new", "--origin", "agent"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    file(&["--recur", &same, "--origin", "agent"]);
    assert_eq!(origin_of(&same), Some("agent".into()));

    let bare = file(&["--new"])["id"].as_str().unwrap().to_string();
    let out = file(&[
        "--recur",
        &bare,
        "--origin",
        "user",
        "--origin-session",
        "codex:old",
    ]);
    assert_eq!(origin_of(&bare), None);
    let expected = format!(
        "origin unchanged: {bare} has no recorded origin and this occurrence says user; the owner's scope pass can set it with `tasks edit {bare} --origin` once its occurrences are read"
    );
    let warnings: Vec<&str> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap())
        .filter(|w| w.starts_with("origin unchanged"))
        .collect();
    assert_eq!(warnings, [expected.as_str()], "{out}");
    let task = shown_task(&env, &target, &bare);
    let note = task["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["text"].as_str().unwrap().starts_with("feedback from"))
        .unwrap();
    assert_eq!(note["origin"], "user");
    assert_eq!(note["origin_session"], "codex:old");
}

#[test]
fn correction_supersedes_a_mistaken_label() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = run_ok(&env, &dir, &[], &["add", "Mislabelled", "--origin", "user"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["edit", &id, "--origin", "agent"]);
    let task = shown_task(&env, &dir, &id);
    assert_eq!(task["origin"], "agent");
    assert_eq!(task["notes"][0]["origin"], "user");
    env.json(&dir, &["edit", &id, "--no-origin"]);
    let task = shown_task(&env, &dir, &id);
    assert!(task.get("origin").is_none(), "{task}");
    assert_eq!(task["notes"][0]["origin"], "user");
    assert_eq!(task["notes"].as_array().unwrap().len(), 1);
    let err = env.usage(&dir, &["edit", &id, "--origin", "user", "--no-origin"]);
    assert!(err.contains("origin"), "{err}");
}

#[test]
fn origin_filter_selects_and_none_means_unknown() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for (title, origin) in [("U", Some("user")), ("M", Some("mixed")), ("N", None)] {
        let mut args = vec!["add", title];
        if let Some(origin) = origin {
            args.extend(["--origin", origin]);
        }
        run_ok(&env, &dir, &[], &args);
    }
    let count = |cmd: &str, extra: &[&str]| {
        let mut args = vec![cmd];
        args.extend_from_slice(extra);
        let value = env.json(&dir, &args);
        value["tasks"].as_array().expect("tasks array").len()
    };
    assert_eq!(count("list", &["--origin", "user"]), 1);
    assert_eq!(count("list", &["--origin", "user", "--origin", "mixed"]), 2);
    assert_eq!(count("list", &["--origin", "none"]), 1);
    assert_eq!(count("list", &["--origin", "agent"]), 0);
    assert_eq!(count("ready", &["--origin", "mixed"]), 1);
    assert_eq!(count("search", &["U", "--origin", "user"]), 1);
    assert_eq!(count("search", &["U", "--origin", "mixed"]), 0);
}

#[test]
fn origin_filter_spans_projects() {
    let mut env = TestEnv::new();
    let a = env.init("aaa");
    let b = env.init("bbb");
    run_ok(&env, &a, &[], &["add", "A one", "--origin", "user"]);
    run_ok(&env, &b, &[], &["add", "B one", "--origin", "user"]);
    run_ok(&env, &b, &[], &["add", "B two", "--origin", "agent"]);
    let c = env.init("ccc");
    let c1 = run_ok(&env, &c, &[], &["add", "C one"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c2 = run_ok(&env, &c, &[], &["add", "C two"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let listed = env.json(&a, &["list", "--all-projects", "--origin", "user"]);
    assert_eq!(listed["tasks"].as_array().unwrap().len(), 2, "{listed}");
    let none = env.json(&a, &["list", "--all-projects", "--origin", "none"]);
    let mut ids: Vec<&str> = none["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    ids.sort();
    let mut expected = vec![c1.as_str(), c2.as_str()];
    expected.sort();
    assert_eq!(ids, expected, "{none}");
}

#[test]
fn origin_survives_unknown_identity() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let no_id = run_ok(
        &env,
        &dir,
        &[],
        &[
            "add",
            "No identity",
            "--tldr",
            "No identity",
            "--origin",
            "user",
            "--origin-session",
            "codex:old",
        ],
    );
    assert!(no_id["warnings"].as_array().unwrap().is_empty(), "{no_id}");
    let task = shown_task(&env, &dir, no_id["id"].as_str().unwrap());
    assert_eq!(task["origin"], "user");
    assert_eq!(task["notes"][0]["origin"], "user");
    assert_eq!(task["notes"][0]["origin_session"], "codex:old");
    assert!(task["notes"][0].get("harness_session").is_none());

    let out = run_ok(
        &env,
        &dir,
        &[
            ("CLAUDE_CODE_SESSION_ID", "secret-a"),
            ("CODEX_THREAD_ID", "secret-b"),
        ],
        &[
            "add",
            "Conflicted",
            "--tldr",
            "Conflicted",
            "--origin",
            "agent",
            "--origin-session",
            "codex:old",
        ],
    );
    assert!(
        out["warnings"].to_string().contains("CODEX_THREAD_ID"),
        "{out}"
    );
    assert!(!out["warnings"].to_string().contains("secret"), "{out}");
    let task = shown_task(&env, &dir, out["id"].as_str().unwrap());
    assert_eq!(task["origin"], "agent");
    assert_eq!(task["notes"][0]["origin"], "agent");
    assert_eq!(task["notes"][0]["origin_session"], "codex:old");
    assert!(task["notes"][0].get("harness_session").is_none());
}

#[test]
fn editor_preserves_occurrence_keys() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = run_ok(
        &env,
        &dir,
        &[("CLAUDE_CODE_SESSION_ID", "A")],
        &[
            "add",
            "Edited",
            "--origin",
            "user",
            "--origin-session",
            "codex:old",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let before = shown_task(&env, &dir, &id)["notes"].clone();
    let notes_bytes = || {
        let raw = std::fs::read_to_string(dir.join(format!("tasks/{id}.md"))).unwrap();
        let at = raw.find("\n## Notes\n").expect(&raw);
        assert!(raw[at..].contains("provenance:"), "{raw}");
        raw[at..].to_string()
    };
    let bytes_before = notes_bytes();
    let editor = editor_script(&dir, "sed -i 's/^priority: 2/priority: 1/' \"$1\"");
    env.cmd(&dir)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    let task = shown_task(&env, &dir, &id);
    assert_eq!(task["priority"], 1);
    assert_eq!(task["notes"], before);
    assert_eq!(notes_bytes(), bytes_before);

    let tamper = editor_script(
        &dir,
        "sed -i 's/\"origin\":\"user\"/\"origin\":\"agent\"/; s/codex:old/codex:new/' \"$1\"",
    );
    let out = env
        .cmd(&dir)
        .env("EDITOR", &tamper)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "validation", "{err}");
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("notes are append-only"),
        "{err}"
    );
    assert_eq!(shown_task(&env, &dir, &id)["notes"], before);
    assert_eq!(notes_bytes(), bytes_before);
}
