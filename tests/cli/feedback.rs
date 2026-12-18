//! End-to-end CLI tests for `feedback` filing, recurrence, and target acceptance.

use crate::cli_env::{add_with_env, claim_worktree, stale_detail, stamp, write_dictionary};
use crate::common;
use crate::common::{
    REAP, TestEnv, accept_feedback, alias_registry, as_agent, feedback_env, git, hold_project_lock,
    id_of, owners_env, reap, wait_bounded,
};
use std::time::Duration;

/// The invalid `[feedback]` tables, as TOML text after the `prefix` line. ops's
/// `tests/test_ops_projects.py` (`INVALID_FEEDBACK`) carries the same list: the two
/// readers must refuse exactly the same configs (Task 6).
const INVALID_FEEDBACK: [(&str, &str); 11] = [
    ("[feedback]\n", "missing scope"),
    ("[feedback]\nscope = \"\"\n", "empty scope"),
    ("[feedback]\nscope = \"   \"\n", "blank scope"),
    ("[feedback]\nscope = \"a\\nb\"\n", "line feed"),
    ("[feedback]\nscope = \"a\\rb\"\n", "carriage return"),
    ("[feedback]\nscope = \"a\\tb\"\n", "tab"),
    ("[feedback]\nscope = \"a\\u001fb\"\n", "unit separator"),
    ("[feedback]\nscope = 3\n", "not a string"),
    ("[feedback]\nscop = \"Owns x.\"\n", "misspelled key"),
    (
        "[feedback]\nscope = \"Owns x.\"\nextra = 1\n",
        "unknown key",
    ),
    ("feedback = \"Owns x.\"\n", "not a table"),
];

#[test]
fn a_feedback_table_needs_a_one_line_scope_and_no_other_keys() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let config = sci.join("tasks/.config.toml");
    for (table, why) in INVALID_FEEDBACK {
        std::fs::write(&config, format!("prefix = \"sci\"\n\n{table}")).unwrap();
        assert_eq!(env.fail(&sci, &["list"]), "config", "{why}");
    }
    // Non-ASCII text and inner spaces are fine; only control characters and blankness are not.
    std::fs::write(
        &config,
        "prefix = \"sci\"\n\n[feedback]\nscope = \"Owns x \u{2014} and y.\"\n",
    )
    .unwrap();
    env.json(&sci, &["list"]);
}

#[test]
fn feedback_creates_an_idea_in_the_registered_tasks_project() {
    let (env, target, reporter) = feedback_env();
    let out = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects a spec outside the roots",
            "--category",
            "friction",
            "-b",
            "expected a hint naming the configured roots",
        ],
    );
    assert_eq!(out["action"], "created");
    let id = out["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("tasks-"), "{id}");
    let path = out["path"].as_str().unwrap();
    assert!(std::path::Path::new(path).is_file());
    assert!(path.starts_with(target.to_str().unwrap()), "{path}");
    let warnings = out["warnings"].as_array().unwrap();
    assert!(
        warnings[0].as_str().unwrap().contains("uncommitted"),
        "{out}"
    );

    let shown = env.json(&target, &["show", &id]);
    assert_eq!(shown["task"]["status"], "idea");
    assert_eq!(
        shown["task"]["title"],
        "check rejects a spec outside the roots"
    );
    assert_eq!(
        shown["task"]["body"],
        "expected a hint naming the configured roots"
    );
    assert_eq!(shown["task"]["priority"], 2);
    assert_eq!(shown["task"]["size"], serde_json::Value::Null);
    assert_eq!(
        shown["task"]["tags"],
        serde_json::json!(["feedback", "friction", "from:sci"])
    );
    assert_eq!(
        env.json(&reporter, &["ready"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    let out = env.json(
        &target,
        &[
            "feedback",
            "--project",
            "tasks",
            "prime is fast",
            "--category",
            "positive",
        ],
    );
    let shown = env.json(&target, &["show", out["id"].as_str().unwrap()]);
    assert_eq!(shown["task"]["tags"][2], "from:tasks");

    let out = env
        .cmd(&target)
        .args([
            "--pretty",
            "feedback",
            "--project",
            "tasks",
            "pretty check",
            "--category",
            "idea",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("created tasks-"));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("── warnings (") && stderr.contains("uncommitted"),
        "{stderr}"
    );
}

#[test]
fn feedback_fails_early_without_a_target_or_a_reporter() {
    let mut env = TestEnv::new();
    let reporter = env.init("sci");
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap"
            ]
        ),
        "config"
    );
    let target = env.init("tasks");
    std::fs::remove_file(target.join("tasks/.config.toml")).unwrap();
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap"
            ]
        ),
        "records_unpaired"
    );
    assert!(
        std::fs::read_dir(target.join("tasks"))
            .unwrap()
            .next()
            .is_none()
    );
    std::fs::write(target.join("tasks/.config.toml"), "prefix = \"other\"\n").unwrap();
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap"
            ]
        ),
        "config",
        "a registry entry pointing at a project with another prefix is refused"
    );
    let err = env.usage(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "probe summary",
            "--category",
            "rant",
        ],
    );
    assert!(err.contains("--category") && err.contains("rant"), "{err}");
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap",
                "-b",
                "a\n## Notes\nb"
            ]
        ),
        "validation"
    );
}

#[test]
fn feedback_outside_every_project_reports_as_unregistered() {
    let (mut env, target, _reporter) = feedback_env();
    let zz = env.init("zz");
    common::declare_retired(&zz, None);
    let nowhere = tempfile::tempdir().unwrap();
    let file = |summary: &str, extra: &[&str]| {
        let mut args = vec![
            "feedback",
            "--project",
            "tasks",
            summary,
            "--category",
            "gap",
            "--tldr",
            summary,
        ];
        args.extend_from_slice(extra);
        env.json(nowhere.path(), &args)
    };
    let out = file(
        "hook output names no remedy",
        &["-b", "seen from a scratch clone"],
    );
    assert_eq!(out["action"], "created", "{out}");
    let id = out["id"].as_str().unwrap().to_string();
    assert!(
        out["path"]
            .as_str()
            .unwrap()
            .starts_with(target.to_str().unwrap()),
        "{out}"
    );
    let shown = env.json(&target, &["show", &id]);
    assert_eq!(
        shown["task"]["tags"],
        serde_json::json!(["feedback", "gap", "from:unregistered"])
    );
    assert_eq!(shown["task"]["body"], "seen from a scratch clone");

    // The tag is one feedback writes, so a project with a tag dictionary holds it defined.
    let config = target.join("tasks/.config.toml");
    let mut text = format!(
        "color = \"#123456\"\n{}",
        std::fs::read_to_string(&config).unwrap()
    );
    text.push_str("\n[tags]\nunrelated = \"a tag the dictionary defines\"\n");
    std::fs::write(&config, text).unwrap();
    let out = env.cmd(&target).arg("check").output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    // Recurrence names the reporter the same way, in its note and its tags.
    let again = file("hook output names no remedy", &[]);
    assert_eq!(again["action"], "recurred", "{again}");
    assert_eq!(again["id"], id.as_str());
    let shown = env.json(&target, &["show", &id]);
    let notes: Vec<String> = shown["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["text"].as_str().unwrap().to_string())
        .collect();
    assert!(
        notes.contains(&"feedback from unregistered: hook output names no remedy".to_string()),
        "{notes:?}"
    );
    let explicit = file("another report", &["--recur", &id]);
    assert_eq!(explicit["action"], "recurred", "{explicit}");

    // A bare suffix still names a task in the current project, and there is none here.
    let hex = id.strip_prefix("tasks-").unwrap();
    assert_eq!(
        env.fail(
            nowhere.path(),
            &[
                "feedback",
                "--project",
                "tasks",
                "x report",
                "--category",
                "gap",
                "--recur",
                hex
            ]
        ),
        "invalid_id"
    );
    // A retired target is refused as it is from inside a project.
    assert_eq!(
        env.fail(
            nowhere.path(),
            &[
                "feedback",
                "--project",
                "zz",
                "probe summary",
                "--category",
                "gap"
            ]
        ),
        "retired_project"
    );
    // Input is judged before any project is opened, so a bad summary is reported the same
    // way from both places even when the target is not registered.
    for dir in [nowhere.path(), target.as_path()] {
        assert_eq!(
            env.fail(
                dir,
                &[
                    "feedback",
                    "--project",
                    "nosuch",
                    "x y",
                    "--category",
                    "gap"
                ]
            ),
            "validation",
            "{dir:?}"
        );
    }
    // A checkout whose config cannot be read is an error, never unregistered.
    let broken = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(broken.path().join("tasks")).unwrap();
    std::fs::write(broken.path().join("tasks/.config.toml"), "prefix = [\n").unwrap();
    assert_eq!(
        env.fail(
            broken.path(),
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap"
            ]
        ),
        "config"
    );
    // Bad input is judged first there too.
    assert_eq!(
        env.fail(
            broken.path(),
            &["feedback", "--project", "tasks", "x y", "--category", "gap"]
        ),
        "validation"
    );
}

#[test]
fn feedback_recurs_on_exact_titles_and_refuses_to_guess_on_similar_ones() {
    let (mut env, target, reporter) = feedback_env();
    let other = env.init("mnd");
    let first = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing spec",
            "--category",
            "friction",
        ],
    );
    let id = first["id"].as_str().unwrap().to_string();

    let again = env.json(
        &other,
        &[
            "feedback",
            "--project",
            "tasks",
            "Check rejects MISSING spec!",
            "--category",
            "gap",
            "-b",
            "same here",
        ],
    );
    assert_eq!(again["action"], "recurred");
    assert_eq!(again["id"], id);
    let shown = env.json(&target, &["show", &id]);
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 3, "{shown}");
    assert_eq!(notes[0]["text"], "created");
    assert_eq!(
        notes[1]["text"],
        "feedback from mnd: Check rejects MISSING spec!"
    );
    assert_eq!(notes[2]["text"], "detail from mnd: same here");
    assert_eq!(
        notes[1]["by"], "feedback",
        "never the reporter's owner name"
    );
    assert_eq!(notes[2]["by"], "feedback");
    assert_eq!(
        shown["task"]["tags"],
        serde_json::json!(["feedback", "friction", "from:sci", "from:mnd", "gap"])
    );
    let files = std::fs::read_dir(target.join("tasks")).unwrap().count();
    assert_eq!(files, 2, "config plus one task file");

    // three shared tokens of six is below the threshold: a new entry, no ambiguity
    let below = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects a missing plan file",
            "--category",
            "friction",
        ],
    );
    assert_eq!(below["action"], "created");

    let entries = || std::fs::read_dir(target.join("tasks")).unwrap().count();
    let before = entries();
    let out = env
        .cmd(&reporter)
        .args([
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "ambiguous");
    assert!(
        err["error"]["detail"].as_str().unwrap().contains(&id),
        "{err}"
    );
    assert_eq!(entries(), before, "an ambiguous request writes nothing");

    let forced = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
            "--new",
        ],
    );
    assert_eq!(forced["action"], "created");
    assert_ne!(forced["id"], id);

    // a single exact title recurs on its own; once --new has made a second one, an
    // automatic report must ask rather than pick the lower id
    let auto = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
        ],
    );
    assert_eq!(auto["action"], "recurred");
    assert_eq!(auto["id"], forced["id"]);
    let twin = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
            "--new",
        ],
    );
    assert_eq!(twin["action"], "created");
    let out = env
        .cmd(&reporter)
        .args([
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "ambiguous");
    let detail = err["error"]["detail"].as_str().unwrap();
    assert!(detail.contains(forced["id"].as_str().unwrap()), "{detail}");
    assert!(detail.contains(twin["id"].as_str().unwrap()), "{detail}");

    let explicit = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
            "--recur",
            &id,
        ],
    );
    assert_eq!(explicit["action"], "recurred");
    assert_eq!(explicit["id"], id);

    // explicit requests do not scan the target, so an unrelated malformed file there
    // blocks neither --recur nor --new (it would fail an automatic report's scan)
    std::fs::write(target.join("tasks/tasks-bad.md"), "nope").unwrap();
    let again = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing plan",
            "--category",
            "friction",
            "--recur",
            &id,
        ],
    );
    assert_eq!(again["action"], "recurred");
    let isolated = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "isolated new entry",
            "--category",
            "gap",
            "--new",
        ],
    );
    assert_eq!(isolated["action"], "created");
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "another automatic report",
                "--category",
                "gap"
            ]
        ),
        "parse"
    );
    std::fs::remove_file(target.join("tasks/tasks-bad.md")).unwrap();

    let unrelated = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "prime output is delightful",
            "--category",
            "positive",
        ],
    );
    assert_eq!(unrelated["action"], "created");
    let unrelated_id = unrelated["id"].as_str().unwrap().to_string();

    // a closed feedback entry is neither matched automatically nor accepted by --recur
    env.json(&target, &["done", &unrelated_id, "triaged"]);
    let refiled = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "prime output is delightful",
            "--category",
            "positive",
        ],
    );
    assert_eq!(refiled["action"], "created");
    assert_ne!(refiled["id"], unrelated_id);
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap",
                "--recur",
                &unrelated_id
            ]
        ),
        "validation"
    );

    // a summary with no usable tokens can match nothing and is refused outright, before
    // the target is even looked up; every other summary in these tests has tokens so that
    // the assertion it carries fails for its own reason and not for this one
    assert_eq!(
        env.fail(
            &reporter,
            &["feedback", "--project", "tasks", "a !", "--category", "gap"]
        ),
        "validation"
    );

    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap",
                "--recur",
                "tasks-ffffff"
            ]
        ),
        "validation"
    );
    let plain = id_of(env.json(&target, &["add", "Not feedback"]));
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap",
                "--recur",
                &plain
            ]
        ),
        "validation"
    );
    assert_eq!(
        env.fail(
            &reporter,
            &[
                "feedback",
                "--project",
                "tasks",
                "probe summary",
                "--category",
                "gap",
                "--recur",
                &id,
                "-b",
                "two\nlines"
            ]
        ),
        "validation"
    );
}

#[test]
fn feedback_refuses_a_multiline_body_on_recurrence_and_names_the_flag() {
    let (mut env, target, reporter) = feedback_env();
    let other = env.init("mnd");
    let first = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "check rejects missing spec",
            "--category",
            "friction",
        ],
    );
    let id = first["id"].as_str().unwrap().to_string();
    let path = first["path"].as_str().unwrap().to_string();

    // An automatic exact-title match refuses the multiline body with a message that
    // names --body and explains the single-line note, and writes nothing.
    let before = std::fs::read(&path).unwrap();
    let out = env
        .cmd(&other)
        .args([
            "feedback",
            "--project",
            "tasks",
            "Check rejects MISSING spec!",
            "--category",
            "gap",
            "-b",
            "line one\nline two",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "validation", "{err}");
    let detail = err["error"]["detail"].as_str().unwrap();
    assert!(detail.contains("--body"), "{detail}");
    assert!(detail.contains("single line"), "{detail}");
    assert_eq!(std::fs::read(&path).unwrap(), before, "target unchanged");

    // An explicit --recur refuses with the same actionable message.
    let out = env
        .cmd(&other)
        .args([
            "feedback",
            "--project",
            "tasks",
            "a different summary entirely",
            "--category",
            "gap",
            "--recur",
            &id,
            "-b",
            "line one\nline two",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "validation", "{err}");
    assert!(err["error"]["detail"].as_str().unwrap().contains("--body"));
    assert_eq!(std::fs::read(&path).unwrap(), before, "target unchanged");

    // A single-line body still recurs; a multiline body still creates.
    let recurred = env.json(
        &other,
        &[
            "feedback",
            "--project",
            "tasks",
            "Check rejects MISSING spec!",
            "--category",
            "gap",
            "-b",
            "one line here",
        ],
    );
    assert_eq!(recurred["action"], "recurred");
    let shown = env.json(&target, &["show", &id]);
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(
        notes.last().unwrap()["text"],
        "detail from mnd: one line here"
    );

    let multiline = env.json(
        &other,
        &[
            "feedback",
            "--project",
            "tasks",
            "multiline bodies still create",
            "--category",
            "gap",
            "-b",
            "line one\nline two",
        ],
    );
    assert_eq!(multiline["action"], "created");
    let shown = env.json(&target, &["show", multiline["id"].as_str().unwrap()]);
    assert_eq!(shown["task"]["body"], "line one\nline two");
}

#[test]
fn feedback_recurrence_serializes_against_concurrent_recurrences() {
    let (env, target, reporter) = feedback_env();
    let id = env.json(
        &reporter,
        &[
            "feedback",
            "--project",
            "tasks",
            "the thing is slow",
            "--category",
            "friction",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();

    let held = hold_project_lock(&env, "tasks");
    let mut children = Vec::new();
    for n in 0..4 {
        // Include source == target: taking its lock twice would deadlock.
        let source = if n % 2 == 0 { &reporter } else { &target };
        let mut cmd = env.raw(source);
        cmd.args([
            "feedback",
            "--project",
            "tasks",
            "the thing is slow",
            "--category",
            "friction",
            "--recur",
            &id,
            "-b",
            &format!("detail {n}"),
        ]);
        children.push(cmd.spawn().unwrap());
    }
    std::thread::sleep(Duration::from_millis(300));
    // Timing heuristic: a heavily loaded unlocked writer can also remain unfinished.
    let blocked: Vec<_> = children.iter_mut().map(|c| c.try_wait()).collect();
    drop(held);
    let reaped: Vec<_> = children.into_iter().map(|c| reap(c, REAP)).collect();
    assert!(
        blocked.into_iter().all(|r| r.unwrap().is_none()),
        "feedback must wait on the target mutation lock"
    );
    assert!(reaped.iter().all(Option::is_some), "feedback never exited");
    for out in reaped.into_iter().flatten() {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let raw = std::fs::read_to_string(target.join(format!("tasks/{id}.md"))).unwrap();
    for n in 0..4 {
        assert!(
            raw.contains(&format!("detail {n}")),
            "update {n} was lost: {raw}"
        );
    }
}

#[test]
fn feedback_lands_in_the_owner_named_by_project() {
    let (env, ai, ops, sci) = owners_env();
    let summary = "the guard blocks a clean commit";
    for (owner, root) in [("ai", &ai), ("ops", &ops)] {
        let out = env.json(
            &sci,
            &[
                "feedback",
                "--project",
                owner,
                summary,
                "--category",
                "friction",
            ],
        );
        // the same summary in another owner is not a match: each owner triages its own
        assert_eq!(out["action"], "created", "{out}");
        let id = out["id"].as_str().unwrap();
        assert!(id.starts_with(&format!("{owner}-")), "{id}");
        assert!(
            out["path"]
                .as_str()
                .unwrap()
                .starts_with(root.to_str().unwrap()),
            "{out}"
        );
        let shown = env.json(root, &["show", id]);
        assert_eq!(
            shown["task"]["tags"],
            serde_json::json!(["feedback", "friction", "from:sci"])
        );
    }
    let again = env.json(
        &sci,
        &[
            "feedback",
            "--project",
            "ops",
            summary,
            "--category",
            "friction",
        ],
    );
    assert_eq!(again["action"], "recurred");
    assert!(again["id"].as_str().unwrap().starts_with("ops-"), "{again}");
}

#[test]
fn feedback_accepts_every_registered_unretired_project_by_default() {
    let (mut env, ai, _ops, sci) = owners_env();
    let dots = env.init("dots");
    write_dictionary(&dots, "dots", &[("shell", "Shell config.")]);
    common::configure_color(&dots);

    for (owner, root) in [("dots", &dots), ("ai", &ai)] {
        let out = env.json(
            &sci,
            &[
                "feedback",
                "--project",
                owner,
                "x is slow",
                "--category",
                "friction",
                "--tldr",
                "Slow operation",
            ],
        );
        assert_eq!(out["action"], "created", "{out}");
        let id = out["id"].as_str().unwrap();
        assert!(id.starts_with(&format!("{owner}-")), "{id}");
        let shown = env.json(root, &["show", id]);
        assert_eq!(
            shown["task"]["tags"],
            serde_json::json!(["feedback", "friction", "from:sci"])
        );
    }
    let clean = env.check(&dots);
    assert!(clean["warnings"].as_array().unwrap().is_empty(), "{clean}");

    let retired = env.init("ret");
    common::declare_retired(&retired, None);
    assert_eq!(
        env.fail(
            &sci,
            &[
                "feedback",
                "--project",
                "ret",
                "x is slow",
                "--category",
                "gap"
            ]
        ),
        "retired_project"
    );

    assert_eq!(
        env.fail(
            &sci,
            &[
                "feedback",
                "--project",
                "zzz",
                "x is slow",
                "--category",
                "gap"
            ]
        ),
        "config"
    );
    let usage = env.usage(&sci, &["feedback", "x is slow", "--category", "gap"]);
    assert!(usage.contains("--project"), "{usage}");
}

// A permission error reading an unrelated project's config must not break completion of
// the remaining accepting projects.
#[test]
fn feedback_lists_a_permission_denied_owner_as_unreadable_not_dropped() {
    let (mut env, _ai, _ops, sci) = owners_env();
    let locked = env.init("lck");
    let mut perms = std::fs::metadata(locked.join("tasks"))
        .unwrap()
        .permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o000);
    std::fs::set_permissions(locked.join("tasks"), perms.clone()).unwrap();
    let owners = env.complete(&sci, "bash", 3, &["tasks", "feedback", "--project", ""]);
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(locked.join("tasks"), perms).unwrap();
    assert_eq!(owners, ["ai", "ops", "sci"]);
}

#[test]
fn feedback_rechecks_acceptance_after_waiting_for_the_target_lock() {
    for recur in [false, true] {
        let (env, target, source) = feedback_env();
        let original = env.json(
            &source,
            &[
                "feedback",
                "--project",
                "tasks",
                "Original report",
                "--category",
                "gap",
                "--new",
            ],
        );
        let id = original["id"].as_str().unwrap().to_string();
        let original_raw = env.read(&target, &format!("tasks/{id}.md"));
        let listing = || {
            let mut names: Vec<_> = std::fs::read_dir(target.join("tasks"))
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            names.sort();
            names
        };
        let before = listing();

        let held = hold_project_lock(&env, "tasks");
        let mut command = env.raw(&source);
        command.args([
            "feedback",
            "--project",
            "tasks",
            "Another report",
            "--category",
            "gap",
        ]);
        if recur {
            command.args(["--recur", &id]);
        } else {
            command.arg("--new");
        }
        let mut child = command.spawn().unwrap();
        let blocked = !wait_bounded(&mut child, Duration::from_millis(300));
        // The owner retires while the report waits for its lock; same prefix, same root.
        common::declare_retired(&target, None);
        drop(held);
        let out = reap(child, REAP).unwrap();

        assert!(blocked, "feedback ignored the target lock");
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "retired_project", "{error}");
        assert_eq!(listing(), before, "recur={recur}: no file created");
        assert_eq!(
            env.read(&target, &format!("tasks/{id}.md")),
            original_raw,
            "recur={recur}: no note appended"
        );
    }
}

#[test]
fn feedback_recur_must_name_open_feedback_in_the_chosen_owner() {
    let (env, _ai, _ops, sci) = owners_env();
    let filed = env.json(
        &sci,
        &[
            "feedback",
            "--project",
            "ai",
            "skill says x",
            "--category",
            "gap",
        ],
    );
    let id = filed["id"].as_str().unwrap();
    assert_eq!(
        env.fail(
            &sci,
            &[
                "feedback",
                "--project",
                "ops",
                "skill says x",
                "--category",
                "gap",
                "--recur",
                id
            ]
        ),
        "validation"
    );
    let joined = env.json(
        &sci,
        &[
            "feedback",
            "--project",
            "ai",
            "skill says x again",
            "--category",
            "gap",
            "--recur",
            id,
        ],
    );
    assert_eq!(joined["action"], "recurred");
}

#[test]
fn feedback_create_and_recur_revalidate_only_the_registered_target() {
    for recur in [false, true] {
        let (env, target, source) = feedback_env();
        let original = env.json(
            &source,
            &[
                "feedback",
                "--project",
                "tasks",
                "Original report",
                "--category",
                "gap",
                "--new",
            ],
        );
        let id = original["id"].as_str().unwrap();
        let original_raw = env.read(&target, &format!("tasks/{id}.md"));
        let source_held = hold_project_lock(&env, "sci");
        let held = hold_project_lock(&env, "tasks");
        let mut command = env.raw(&source);
        command.args([
            "feedback",
            "--project",
            "tasks",
            "Another report",
            "--category",
            "gap",
        ]);
        if recur {
            command.args(["--recur", id]);
        } else {
            command.arg("--new");
        }
        let mut child = command.spawn().unwrap();
        let blocked = !wait_bounded(&mut child, Duration::from_millis(300));
        let new_id = id.replacen("tasks-", "tracker-", 1);
        std::fs::write(
            target.join("tasks/.config.toml"),
            "prefix = \"tracker\"\n\n[feedback]\nscope = \"The tasks CLI.\"\n",
        )
        .unwrap();
        std::fs::rename(
            target.join(format!("tasks/{id}.md")),
            target.join(format!("tasks/{new_id}.md")),
        )
        .unwrap();
        std::fs::write(
            target.join(format!("tasks/{new_id}.md")),
            original_raw.replacen(id, &new_id, 1),
        )
        .unwrap();
        let path = env.home.path().join(".config/tasks/projects.toml");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("tasks = ", "tracker = ");
        std::fs::write(&path, text).unwrap();
        alias_registry(&env, "tasks", "tracker");
        drop(held);
        let out = reap(child, REAP);
        drop(source_held);
        assert!(blocked, "feedback ignored the target lock");
        let out = out.expect("feedback took the source lock or deadlocked");
        assert!(out.status.success(), "{out:?}");
        let output: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let result_id = output["id"].as_str().unwrap();
        assert!(result_id.starts_with("tracker-"), "{output}");
        let raw = env.read(&target, &format!("tasks/{result_id}.md"));
        assert!(raw.contains("from:sci"), "{raw}");
        if recur {
            assert!(raw.contains("feedback from sci: Another report"), "{raw}");
        }
        // Starting with the retired target name must also work.
        env.json(
            &source,
            &[
                "feedback",
                "--project",
                "tasks",
                "Third report",
                "--category",
                "gap",
                "--new",
            ],
        );
    }
}

#[test]
fn feedback_stamps_agent_from_the_variable_only() {
    let (env, _target, reporter) = feedback_env();
    let out: serde_json::Value = serde_json::from_slice(
        &env.cmd(&reporter)
            .args([
                "feedback",
                "--project",
                "tasks",
                "the flag is hard to find",
                "--category",
                "friction",
            ])
            .env("TASKS_AGENT", "claude-code/claude-opus-5")
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let id = out["id"].as_str().unwrap();
    assert_eq!(
        env.json(&reporter, &["show", id])["task"]["agent"],
        "claude-code/claude-opus-5"
    );
    // feedback has no --agent flag
    env.cmd(&reporter)
        .args([
            "feedback",
            "--project",
            "tasks",
            "x",
            "--category",
            "friction",
            "--agent",
            "codex",
        ])
        .assert()
        .code(2);
}

#[test]
fn a_feedback_recurrence_onto_a_copy_behind_the_owners_worktree_refuses_both_ways() {
    let mut env = TestEnv::new();
    let owner = env.init("own");
    accept_feedback(&owner, "the own tool");
    git(&owner, &["init", "-q", "-b", "main"]);
    let reporter = env.init("rep");
    let report = [
        "feedback",
        "--project",
        "own",
        "slow startup",
        "--category",
        "friction",
    ];
    let id = env.json(&reporter, &report)["id"]
        .as_str()
        .unwrap()
        .to_string();
    git(&owner, &["add", "-A"]);
    git(&owner, &["commit", "-qm", "seed"]);
    let side = owner.join("wt");
    git(
        &owner,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    stamp(&owner, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let file = format!("tasks/{id}.md");
    let before = env.read(&owner, &file);

    let mut explicit = report.to_vec();
    explicit.extend(["--recur", id.as_str()]);
    // The same title again is the automatic match; --recur names it outright.
    for args in [report.to_vec(), explicit] {
        let detail = stale_detail(&env, &reporter, &args);
        assert!(detail.contains(side.to_str().unwrap()), "{detail}");
        assert!(
            detail.ends_with("nothing was written. Rerun with --new to file a separate entry"),
            "{detail}"
        );
        assert_eq!(env.read(&owner, &file), before);
    }
}

#[test]
fn a_holders_feedback_recurrence_moves_the_claim_to_the_owners_checkout() {
    let mut env = TestEnv::new();
    let owner = env.init("own");
    accept_feedback(&owner, "the own tool");
    git(&owner, &["init", "-q", "-b", "main"]);
    let reporter = env.init("rep");
    let report = [
        "feedback",
        "--project",
        "own",
        "slow startup",
        "--category",
        "friction",
    ];
    let id = env.json(&reporter, &report)["id"]
        .as_str()
        .unwrap()
        .to_string();
    git(&owner, &["add", "-A"]);
    git(&owner, &["commit", "-qm", "seed"]);
    let side = owner.join("wt");
    git(
        &owner,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    as_agent(&env, &side, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(claim_worktree(&env, &side, &id), side.display().to_string());
    // The owner's main checkout holds the newer copy, so the recurrence may land there.
    stamp(&side, &id, "2026-09-01T00:00:00Z", "2026-09-05T09:00:00Z");
    stamp(&owner, &id, "2026-09-01T00:00:00Z", "2026-09-07T10:00:00Z");
    let mut explicit = report.to_vec();
    explicit.extend(["--recur", id.as_str()]);
    as_agent(&env, &reporter, "agent-a")
        .args(&explicit)
        .assert()
        .success();
    assert_eq!(
        claim_worktree(&env, &owner, &id),
        owner.display().to_string()
    );
}

#[test]
fn feedback_creation_and_recurrence_are_stamped_per_occurrence() {
    let (env, target, reporter) = feedback_env();
    let file = |session: &str, extra: &[&str]| {
        let mut args = vec![
            "feedback",
            "--project",
            "tasks",
            "recurring gap in output",
            "--category",
            "gap",
        ];
        args.extend_from_slice(extra);
        add_with_env(
            &env,
            &reporter,
            &[("CLAUDE_CODE_SESSION_ID", session)],
            &args,
        )
    };
    let created = file("A", &[]);
    assert_eq!(created["action"], "created");
    let id = created["id"].as_str().unwrap().to_string();
    let task = env.json(&target, &["show", &id])["task"].clone();
    let notes = task["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["text"], "created");
    assert_eq!(notes[0]["by"], "feedback");
    assert_eq!(notes[0]["harness_session"], "claude-code:A");
    assert_eq!(notes[0]["at"], created["at"]);
    assert_eq!(notes[0]["at"], task["created"]);

    let mut outs = Vec::new();
    for (idx, body) in ["first detail", "second detail"].into_iter().enumerate() {
        if idx > 0 {
            let sec = time::OffsetDateTime::now_utc().second();
            while time::OffsetDateTime::now_utc().second() == sec {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let out = file("B", &["--recur", &id, "-b", body]);
        assert_eq!(out["action"], "recurred");
        outs.push(out);
    }
    let task = env.json(&target, &["show", &id])["task"].clone();
    let notes = task["notes"].as_array().unwrap();
    let texts: Vec<&str> = notes.iter().map(|n| n["text"].as_str().unwrap()).collect();
    assert_eq!(
        texts,
        [
            "created",
            "feedback from sci: recurring gap in output",
            "detail from sci: first detail",
            "feedback from sci: recurring gap in output",
            "detail from sci: second detail",
        ]
    );
    let occurrences: Vec<_> = notes
        .iter()
        .filter(|n| n["text"].as_str().unwrap().starts_with("feedback from"))
        .collect();
    assert_eq!(occurrences.len(), outs.len());
    for (note, out) in occurrences.iter().zip(&outs) {
        assert_eq!(note["at"], out["at"]);
        assert_eq!(note["harness_session"], "claude-code:B");
    }
    assert_ne!(outs[0]["at"], outs[1]["at"]);
    for note in notes
        .iter()
        .filter(|n| n["text"].as_str().unwrap().starts_with("detail"))
    {
        assert_eq!(note["harness_session"], "claude-code:B");
        for key in ["root_session", "origin", "origin_session"] {
            assert!(note.get(key).is_none(), "{note}");
        }
    }
}

#[test]
fn feedback_outside_projects_writes_creation_note() {
    let (env, target, _reporter) = feedback_env();
    let nowhere = tempfile::tempdir().unwrap();
    let out = add_with_env(
        &env,
        nowhere.path(),
        &[("CODEX_THREAD_ID", "w"), ("CODEX_SESSION_ID", "r")],
        &[
            "feedback",
            "--project",
            "tasks",
            "scratch gap",
            "--category",
            "gap",
        ],
    );
    let task = env.json(&target, &["show", out["id"].as_str().unwrap()])["task"].clone();
    assert!(
        task["tags"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("from:unregistered")),
        "{task}"
    );
    let notes = task["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["text"], "created");
    assert_eq!(notes[0]["by"], "feedback");
    assert_eq!(notes[0]["harness_session"], "codex:w");
    assert_eq!(notes[0]["root_session"], "codex:r");
    assert_eq!(notes[0]["at"], out["at"]);
}
