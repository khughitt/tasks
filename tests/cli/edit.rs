//! End-to-end CLI tests for `edit`, interactive editor saves, `note`, `dep`, `graph`, and status stamps.

use crate::cli_env::{declare_needs, overview_value, write_project_color};
use crate::common;
use crate::common::{
    TestEnv, alias_registry, as_agent, editor_script, err_detail, err_kind, error_of, git, id_of,
    isolated_worktree, warnings_of, write_doc,
};

#[test]
fn note_stamp_carries_native_provenance_and_nothing_else() {
    let gate = "gate: implementing -> verifying";
    for (vars, expected) in [
        (
            &[("CLAUDE_CODE_SESSION_ID", "native-a")][..],
            Some(("claude-code:native-a", "CLAUDE_CODE_SESSION_ID")),
        ),
        (
            &[("CODEX_THREAD_ID", "native-a")][..],
            Some(("codex:native-a", "CODEX_THREAD_ID")),
        ),
        (
            &[
                ("CODEX_SESSION_ID", "native-a"),
                ("CODEX_THREAD_ID", "native-a"),
            ][..],
            Some(("codex:native-a", "CODEX_THREAD_ID")),
        ),
        (&[][..], None),
    ] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let id = id_of(env.json(&dir, &["add", "Gate", "--status", "todo"]));
        env.cmd(&dir)
            .env("TASKS_SESSION", "worker")
            .args(["start", &id])
            .assert()
            .success();
        let claims = ".local/state/tasks/claims/sci.toml";
        let before: toml::Value = toml::from_str(&env.read(env.home.path(), claims)).unwrap();
        for stamp in [false, true] {
            let mut cmd = env.cmd(&dir);
            cmd.env("TASKS_SESSION", "worker");
            for (name, value) in vars {
                cmd.env(name, value);
            }
            cmd.args(["note", &id, gate]);
            if stamp {
                cmd.arg("--stamp");
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            let warnings = v["warnings"].as_array().unwrap();
            assert_eq!(warnings.len(), usize::from(stamp), "{vars:?}");
            if stamp {
                assert!(
                    warnings[0]
                        .as_str()
                        .unwrap()
                        .contains("duplicate prior logical note 3")
                );
            }
        }
        let after: toml::Value = toml::from_str(&env.read(env.home.path(), claims)).unwrap();
        for field in ["session", "pid", "pid_start", "boot_id", "started"] {
            assert_eq!(
                before["claims"][&id].get(field),
                after["claims"][&id].get(field),
                "{field}"
            );
        }

        let shown = env.json(&dir, &["show", &id]);
        assert_eq!(shown["task"]["status"], "doing");
        assert_eq!(shown["claim"]["live"], true);
        let notes = shown["task"]["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 4, "created, started, plain, stamped");
        assert_eq!(notes[2]["text"], gate);
        assert_eq!(notes[3]["text"], gate);
        assert!(notes[2].get("harness_session").is_none(), "{vars:?}");
        let keys: Vec<&str> = notes[3]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        match expected {
            Some((key, source)) => {
                assert_eq!(notes[3]["harness_session"], key);
                assert_eq!(notes[3]["harness_session_source"], source);
                assert_eq!(
                    keys,
                    [
                        "at",
                        "by",
                        "harness_session",
                        "harness_session_source",
                        "text"
                    ]
                );
            }
            None => assert_eq!(keys, ["at", "by", "text"]),
        }

        let editor = editor_script(&dir, "true");
        env.cmd(&dir)
            .env("TASKS_SESSION", "worker")
            .env("EDITOR", &editor)
            .args(["edit", &id, "--editor"])
            .assert()
            .success();
        let edited = env.json(&dir, &["show", &id]);
        assert_eq!(edited["task"]["notes"], shown["task"]["notes"]);
        assert_eq!(edited["task"]["status"], "doing");
    }
}

#[test]
fn note_stdin_appends_in_order_with_one_record_commit() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    git(&dir, &["init", "-q", "-b", "main"]);
    let config = dir.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{text}\n[git]\ncommit = true\n")).unwrap();
    git(&dir, &["add", "tasks"]);
    git(&dir, &["commit", "-qm", "init"]);
    let id = id_of(env.json(&dir, &["add", "Batch"]));
    let read_git = |args: &[&str]| {
        let out = common::git_fixture::command(env.home.path(), &dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let before: u64 = read_git(&["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    let out = env
        .cmd(&dir)
        .args(["note", &id, "--stdin"])
        .write_stdin("first: café \t\r\nsecond\nfirst: café")
        .assert()
        .success()
        .get_output()
        .clone();
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result.as_object().unwrap().len(), 2);
    assert_eq!(result["id"], id);
    assert_eq!(result["warnings"].as_array().unwrap().len(), 1);
    assert!(
        result["warnings"][0]
            .as_str()
            .unwrap()
            .contains("duplicate prior logical note 2")
    );
    let shown = env.json(&dir, &["show", &id]);
    let notes = &shown["task"]["notes"].as_array().unwrap()[1..];
    assert_eq!(
        notes
            .iter()
            .map(|n| n["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["first: café", "second", "first: café"]
    );
    assert!(
        notes
            .iter()
            .all(|n| n["at"] == notes[0]["at"] && n.get("harness_session").is_none())
    );
    let after: u64 = read_git(&["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(after, before + 1);
    assert_eq!(read_git(&["status", "--porcelain"]), "");
    assert_eq!(
        read_git(&["show", &format!("HEAD:tasks/{id}.md")]),
        std::fs::read_to_string(dir.join(format!("tasks/{id}.md"))).unwrap()
    );
}

#[test]
fn note_stdin_invalid_input_leaves_the_record_unchanged() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Atomic", "--status", "idea"]));
    let path = dir.join(format!("tasks/{id}.md"));
    let before = std::fs::read(&path).unwrap();
    for (input, detail) in [
        (b"".as_slice(), "empty"),
        (b"\n", "line 1"),
        (b"first\n\nlast\n", "line 2"),
        (b"first\n \t\nlast\n", "line 2"),
        (b"first\nbad\rnote\n", "line 2"),
        (b"first\n\xff\n", "line 2"),
    ] {
        let out = env
            .cmd(&dir)
            .args([
                "note",
                &id,
                "--stdin",
                "--reviewed",
                "--awaiting-user",
                "--stamp",
            ])
            .write_stdin(input)
            .assert()
            .code(1)
            .get_output()
            .clone();
        assert_eq!(err_kind(&out), "validation");
        assert!(err_detail(&out).contains(detail), "{out:?}");
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}

#[test]
fn note_stdin_conflicts_with_text_and_text_is_otherwise_required() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Arguments"]));
    for args in [vec!["note", &id, "text", "--stdin"], vec!["note", &id]] {
        env.cmd(&dir)
            .args(args)
            .write_stdin("stdin note\n")
            .assert()
            .code(2);
    }
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["notes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn note_stdin_stamps_every_note_and_applies_review_flags() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Review", "--status", "idea"]));
    env.cmd(&dir)
        .env("CODEX_THREAD_ID", "batch-session")
        .args([
            "note",
            &id,
            "--stdin",
            "--stamp",
            "--reviewed",
            "--awaiting-user",
        ])
        .write_stdin("one\ntwo\n")
        .assert()
        .success();
    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["task"]["reviewed"], true);
    assert_eq!(shown["task"]["awaiting_user"], true);
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 3);
    for n in &notes[1..] {
        assert_eq!(n["harness_session"], "codex:batch-session");
        assert_eq!(n["harness_session_source"], "CODEX_THREAD_ID");
        assert_eq!(n["at"], notes[1]["at"]);
    }
    env.cmd(&dir)
        .args(["note", &id, "--stdin", "--no-reviewed"])
        .write_stdin("readmit\nfinding\n")
        .assert()
        .success();
    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["task"]["reviewed"], false);
    assert_eq!(shown["task"]["awaiting_user"], false);
    assert_eq!(shown["task"]["notes"].as_array().unwrap().len(), 5);
}

#[test]
fn note_stamp_conflicts_warn_without_values_and_still_land() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Conflict"]));
    let out = env
        .cmd(&dir)
        .env("CODEX_SESSION_ID", "secret-a")
        .env("CODEX_THREAD_ID", "secret-b")
        .env("TASKS_SESSION", "codex:secret-a")
        .args(["note", &id, "gate: x", "--stamp"])
        .output()
        .unwrap();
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
    assert_eq!(notes[1]["text"], "gate: x");
    assert!(notes[1].get("harness_session").is_none());
    assert_eq!(shown["task"]["status"], "todo");
}

#[test]
fn parent_is_validated_persisted_and_clearable() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.init("fam");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let child = id_of(env.json(&dir, &["add", "Child", "--parent", &goal]));
    let raw = env.read(&dir, &format!("tasks/{child}.md"));
    assert!(
        raw.contains(&format!("depends: []\nparent: {goal}\ntags: []\n")),
        "{raw}"
    );
    assert_eq!(env.json(&dir, &["show", &child])["task"]["parent"], goal);
    assert_eq!(
        env.json(&dir, &["show", &goal])["task"]["parent"],
        serde_json::Value::Null
    );

    assert_eq!(
        env.fail(&dir, &["add", "x", "--parent", "sci-ffffff"]),
        "unresolvable_id"
    );
    assert_eq!(
        env.fail(&dir, &["add", "x", "--parent", "fam-000001"]),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["edit", &goal, "--parent", &child]),
        "cycle"
    );
    assert_eq!(env.fail(&dir, &["edit", &goal, "--parent", &goal]), "cycle");
    let grandchild = id_of(env.json(&dir, &["add", "Grandchild", "--parent", &child]));
    assert_eq!(
        env.fail(&dir, &["edit", &goal, "--parent", &grandchild]),
        "cycle"
    );
    let files = std::fs::read_dir(dir.join("tasks"))
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_some_and(|x| x == "md")
        })
        .count();
    assert_eq!(
        files, 3,
        "rejected adds wrote nothing: goal, child, grandchild only"
    );

    env.json(&dir, &["edit", &child, "--no-parent"]);
    assert_eq!(
        env.json(&dir, &["show", &child])["task"]["parent"],
        serde_json::Value::Null
    );
}

#[test]
fn editor_path_validates_parent() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let child = id_of(env.json(&dir, &["add", "Child"]));
    let set = editor_script(
        &dir,
        &format!("sed -i 's/^depends: \\[\\]$/depends: []\\nparent: {goal}/' \"$1\""),
    );
    let out = env
        .cmd(&dir)
        .env("EDITOR", &set)
        .args(["edit", &child, "--editor"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(env.json(&dir, &["show", &child])["task"]["parent"], goal);

    let loop_back = editor_script(
        &dir,
        &format!("sed -i 's/^depends: \\[\\]$/depends: []\\nparent: {child}/' \"$1\""),
    );
    let out = env
        .cmd(&dir)
        .env("EDITOR", &loop_back)
        .args(["edit", &goal, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "cycle");
}

#[test]
fn note_appends_single_line_entries() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = env.json(&dir, &["add", "A", "-b", "Body"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["note", &id, "first"]);
    env.cmd(&dir)
        .env("TASKS_OWNER", "agent-7")
        .args(["note", &id, "second"])
        .assert()
        .success();
    assert_eq!(env.fail(&dir, &["note", &id, "a\nb"]), "validation");
    assert_eq!(env.fail(&dir, &["note", &id, ""]), "validation");
    let out = env
        .cmd(&dir)
        .env("TASKS_OWNER", "bad owner)")
        .args(["note", &id, "x"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let out = env
        .cmd(&dir)
        .env_remove("USER")
        .args(["note", &id, "x"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "no owner source must be an error, not \"unknown\""
    );
    assert_eq!(env.fail(&dir, &["add", "x", "--tag", "a\nb"]), "validation");
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    assert!(raw.contains("\nBody\n\n## Notes\n\n- 20"), "{raw}");
    assert!(raw.contains("(tester): first\n- 20"), "{raw}");
    assert!(raw.ends_with("(agent-7): second\n"), "{raw}");
    let s = env.json(&dir, &["show", &id]);
    assert_eq!(s["task"]["notes"].as_array().unwrap().len(), 3);
    assert_eq!(s["task"]["notes"][2]["by"], "agent-7");
}

#[test]
fn new_notes_lose_trailing_spaces_and_tabs() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "A"]));
    env.json(&dir, &["note", &id, "  keep  inner \t \t"]);
    env.json(&dir, &["start", &id]);
    env.json(&dir, &["done", &id, "landed \t"]);
    let notes = env.json(&dir, &["show", &id])["task"]["notes"].clone();
    let texts: Vec<&str> = notes
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        texts,
        ["created", "  keep  inner", "started", "done", "landed"]
    );
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    assert!(
        raw.lines().all(|line| !line.ends_with([' ', '\t'])),
        "{raw:?}"
    );
    for blank in [" ", "\t", " \t "] {
        assert_eq!(env.fail(&dir, &["note", &id, blank]), "validation");
    }
    assert_eq!(env.fail(&dir, &["note", &id, "a\n "]), "validation");
    assert_eq!(env.fail(&dir, &["note", &id, "a \r"]), "validation");
}

#[test]
fn the_editor_may_only_strip_trailing_whitespace_from_notes() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "A", "-b", "Body"]));
    env.cmd(&dir)
        .env("CLAUDE_CODE_SESSION_ID", "native-a")
        .env("CLAUDE_PID", std::process::id().to_string())
        .args(["start", &id])
        .assert()
        .success();
    env.json(&dir, &["note", &id, "  n1"]);
    // Records written before insertion trimmed, or by hand, can still carry the whitespace.
    let path = dir.join(format!("tasks/{id}.md"));
    let seeded = env
        .read(&dir, &format!("tasks/{id}.md"))
        .replace("): started\n", "): started \t\n")
        .replace("):   n1\n", "):   n1  \n");
    std::fs::write(&path, &seeded).unwrap();
    let before = env.json(&dir, &["show", &id])["task"]["notes"].clone();
    assert_eq!(before[0]["text"], "created");
    assert_eq!(before[1]["text"], "started \t");
    assert_eq!(before[2]["text"], "  n1  ");

    let edit = |script: &str| {
        let editor = editor_script(&dir, script);
        env.cmd(&dir)
            .env("CLAUDE_CODE_SESSION_ID", "native-a")
            .env("CLAUDE_PID", std::process::id().to_string())
            .env("EDITOR", &editor)
            .args(["edit", &id, "--editor"])
            .output()
            .unwrap()
    };
    for (script, why) in [
        (
            "sed -i 's/): started[ \\t]*$/): starte/' \"$1\"",
            "text beyond the whitespace",
        ),
        ("sed -i 's/):   n1  $/): n1/' \"$1\"", "leading whitespace"),
        (
            "sed -i 's/):   n1  $/):   n1   /' \"$1\"",
            "added whitespace",
        ),
        (
            "sed -i 's/[ \\t]*$//; /^  provenance: /d' \"$1\"",
            "provenance",
        ),
        (
            "sed -i 's/[ \\t]*$//; s/^- 20[^ ]* (tester): started/- 2000-01-01T00:00:00Z (tester): started/' \"$1\"",
            "timestamp",
        ),
        (
            "sed -i 's/[ \\t]*$//; /): started$/,+1d' \"$1\"",
            "a removed note",
        ),
    ] {
        let out = edit(script);
        assert_eq!(out.status.code(), Some(1), "{why} must be refused");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("append-only"),
            "{why}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), seeded);

    let out = edit("sed -i 's/[ \\t]*$//' \"$1\"");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let after = env.json(&dir, &["show", &id])["task"]["notes"].clone();
    assert_eq!(after.as_array().unwrap().len(), 3);
    assert_eq!(after[0]["text"], "created");
    assert_eq!(after[1]["text"], "started");
    assert_eq!(after[2]["text"], "  n1");
    for (old, new) in before
        .as_array()
        .unwrap()
        .iter()
        .zip(after.as_array().unwrap())
    {
        for key in ["at", "by", "harness_session", "harness_session_source"] {
            assert_eq!(old[key], new[key], "{key}");
        }
    }
    assert_eq!(after[1]["harness_session"], "claude-code:native-a");
}

#[test]
fn start_done_drop_block_unblock_transitions() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dep = env.json(&dir, &["add", "Dep"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = env.json(&dir, &["add", "Main", "--depends", &dep])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.cmd(&dir)
        .env("TASKS_OWNER", "me")
        .args(["start", &id])
        .assert()
        .success();
    let s = env.json(&dir, &["show", &id]);
    assert_eq!(s["task"]["status"], "doing");
    assert_eq!(s["task"]["owner"], "me");
    assert_eq!(
        env.fail(&dir, &["done", &id, "too soon"]),
        "open_dependencies"
    );
    env.json(&dir, &["block", &id, "waiting on dep"]);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "blocked");
    env.json(&dir, &["unblock", &id]);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "todo");
    env.json(&dir, &["done", &id, "forced", "--force"]);
    let s = env.json(&dir, &["show", &id]);
    assert_eq!(s["task"]["status"], "done");
    assert_eq!(
        s["task"]["notes"].as_array().unwrap().last().unwrap()["text"],
        "forced"
    );
    assert_eq!(env.fail(&dir, &["drop", &id]), "invalid_transition");
    assert_eq!(env.fail(&dir, &["start", &id]), "invalid_transition");
    env.json(&dir, &["done", &dep]);
    assert_eq!(
        env.fail(&dir, &["drop", &dep, "nope"]),
        "invalid_transition"
    ); // done -> dropped is not allowed
}

#[test]
fn start_goal_advisory_covers_active_local_descendants_and_keeps_the_goal_claim() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal"]));
    let idea = id_of(env.json(
        &dir,
        &["add", "Idea", "--status", "idea", "--parent", &goal],
    ));
    let child = id_of(env.json(&dir, &["add", "Nested work", "--parent", &idea]));
    let hint = format!("tasks ready --under {goal}");
    let assert_goal_hint = || {
        let started = env.json(&dir, &["start", &goal]);
        assert_eq!(started["id"], goal);
        let warnings = warnings_of(&started);
        assert!(
            warnings.iter().any(|warning| warning.contains(&hint)),
            "{started}"
        );
    };

    assert_goal_hint();
    let shown = env.json(&dir, &["show", &goal]);
    assert_eq!(shown["task"]["status"], "doing");
    assert!(shown["claim"].is_object(), "{shown}");
    let shown = env.json(&dir, &["show", &child]);
    assert_eq!(shown["task"]["status"], "todo");
    assert!(shown["claim"].is_null(), "{shown}");

    env.json(&dir, &["block", &child, "waiting"]);
    assert_goal_hint();
    let started = env.json(&dir, &["start", &child]);
    assert!(warnings_of(&started).is_empty(), "{started}");
    assert_goal_hint();

    env.json(&dir, &["done", &child, "landed"]);
    let shelved = id_of(env.json(&dir, &["add", "Later", "--parent", &goal]));
    env.json(&dir, &["shelve", &shelved, "--defer", "30d", "later"]);
    let started = env.json(&dir, &["start", &goal]);
    assert!(warnings_of(&started).is_empty(), "{started}");
}

#[test]
fn done_stamps_model_from_tasks_model_and_absence_records_nothing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let stamped = id_of(env.json(&sci, &["add", "Stamped", "-p", "2"]));
    env.cmd(&sci)
        .args(["done", &stamped, "landed"])
        .env("TASKS_MODEL", "claude-fable-5-1")
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &stamped])["task"]["model"],
        "claude-fable-5-1"
    );

    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));
    env.json(&sci, &["done", &plain, "landed"]);
    assert!(env.json(&sci, &["show", &plain])["task"]["model"].is_null());
}

#[test]
fn recompletion_without_the_variable_clears_the_stamp() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Rework", "-p", "2"]));
    env.cmd(&sci)
        .args(["done", &id, "first pass"])
        .env("TASKS_MODEL", "A")
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "A");
    env.json(&sci, &["edit", &id, "--status", "todo"]);
    env.json(&sci, &["done", &id, "second pass"]);
    assert!(
        env.json(&sci, &["show", &id])["task"]["model"].is_null(),
        "a fresh completion with no TASKS_MODEL records unknown, not the stale stamp"
    );
}

#[test]
fn edit_status_done_and_editor_flips_stamp_like_done() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let via_flag = id_of(env.json(&sci, &["add", "Flag", "-p", "2"]));
    env.cmd(&sci)
        .args(["edit", &via_flag, "--status", "done"])
        .env("TASKS_MODEL", "E")
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &via_flag])["task"]["model"], "E");

    let via_editor = id_of(env.json(&sci, &["add", "Editor", "-p", "2"]));
    let editor = editor_script(&sci, "sed -i 's/^status: todo$/status: done/' \"$1\"");
    env.cmd(&sci)
        .args(["edit", &via_editor, "--editor"])
        .env("EDITOR", &editor)
        .env("TASKS_MODEL", "F")
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &via_editor])["task"]["model"], "F");
}

#[test]
fn start_stamps_started_once_and_later_starts_leave_it() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    assert!(env.json(&sci, &["show", &id])["task"]["started"].is_null());
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    let first = env.json(&sci, &["show", &id])["task"]["started"].clone();
    assert!(first.is_string(), "{first}");
    let path = sci.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace(
            &format!("started: {}", first.as_str().unwrap()),
            "started: 2000-01-01T00:00:00Z",
        ),
    )
    .unwrap();
    let first = "2000-01-01T00:00:00Z";
    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "resume later"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args(["start", &id])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["started"],
        first,
        "resume"
    );
    as_agent(&env, &sci, "agent-b")
        .args(["start", &id, "--force"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["started"],
        first,
        "takeover"
    );
    as_agent(&env, &sci, "agent-b")
        .args(["edit", &id, "--status", "todo"])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-b")
        .args(["edit", &id, "--status", "doing"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["started"],
        first,
        "edit --status doing"
    );
    assert_eq!(env.json(&sci, &["list"])["tasks"][0]["started"], first);
    assert!(env.json(&sci, &["list"])["tasks"][0]["completed"].is_null());
    as_agent(&env, &sci, "agent-b")
        .args(["park", &id, "later", "--waiting-on", "user"])
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["prime"])["parked"][0]["started"], first);
}

#[test]
fn done_stamps_completed_and_reopening_clears_it() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["start", &id]);
    let started = env.json(&sci, &["show", &id])["task"]["started"].clone();
    assert!(started.is_string(), "{started}");
    env.json(&sci, &["done", &id, "first pass"]);
    let v = env.json(&sci, &["show", &id]);
    let first = v["task"]["completed"].clone();
    assert!(first.is_string(), "{v}");
    assert_eq!(v["task"]["started"], started);
    env.json(&sci, &["edit", &id, "--status", "todo"]);
    let v = env.json(&sci, &["show", &id]);
    assert!(v["task"]["completed"].is_null());
    assert_eq!(
        v["task"]["notes"].as_array().unwrap().last().unwrap()["text"],
        "reopened"
    );
    assert_eq!(v["task"]["started"], started);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    env.json(&sci, &["start", &id]);
    env.json(&sci, &["done", &id, "second pass"]);
    assert_ne!(env.json(&sci, &["show", &id])["task"]["completed"], first);
}

#[test]
fn editor_reopen_keeps_the_completed_stamp_and_transition_clears_it() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["done", &id, "landed"]);
    let editor = editor_script(&sci, "sed -i 's/^status: done$/status: todo/' \"$1\"");
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["task"]["status"], "todo");
    assert!(v["task"]["completed"].is_null(), "{v}");
}

#[test]
fn editor_refuses_to_set_move_or_clear_a_stamp() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fresh = id_of(env.json(&sci, &["add", "Fresh", "-p", "2"]));
    let editor = editor_script(
        &sci,
        r#"sed -i 's/^updated: \(.*\)$/updated: \1\nstarted: 2026-09-01T00:00:00Z/' "$1""#,
    );
    let out = env
        .cmd(&sci)
        .args(["edit", &fresh, "--editor"])
        .env("EDITOR", &editor)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(err_kind(&out), "validation");
    assert!(
        err_detail(&out).contains("started is stamped by starting the task; it cannot be edited")
    );
    assert!(env.json(&sci, &["show", &fresh])["task"]["started"].is_null());

    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["start", &id]);
    let started = env.json(&sci, &["show", &id])["task"]["started"].clone();
    for (body, expected) in [
        (
            "sed -i 's/^updated: \\(.*\\)$/updated: \\1\\ncompleted: 2026-09-01T00:00:00Z/' \"$1\"",
            "completed is stamped by completing the task; it cannot be edited",
        ),
        (
            "sed -i 's/^started: .*$/started: 2020-01-01T00:00:00Z/' \"$1\"",
            "started is stamped by starting the task; it cannot be edited",
        ),
        (
            "sed -i '/^started: /d' \"$1\"",
            "started is stamped by starting the task; it cannot be edited",
        ),
    ] {
        let editor = editor_script(&sci, body);
        let out = env
            .cmd(&sci)
            .args(["edit", &id, "--editor"])
            .env("EDITOR", &editor)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(err_kind(&out), "validation");
        assert!(err_detail(&out).contains(expected));
        assert_eq!(env.json(&sci, &["show", &id])["task"]["started"], started);
    }

    env.json(&sci, &["done", &id, "landed"]);
    let completed = env.json(&sci, &["show", &id])["task"]["completed"].clone();
    assert!(completed.is_string());
    for body in [
        "sed -i 's/^completed: .*$/completed: 2020-01-01T00:00:00Z/' \"$1\"",
        "sed -i '/^completed: /d' \"$1\"",
    ] {
        let editor = editor_script(&sci, body);
        let out = env
            .cmd(&sci)
            .args(["edit", &id, "--editor"])
            .env("EDITOR", &editor)
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(err_kind(&out), "validation");
        assert!(
            err_detail(&out)
                .contains("completed is stamped by completing the task; it cannot be edited")
        );
        assert_eq!(
            env.json(&sci, &["show", &id])["task"]["completed"],
            completed
        );
    }
}

#[test]
fn non_unicode_tasks_model_fails_the_completion() {
    use std::os::unix::ffi::OsStrExt;
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Bytes", "-p", "2"]));
    let out = env
        .cmd(&sci)
        .args(["done", &id, "x"])
        .env("TASKS_MODEL", std::ffi::OsStr::from_bytes(b"\xff\xfe"))
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(err_kind(&out), "validation");
    assert!(
        err_detail(&out).contains("TASKS_MODEL is not valid Unicode"),
        "{}",
        err_detail(&out)
    );
    assert!(
        env.json(&sci, &["show", &id])["task"]["model"].is_null(),
        "a failed completion writes nothing"
    );
}

#[test]
fn edit_model_replaces_and_no_model_clears() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Fix", "-p", "2"]));
    env.cmd(&sci)
        .args(["done", &id, "landed"])
        .env("TASKS_MODEL", "A")
        .assert()
        .success();
    env.json(&sci, &["edit", &id, "--model", "B"]);
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "B");
    env.json(&sci, &["edit", &id, "--no-model"]);
    assert!(env.json(&sci, &["show", &id])["task"]["model"].is_null());
    assert_eq!(env.fail(&sci, &["edit", &id, "--model", ""]), "validation");
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--model", "x", "--no-model"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "conflicting flags must fail");
}

#[test]
fn a_completing_edit_stamps_last_over_a_same_invocation_correction() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    for extra in [&["--model", "B"][..], &["--no-model"][..]] {
        let id = id_of(env.json(&sci, &["add", "Both", "-p", "2"]));
        env.cmd(&sci)
            .args(["edit", &id, "--status", "done"])
            .args(extra)
            .env("TASKS_MODEL", "A")
            .assert()
            .success();
        assert_eq!(
            env.json(&sci, &["show", &id])["task"]["model"],
            "A",
            "the fresh completion's stamp wins over {extra:?}"
        );
        env.json(&sci, &["edit", &id, "--model", "B"]);
        assert_eq!(
            env.json(&sci, &["show", &id])["task"]["model"],
            "B",
            "the correction holds in a following, non-completing edit"
        );
    }

    // The editor equivalent: flipping the status and the model line together still
    // stamps the completion.
    let id = id_of(env.json(&sci, &["add", "BothInEditor", "-p", "2"]));
    let editor = editor_script(
        &sci,
        "sed -i -e 's/^status: todo$/status: done/' -e 's/^tags: \\[\\]$/tags: []\\nmodel: C/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &editor)
        .env("TASKS_MODEL", "A")
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "A");
}

#[test]
fn summary_rows_and_parked_rows_carry_model() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let done_id = id_of(env.json(&sci, &["add", "Done", "-p", "2"]));
    env.cmd(&sci)
        .args(["done", &done_id, "landed"])
        .env("TASKS_MODEL", "A")
        .assert()
        .success();
    let rows = env.json(&sci, &["list", "--status", "done"]);
    let row = rows["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == done_id)
        .unwrap()
        .clone();
    assert_eq!(row["model"], "A", "list rows carry the stamp");

    let open_id = id_of(env.json(&sci, &["add", "Open", "-p", "2"]));
    let open = env.json(&sci, &["list"]);
    let row = open["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == open_id)
        .unwrap()
        .clone();
    assert!(
        row["model"].is_null(),
        "the key is present and null when absent"
    );

    // A parked row for a previously completed task keeps its attribution.
    env.json(&sci, &["edit", &done_id, "--status", "todo"]);
    env.json(&sci, &["park", &done_id, "resume here"]);
    let prime = env.json(&sci, &["prime"]);
    let parked = prime["parked"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == done_id)
        .unwrap()
        .clone();
    assert_eq!(parked["model"], "A");
}

#[test]
fn edit_body_from_stdin_round_trips_multiline_text() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Original", "--body", "Old body"]));
    env.cmd(&dir)
        .args(["edit", &id, "--body", "-"])
        .write_stdin("Replacement\n\nSecond line: café\n")
        .assert()
        .success();
    assert_eq!(
        env.json(&dir, &["show", &id])["task"]["body"],
        "Replacement\n\nSecond line: café"
    );
}

#[test]
fn edit_flags_update_fields_and_enforce_rules() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dep = env.json(&dir, &["add", "Dep"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = env.json(&dir, &["add", "A", "--depends", &dep])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(
        &dir,
        &[
            "edit", &id, "--title", "A2", "-p", "0", "--size", "xl", "--tag", "t1",
        ],
    );
    let s = env.json(&dir, &["show", &id]);
    assert_eq!(s["task"]["title"], "A2");
    assert_eq!(s["task"]["priority"], 0);
    assert_eq!(s["task"]["size"], "xl");
    assert_eq!(env.fail(&dir, &["edit", &id, "--force"]), "validation");
    assert_eq!(
        env.fail(&dir, &["edit", &id, "--status", "todo", "--force"]),
        "validation"
    );
    assert_eq!(
        env.fail(&dir, &["edit", &id, "--status", "done"]),
        "open_dependencies"
    );
    let dep2 = env.json(&dir, &["add", "Dep2"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["done", &dep]);
    assert_eq!(
        env.fail(&dir, &["edit", &id, "--status", "done", "--depends", &dep2]),
        "open_dependencies"
    );
    env.json(&dir, &["edit", &id, "--status", "done", "--force"]);
    assert_eq!(
        env.fail(&dir, &["edit", &id, "--status", "doing"]),
        "invalid_transition"
    );
    env.json(&dir, &["edit", &id, "--status", "todo"]);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "todo");
    env.cmd(&dir)
        .args(["edit", &id, "--body", "-"])
        .write_stdin("New body\n")
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["task"]["body"], "New body");
    write_doc(&dir, "docs/plans/2026-08-24-one.md", "### Task 1: keep\n");
    write_doc(
        &dir,
        "docs/plans/2026-08-25-other.md",
        "### Task 7: unrelated\n",
    );
    let linked = env.json(
        &dir,
        &["add", "Linked", "--plan", "one", "--step", "Task 1: keep"],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        env.fail(&dir, &["edit", &linked, "--plan", "other"]),
        "validation"
    );
}

#[test]
fn edit_without_terminal_refuses_before_creating_a_temp_or_running_editor() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Original"]));
    let before = env.read(&dir, &format!("tasks/{id}.md"));
    let marker = dir.join("editor-ran");
    let editor = editor_script(&dir, &format!("touch '{}'; exit 1", marker.display()));
    let out = env
        .cmd(&dir)
        .args(["edit", &id])
        .env("EDITOR", editor)
        .timeout(std::time::Duration::from_secs(10))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "editor");
    assert!(
        !marker.exists(),
        "a flagless edit must not run EDITOR without a terminal"
    );
    assert!(!std::fs::read_dir(dir.join("tasks")).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".edit.md")
    }));
    let detail = err["error"]["detail"].as_str().unwrap();
    for hint in [
        "flagless",
        "$EDITOR",
        "terminal",
        "tasks edit --help",
        "--editor",
    ] {
        assert!(detail.contains(hint), "missing {hint}: {detail}");
    }
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), before);
}

#[test]
fn edit_explicit_editor_runs_without_terminal() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Original"]));
    let editor = editor_script(&dir, "sed -i 's/^title: Original$/title: Edited/' \"$1\"");
    env.cmd(&dir)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", editor)
        .timeout(std::time::Duration::from_secs(10))
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["task"]["title"], "Edited");
}

#[test]
fn edit_explicit_editor_conflicts_with_field_flags() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Original"]));
    for fields in [
        vec!["--title", "Edited"],
        vec!["--priority", "1"],
        vec!["--status", "doing"],
        vec!["--no-tags"],
        vec!["--force"],
        vec!["--reason", "override"],
    ] {
        let mut args = vec!["edit", &id, "--editor"];
        args.extend(fields);
        let err = env.usage(&dir, &args);
        assert!(err.contains("cannot be used with"), "{err}");
    }
    assert_eq!(env.json(&dir, &["show", &id])["task"]["title"], "Original");
}

#[test]
fn edit_editor_path_validates_and_is_atomic() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = env.json(&dir, &["add", "A", "-b", "Body"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["note", &id, "n1"]);
    let before = env.read(&dir, &format!("tasks/{id}.md"));

    let bad = editor_script(&dir, "echo garbage > \"$1\"");
    let out = env
        .cmd(&dir)
        .env("EDITOR", &bad)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "parse");
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(".edit.md")
    );
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), before);
    let kept = std::fs::read_dir(dir.join("tasks"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".edit.md")
        })
        .count();
    assert_eq!(kept, 1);

    let tamper = editor_script(
        &dir,
        "sed -i 's/^created: .*/created: 2000-01-01T00:00:00Z/' \"$1\"",
    );
    let out = env
        .cmd(&dir)
        .env("EDITOR", &tamper)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let notes = editor_script(&dir, "sed -i 's/): n1$/): hacked/' \"$1\"");
    let out = env
        .cmd(&dir)
        .env("EDITOR", &notes)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let good = editor_script(&dir, "sed -i 's/^title: A$/title: Edited/' \"$1\"");
    env.cmd(&dir)
        .env("EDITOR", &good)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["task"]["title"], "Edited");
    let kept = std::fs::read_dir(dir.join("tasks"))
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".edit.md")
        })
        .count();
    assert_eq!(
        kept, 3,
        "the three failed edits keep their temp files; the good one removes its own"
    );

    let fail_save = editor_script(&dir, "chmod 555 \"$(dirname \"$1\")\"");
    let out = env
        .cmd(&dir)
        .env("EDITOR", &fail_save)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    use std::os::unix::fs::PermissionsExt;
    let tasks_dir = dir.join("tasks");
    let mut permissions = std::fs::metadata(&tasks_dir).unwrap().permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&tasks_dir, permissions).unwrap();
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "io");
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(".edit.md")
    );

    let task_path = dir.join(format!("tasks/{id}.md")).display().to_string();
    let racy = editor_script(
        &dir,
        &format!(
            "sed -i 's/^title: .*/title: Racer/' \"{task_path}\"; sed -i 's/^title: .*/title: Loser/' \"$1\""
        ),
    );
    let out = env
        .cmd(&dir)
        .env("EDITOR", &racy)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "concurrent_modification");
    assert_eq!(env.json(&dir, &["show", &id])["task"]["title"], "Racer");

    let out = env
        .cmd(&dir)
        .env_remove("EDITOR")
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "editor");
}

#[test]
fn edit_reports_deleted_original_as_concurrent_modification_and_keeps_edit() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = env.json(&dir, &["add", "Original"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let task_path = dir.join(format!("tasks/{id}.md"));
    let editor = editor_script(
        &dir,
        &format!(
            "rm \"{}\"\nsed -i 's/^title: Original$/title: Edited/' \"$1\"",
            task_path.display()
        ),
    );

    let out = env
        .cmd(&dir)
        .env("EDITOR", editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "concurrent_modification");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(".edit.md")
    );
    assert!(!task_path.exists());
    let kept = std::fs::read_dir(dir.join("tasks"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_string_lossy().ends_with(".edit.md"))
        .unwrap();
    assert!(
        std::fs::read_to_string(kept)
            .unwrap()
            .contains("title: Edited")
    );
}

#[test]
fn dep_add_remove_and_local_cycle() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = env.json(&dir, &["add", "C"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["dep", &b, "--on", &a]);
    env.json(&dir, &["dep", &c, "--on", &b]);
    assert_eq!(env.fail(&dir, &["dep", &a, "--on", &c]), "cycle");
    assert_eq!(env.fail(&dir, &["dep", &a, "--on", &a]), "cycle");
    assert_eq!(
        env.fail(&dir, &["dep", &a, "--on", "sci-ffffff"]),
        "unresolvable_id"
    );
    assert_eq!(
        env.json(&dir, &["show", &c])["task"]["depends"],
        serde_json::json!([b])
    );
    env.json(&dir, &["dep", &c, "--rm", &b]);
    assert!(
        env.json(&dir, &["show", &c])["task"]
            .get("depends")
            .is_none()
    );
    assert_eq!(env.fail(&dir, &["dep", &c, "--rm", &b]), "validation");
    env.json(&dir, &["dep", &b, "--on", &a]);
    assert_eq!(
        env.json(&dir, &["show", &b])["task"]["depends"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn cross_project_cycle_is_rejected_and_unreachable_blocks_link() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let s1 = env.json(&sci, &["add", "S1"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let f1 = env.json(&fam, &["add", "F1", "--depends", &s1])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(env.fail(&sci, &["dep", &s1, "--on", &f1]), "cycle");
    let s2 = env.json(&sci, &["add", "S2"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let raw = env.read(&fam, &format!("tasks/{f1}.md"));
    std::fs::write(
        fam.join(format!("tasks/{f1}.md")),
        raw.replace(&format!("depends: [{s1}]"), "depends: [zzz-000001]"),
    )
    .unwrap();
    assert_eq!(
        env.fail(&sci, &["dep", &s2, "--on", &f1]),
        "unresolvable_id"
    );
    // Removal alone never walks the graph, so the unreachable edge can be cleaned up.
    env.json(&sci, &["dep", &f1, "--rm", "zzz-000001"]);
    assert!(
        env.json(&sci, &["show", &f1])["task"]
            .get("depends")
            .is_none()
    );
}

#[test]
fn graph_renders_open_tasks() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = env.json(&dir, &["add", "A"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b = env.json(&dir, &["add", "B", "--depends", &a])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&dir, &["done", &a]);
    let value = env.json(&dir, &["graph"]);
    assert_eq!(value["format"], "mermaid");
    let text = value["text"].as_str().unwrap();
    assert!(text.contains(&b) && !text.contains(&a), "{text}");
    let value = env.json(&dir, &["graph", "--all", "--format", "dot"]);
    assert!(value["text"].as_str().unwrap().contains(&a));
    let err = env.usage(&dir, &["graph", "--format", "png"]);
    assert!(err.contains("--format") && err.contains("png"), "{err}");
}

#[test]
fn graph_activity_export_contract() {
    let write_record = |dir: &std::path::Path,
                        id: &str,
                        title: &str,
                        status: &str,
                        depends: &[&str],
                        created: &str,
                        closed: Option<&str>| {
        let mut front = format!(
            "---\nid: {id}\ntitle: {}\nstatus: {status}\npriority: 2\nsize: s\ncreated: {created}\nupdated: {created}\ndepends: [{}]\nrelated: []\ntags: []\n",
            serde_json::to_string(title).unwrap(),
            depends.join(", ")
        );
        if let Some(stamp) = closed {
            front.push_str(&format!("completed: {stamp}\nclosed: {stamp}\n"));
        }
        front.push_str("---\n");
        std::fs::write(dir.join(format!("tasks/{id}.md")), front).unwrap();
    };

    let assert_modes = |env: &TestEnv,
                        dir: &std::path::Path,
                        args: &[&str],
                        format: &str,
                        expected: &str,
                        extra_env: &[(&str, Option<&str>)]| {
        let mut json_cmd = env.cmd(dir);
        for (k, v) in extra_env {
            match v {
                Some(val) => {
                    json_cmd.env(k, val);
                }
                None => {
                    json_cmd.env_remove(k);
                }
            }
        }
        let json_out = json_cmd.args(args).output().unwrap();
        assert!(
            json_out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&json_out.stderr)
        );
        assert!(json_out.stderr.is_empty());
        let json_line = String::from_utf8(json_out.stdout).unwrap();
        assert_eq!(
            json_line,
            format!(
                "{{\"format\":{},\"text\":{},\"warnings\":[]}}\n",
                serde_json::to_string(format).unwrap(),
                serde_json::to_string(expected).unwrap()
            )
        );

        let mut pretty_cmd = env.cmd(dir);
        for (k, v) in extra_env {
            match v {
                Some(val) => {
                    pretty_cmd.env(k, val);
                }
                None => {
                    pretty_cmd.env_remove(k);
                }
            }
        }
        let pretty_out = pretty_cmd.arg("--pretty").args(args).output().unwrap();
        assert!(
            pretty_out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&pretty_out.stderr)
        );
        let pretty_stdout = String::from_utf8(pretty_out.stdout).unwrap();
        let pretty_stderr = String::from_utf8(pretty_out.stderr).unwrap();
        assert_eq!(pretty_stdout, format!("{expected}\n"));
        assert!(!pretty_stdout.contains('\x1b'));
        assert!(pretty_stderr.is_empty(), "{pretty_stderr}");
    };

    for (colored, hot_fill) in [(true, "#dabb50"), (false, "#bebebe")] {
        let mut env = TestEnv::new();
        let dir = env.init("demo");
        if colored {
            write_project_color(&dir, "demo", "#aa8c0e");
        }

        // Empty project in both formats, visibility modes, and flag states.
        let empty_mermaid = "graph TD\n";
        let empty_dot = "digraph tasks {\n  rankdir=TB;\n}\n";
        for args in [
            &["graph"][..],
            &["graph", "--all"],
            &["graph", "--activity"],
            &["graph", "--all", "--activity"],
            &["graph", "--format", "mermaid", "--activity"],
        ] {
            assert_modes(&env, &dir, args, "mermaid", empty_mermaid, &[]);
        }
        for args in [
            &["graph", "--format", "dot"][..],
            &["graph", "--format", "dot", "--all"],
            &["graph", "--format", "dot", "--activity"],
            &["graph", "--format", "dot", "--all", "--activity"],
        ] {
            assert_modes(&env, &dir, args, "dot", empty_dot, &[]);
        }

        // Three-node open example from the spec.
        write_record(
            &dir,
            "demo-000001",
            "Write guide",
            "doing",
            &[],
            "2099-01-01T00:00:00Z",
            None,
        );
        write_record(
            &dir,
            "demo-000002",
            "Edit guide",
            "todo",
            &["demo-000001"],
            "2020-01-01T00:00:00Z",
            None,
        );
        write_record(
            &dir,
            "demo-000003",
            "Publish guide",
            "todo",
            &["demo-000002"],
            "2020-01-01T00:00:00Z",
            None,
        );

        let plain_mermaid = "\
graph TD
  demo_000001[\"demo-000001 P2 s doing: Write guide\"]
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]
  demo_000001 --> demo_000002
  demo_000002 --> demo_000003
";
        let styled_mermaid = format!(
            "\
graph TD
  demo_000001[\"demo-000001 P2 s doing: Write guide\"]:::a30
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]:::a01
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]:::a00
  demo_000001 --> demo_000002
  demo_000002 --> demo_000003
  classDef a00 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:1px,font-weight:normal
  classDef a01 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:3px,font-weight:normal
  classDef a30 fill:{hot_fill},color:#000000,stroke:#626262,stroke-width:1px,font-weight:bold
"
        );
        let plain_dot = "\
digraph tasks {
  rankdir=TB;
  \"demo-000001\" [label=\"demo-000001 P2 s doing: Write guide\"];
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\"];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\"];
  \"demo-000001\" -> \"demo-000002\";
  \"demo-000002\" -> \"demo-000003\";
}
";
        let styled_dot = format!(
            "\
digraph tasks {{
  rankdir=TB;
  \"demo-000001\" [label=\"demo-000001 P2 s doing: Write guide\",style=filled,fillcolor=\"{hot_fill}\",fontcolor=\"#000000\",fontname=\"Helvetica-Bold\",color=\"#626262\",penwidth=1];
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=3];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=1];
  \"demo-000001\" -> \"demo-000002\";
  \"demo-000002\" -> \"demo-000003\";
}}
"
        );

        assert_modes(&env, &dir, &["graph"], "mermaid", plain_mermaid, &[]);
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "mermaid"],
            "mermaid",
            plain_mermaid,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--activity"],
            "mermaid",
            &styled_mermaid,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "mermaid", "--activity"],
            "mermaid",
            &styled_mermaid,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "dot"],
            "dot",
            plain_dot,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "dot", "--activity"],
            "dot",
            &styled_dot,
            &[],
        );

        // Color, palette, and terminal-theme settings do not alter or switch off export styling.
        for (args, extra_env) in [
            (&["--color", "always", "graph", "--activity"][..], &[][..]),
            (&["--color", "never", "graph", "--activity"], &[]),
            (
                &["graph", "--activity"],
                &[(
                    "TASKS_PALETTE",
                    Some("fg=#ffffff bg=#000000 cyan=#00ffff magenta=#ff00ff"),
                )],
            ),
            (
                &["graph", "--activity"],
                &[("TASKS_PALETTE", None), ("TASKS_THEME", Some("terminal"))],
            ),
        ] {
            assert_modes(&env, &dir, args, "mermaid", &styled_mermaid, extra_env);
        }

        // Closed variant of demo-000001: hidden without --all, demo-000002 keeps its border.
        write_record(
            &dir,
            "demo-000001",
            "Write guide",
            "done",
            &[],
            "2020-01-01T00:00:00Z",
            Some("2099-01-01T00:00:00Z"),
        );
        let open_plain_mermaid = "\
graph TD
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]
  demo_000002 --> demo_000003
";
        let open_styled_mermaid = "\
graph TD
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]:::a01
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]:::a00
  demo_000002 --> demo_000003
  classDef a00 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:1px,font-weight:normal
  classDef a01 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:3px,font-weight:normal
";
        let all_styled_mermaid = format!(
            "\
graph TD
  demo_000001[\"demo-000001 P2 s done: Write guide\"]:::a30
  demo_000002[\"demo-000002 P2 s todo: Edit guide\"]:::a01
  demo_000003[\"demo-000003 P2 s todo: Publish guide\"]:::a00
  demo_000001 --> demo_000002
  demo_000002 --> demo_000003
  classDef a00 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:1px,font-weight:normal
  classDef a01 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:3px,font-weight:normal
  classDef a30 fill:{hot_fill},color:#000000,stroke:#626262,stroke-width:1px,font-weight:bold
"
        );
        let open_styled_dot = "\
digraph tasks {
  rankdir=TB;
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=3];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=1];
  \"demo-000002\" -> \"demo-000003\";
}
";
        let all_styled_dot = format!(
            "\
digraph tasks {{
  rankdir=TB;
  \"demo-000001\" [label=\"demo-000001 P2 s done: Write guide\",style=filled,fillcolor=\"{hot_fill}\",fontcolor=\"#000000\",fontname=\"Helvetica-Bold\",color=\"#626262\",penwidth=1];
  \"demo-000002\" [label=\"demo-000002 P2 s todo: Edit guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=3];
  \"demo-000003\" [label=\"demo-000003 P2 s todo: Publish guide\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=1];
  \"demo-000001\" -> \"demo-000002\";
  \"demo-000002\" -> \"demo-000003\";
}}
"
        );
        assert_modes(&env, &dir, &["graph"], "mermaid", open_plain_mermaid, &[]);
        assert_modes(
            &env,
            &dir,
            &["graph", "--activity"],
            "mermaid",
            open_styled_mermaid,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--all", "--activity"],
            "mermaid",
            &all_styled_mermaid,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "dot", "--activity"],
            "dot",
            open_styled_dot,
            &[],
        );
        assert_modes(
            &env,
            &dir,
            &["graph", "--format", "dot", "--all", "--activity"],
            "dot",
            &all_styled_dot,
            &[],
        );
    }

    // Escaped titles, help text, usage errors, global palette validation, and oversized advisory.
    let mut env = TestEnv::new();
    let dir = env.init("demo");
    write_record(
        &dir,
        "demo-000001",
        "say \"hi\" #1 \\ ] done",
        "todo",
        &[],
        "2020-01-01T00:00:00Z",
        None,
    );
    let escaped_plain_mmd =
        "graph TD\n  demo_000001[\"demo-000001 P2 s todo: say #quot;hi#quot; #35;1 \\ ] done\"]\n";
    let escaped_styled_mmd = "graph TD\n  demo_000001[\"demo-000001 P2 s todo: say #quot;hi#quot; #35;1 \\ ] done\"]:::a00\n  classDef a00 fill:#d2d2d2,color:#555555,stroke:#626262,stroke-width:1px,font-weight:normal\n";
    let escaped_plain_dot = "digraph tasks {\n  rankdir=TB;\n  \"demo-000001\" [label=\"demo-000001 P2 s todo: say \\\"hi\\\" #1 \\\\ ] done\"];\n}\n";
    let escaped_styled_dot = "digraph tasks {\n  rankdir=TB;\n  \"demo-000001\" [label=\"demo-000001 P2 s todo: say \\\"hi\\\" #1 \\\\ ] done\",style=filled,fillcolor=\"#d2d2d2\",fontcolor=\"#555555\",fontname=\"Helvetica\",color=\"#626262\",penwidth=1];\n}\n";
    assert_modes(&env, &dir, &["graph"], "mermaid", escaped_plain_mmd, &[]);
    assert_modes(
        &env,
        &dir,
        &["graph", "--activity"],
        "mermaid",
        escaped_styled_mmd,
        &[],
    );
    assert_modes(
        &env,
        &dir,
        &["graph", "--format", "dot"],
        "dot",
        escaped_plain_dot,
        &[],
    );
    assert_modes(
        &env,
        &dir,
        &["graph", "--format", "dot", "--activity"],
        "dot",
        escaped_styled_dot,
        &[],
    );

    let help = env.cmd(&dir).args(["graph", "--help"]).output().unwrap();
    assert!(help.status.success());
    let help_text = String::from_utf8(help.stdout).unwrap();
    assert!(
        help_text.contains("--activity")
            && help_text.contains("--format dot")
            && help_text.contains("Dependency graph as mermaid or dot"),
        "{help_text}"
    );

    for bad in [
        &["graph", "--activity=true"][..],
        &["list", "--activity"],
        &["graph", "--activity", "--format", "png"],
    ] {
        let err = env.usage(&dir, bad);
        assert!(!err.is_empty(), "{bad:?}");
    }
    let bad_palette = env
        .cmd(&dir)
        .env("TASKS_PALETTE", "bogus")
        .args(["graph", "--activity"])
        .output()
        .unwrap();
    assert_eq!(bad_palette.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bad_palette.stderr).contains("TASKS_PALETTE"),
        "{}",
        String::from_utf8_lossy(&bad_palette.stderr)
    );

    // Oversized styled Mermaid advisory (> 50,000 UTF-16 units) with full source preserved.
    let mut big_env = TestEnv::new();
    let big_dir = big_env.init("big");
    for i in 1..=650u32 {
        let id = format!("big-{i:06x}");
        let title = format!("Normal-length task title {i:04} for graph export");
        write_record(
            &big_dir,
            &id,
            &title,
            "todo",
            &[],
            "2020-01-01T00:00:00Z",
            None,
        );
    }
    let warning = "Styled Mermaid source exceeds 50,000 UTF-16 units and may exceed the renderer limit. Use --format dot for large graphs.";
    let json = big_env.json(&big_dir, &["graph", "--activity"]);
    let text = json["text"].as_str().unwrap();
    assert!(text.encode_utf16().count() > 50_000);
    assert_eq!(warnings_of(&json), vec![warning]);
    let pretty = big_env
        .cmd(&big_dir)
        .args(["--pretty", "graph", "--activity"])
        .output()
        .unwrap();
    assert!(pretty.status.success());
    assert_eq!(
        String::from_utf8(pretty.stdout).unwrap(),
        format!("{text}\n")
    );
    let stderr = String::from_utf8(pretty.stderr).unwrap();
    assert_eq!(stderr.matches(warning).count(), 1, "{stderr}");
    // Plain Mermaid and styled DOT carry no size warning.
    assert!(warnings_of(&big_env.json(&big_dir, &["graph"])).is_empty());
    assert!(
        warnings_of(&big_env.json(&big_dir, &["graph", "--format", "dot", "--activity"]))
            .is_empty()
    );
}

#[test]
fn edit_clears_spec_plan_and_step_links() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_doc(&dir, "docs/specs/2026-08-29-s.md", "# S\n");
    write_doc(
        &dir,
        "docs/plans/2026-08-29-p.md",
        "### Task 1: one\n### Task 2: two\n",
    );
    let linked = |env: &TestEnv, title: &str, step: &str| {
        id_of(env.json(
            &dir,
            &["add", title, "--spec", "s", "--plan", "p", "--step", step],
        ))
    };
    let id = linked(&env, "Goal", "Task 1: one");
    let task = |env: &TestEnv, id: &str| env.json(&dir, &["show", id])["task"].clone();

    // A plan cannot go while a step still points into it; nothing is written.
    let before = env.read(&dir, &format!("tasks/{id}.md"));
    assert_eq!(env.fail(&dir, &["edit", &id, "--no-plan"]), "validation");
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), before);

    env.json(&dir, &["edit", &id, "--no-step"]);
    let shown = task(&env, &id);
    assert!(shown.get("step").is_none(), "{shown}");
    assert_eq!(shown["plan"], "docs/plans/2026-08-29-p.md");

    env.json(&dir, &["edit", &id, "--no-plan", "--no-spec"]);
    let shown = task(&env, &id);
    assert!(shown.get("plan").is_none(), "{shown}");
    assert!(shown.get("spec").is_none(), "{shown}");
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    for key in ["spec:", "plan:", "step:"] {
        assert!(!raw.contains(key), "{raw}");
    }

    // The escape hatch for a link whose heading is already gone, open or closed.
    let open = linked(&env, "Open", "Task 1: one");
    let dropped = linked(&env, "Dropped", "Task 2: two");
    env.json(&dir, &["drop", &dropped, "merged away"]);
    write_doc(&dir, "docs/plans/2026-08-29-p.md", "### Task 1: all\n");
    env.json(&dir, &["edit", &open, "--no-step"]);
    env.json(&dir, &["edit", &dropped, "--no-plan", "--no-step"]);
    assert!(task(&env, &open).get("step").is_none());
    assert!(task(&env, &dropped).get("plan").is_none());
    let check = env.check(&dir);
    assert_eq!(check["errors"], serde_json::json!([]), "{check}");

    // clap rejects each setter beside its clearer before any command runs
    for pair in [
        ["--spec", "s", "--no-spec"],
        ["--plan", "p", "--no-plan"],
        ["--step", "Task 1: all", "--no-step"],
    ] {
        env.cmd(&dir)
            .args(["edit", &open].iter().copied().chain(pair))
            .assert()
            .code(2);
    }
}

#[test]
fn closing_rules_walk_descendants() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A"]));
    let b = id_of(env.json(&dir, &["add", "B", "--parent", &a]));
    let c = id_of(env.json(&dir, &["add", "C", "--parent", &b]));
    assert_eq!(env.fail(&dir, &["done", &a]), "open_descendants");
    assert_eq!(env.fail(&dir, &["drop", &a]), "open_descendants");
    env.json(&dir, &["done", &b, "forced past c", "--force"]);
    assert_eq!(
        env.fail(&dir, &["done", &a]),
        "open_descendants",
        "c is still open under the force-closed b"
    );
    let out = env
        .cmd(&dir)
        .args(["drop", &a, "--force"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "drop has no override flag");
    env.json(&dir, &["done", &c]);
    env.json(&dir, &["done", &a]);
    assert_eq!(env.json(&dir, &["show", &a])["task"]["status"], "done");
}

#[test]
fn dep_on_an_existing_dependency_warns_and_keeps_its_stored_spelling() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(&sci, &["add", "B", "-p", "2"]));
    let c = id_of(env.json(&sci, &["add", "C", "-p", "2"]));
    let added = env.json(&sci, &["dep", &a, "--on", &b, "--on", &b]);
    assert_eq!(added["warnings"], serde_json::json!([]), "{added}");

    let again = env.json(&sci, &["dep", &a, "--on", &b]);
    assert_eq!(
        again["warnings"],
        serde_json::json!([format!(
            "{a} already depends on {b}; that dependency is unchanged"
        )])
    );

    alias_registry(&env, "old", "sci");
    let retired_b = b.replacen("sci-", "old-", 1);
    let through_alias = env.json(&sci, &["dep", &a, "--on", &retired_b]);
    let warning = through_alias["warnings"][0].as_str().unwrap();
    assert!(
        warning.starts_with(&format!(
            "{a} already depends on {b} (given as {retired_b})"
        )),
        "{warning}"
    );
    assert!(
        warning.contains("`tasks dep --rm` with either spelling"),
        "{warning}"
    );

    let a_path = sci.join("tasks").join(format!("{a}.md"));
    std::fs::write(
        &a_path,
        std::fs::read_to_string(&a_path).unwrap().replace(
            &format!("depends: [{b}]"),
            &format!("depends: [{retired_b}]"),
        ),
    )
    .unwrap();
    let stored_alias = env.json(&sci, &["dep", &a, "--on", &b, "--on", &c]);
    assert_eq!(stored_alias["warnings"].as_array().unwrap().len(), 1);
    let warning = stored_alias["warnings"][0].as_str().unwrap();
    assert!(
        warning.starts_with(&format!(
            "{a} already depends on {b} (stored as {retired_b})"
        )),
        "{warning}"
    );
    assert!(warning.contains("does not rewrite"), "{warning}");
    assert!(
        std::fs::read_to_string(&a_path)
            .unwrap()
            .contains(&format!("depends: [{retired_b}, {c}]"))
    );

    env.json(&sci, &["dep", &a, "--rm", &b]);
    assert_eq!(
        env.json(&sci, &["show", &a])["task"]["depends"],
        serde_json::json!([c])
    );
}

#[test]
fn dep_on_and_rm_together_swap_in_one_save_or_change_nothing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(&sci, &["add", "B", "-p", "2"]));
    let c = id_of(env.json(&sci, &["add", "C", "-p", "2"]));
    let d = id_of(env.json(&sci, &["add", "D", "-p", "2"]));
    env.json(&sci, &["dep", &a, "--on", &b, &d]);

    let swapped = env.json(&sci, &["dep", &a, "--on", &c, "--rm", &b]);
    assert_eq!(swapped["warnings"], serde_json::json!([]), "{swapped}");
    assert_eq!(
        env.json(&sci, &["show", &a])["task"]["depends"],
        serde_json::json!([d, c])
    );

    let a_path = sci.join("tasks").join(format!("{a}.md"));
    let before = std::fs::read_to_string(&a_path).unwrap();
    alias_registry(&env, "old", "sci");
    let retired_c = c.replacen("sci-", "old-", 1);
    assert_eq!(
        env.fail(&sci, &["dep", &a, "--on", &b, &c, "--rm", &retired_c]),
        "validation"
    );
    // A removal that is absent fails the whole batch, additions included.
    assert_eq!(
        env.fail(&sci, &["dep", &a, "--on", &b, "--rm", &b]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["dep", &a, "--on", &b, "--rm", &d, &b]),
        "validation"
    );
    // The final graph is what gets checked: b already depends on a.
    env.json(&sci, &["dep", &b, "--on", &a]);
    assert_eq!(
        env.fail(&sci, &["dep", &a, "--on", &b, "--rm", &d]),
        "cycle"
    );
    assert_eq!(std::fs::read_to_string(&a_path).unwrap(), before);
}

#[test]
fn edit_depends_appends_keeps_spellings_and_validates_the_final_graph() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let task = id_of(env.json(&sci, &["add", "Task", "-p", "2"]));
    let deps: Vec<String> = (0..6)
        .map(|n| id_of(env.json(&sci, &["add", &format!("Dep {n}"), "-p", "2"])))
        .collect();
    let task_path = sci.join("tasks").join(format!("{task}.md"));

    // A: five edges, then a sixth through edit: all six remain, the new one last.
    env.json(
        &sci,
        &[
            "dep", &task, "--on", &deps[0], &deps[1], &deps[2], &deps[3], &deps[4],
        ],
    );
    let added = env.json(&sci, &["edit", &task, "--depends", &deps[5]]);
    assert_eq!(added["warnings"], serde_json::json!([]), "{added}");
    assert_eq!(
        env.json(&sci, &["show", &task])["task"]["depends"],
        serde_json::json!(deps)
    );

    // An edit that changes other fields beside a present dependency must not say that
    // nothing changed.
    let mixed = env.json(&sci, &["edit", &task, "--depends", &deps[5], "-p", "1"]);
    assert_eq!(
        mixed["warnings"],
        serde_json::json!([format!(
            "{task} already depends on {}; that dependency is unchanged",
            deps[5]
        )])
    );
    assert_eq!(env.json(&sci, &["show", &task])["task"]["priority"], 1);

    // B: an already-present edge named by its retired spelling warns and keeps one edge.
    alias_registry(&env, "old", "sci");
    let retired = deps[0].replacen("sci-", "old-", 1);
    let again = env.json(&sci, &["edit", &task, "--depends", &retired]);
    let warning = again["warnings"][0].as_str().unwrap();
    assert!(
        warning.starts_with(&format!(
            "{task} already depends on {} (given as {retired})",
            deps[0]
        )),
        "{warning}"
    );
    // The reverse: the stored spelling is retired and the live one is supplied.
    std::fs::write(
        &task_path,
        std::fs::read_to_string(&task_path)
            .unwrap()
            .replacen(&deps[0], &retired, 1),
    )
    .unwrap();
    let live = env.json(&sci, &["edit", &task, "--depends", &deps[0]]);
    assert!(
        live["warnings"][0]
            .as_str()
            .unwrap()
            .contains(&format!("(stored as {retired})")),
        "{live}"
    );
    let text = std::fs::read_to_string(&task_path).unwrap();
    assert!(text.contains(&retired), "{text}");
    assert_eq!(
        env.json(&sci, &["show", &task])["task"]["depends"]
            .as_array()
            .unwrap()
            .len(),
        6
    );

    // C: a cycle, or an unresolvable id beside a valid one, changes nothing.
    let upstream = id_of(env.json(&sci, &["add", "Upstream", "-p", "2"]));
    let fresh = id_of(env.json(&sci, &["add", "Fresh", "-p", "2"]));
    env.json(&sci, &["dep", &upstream, "--on", &task]);
    let before = std::fs::read_to_string(&task_path).unwrap();
    assert_eq!(
        env.fail(&sci, &["edit", &task, "--depends", &upstream]),
        "cycle"
    );
    assert_eq!(
        env.fail(
            &sci,
            &[
                "edit",
                &task,
                "--depends",
                &fresh,
                "--depends",
                "sci-000000"
            ]
        ),
        "unresolvable_id"
    );
    assert_eq!(std::fs::read_to_string(&task_path).unwrap(), before);

    // D: a duplicate-only add still checks the final graph, so a stored unreachable
    // dependency fails it and the file stays as it was.
    std::fs::write(&task_path, before.replacen(&deps[1], "zzz-000001", 1)).unwrap();
    let before = std::fs::read_to_string(&task_path).unwrap();
    assert_eq!(
        env.fail(&sci, &["edit", &task, "--depends", &deps[2]]),
        "unresolvable_id"
    );
    assert_eq!(std::fs::read_to_string(&task_path).unwrap(), before);
}

#[test]
fn edit_no_depends_clears_and_with_depends_replaces() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let task = id_of(env.json(&sci, &["add", "Task", "-p", "2"]));
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(&sci, &["add", "B", "-p", "2"]));
    let c = id_of(env.json(&sci, &["add", "C", "-p", "2"]));
    env.json(&sci, &["dep", &task, "--on", &a, &b]);

    // Replace: exactly the ids given, and no warning for an id that was there before.
    let replaced = env.json(
        &sci,
        &[
            "edit",
            &task,
            "--no-depends",
            "--depends",
            &c,
            "--depends",
            &a,
        ],
    );
    assert_eq!(replaced["warnings"], serde_json::json!([]), "{replaced}");
    assert_eq!(
        env.json(&sci, &["show", &task])["task"]["depends"],
        serde_json::json!([c, a])
    );

    // A failed replacement keeps the old list: the clear is not saved on its own.
    let task_path = sci.join("tasks").join(format!("{task}.md"));
    let before = std::fs::read_to_string(&task_path).unwrap();
    assert_eq!(
        env.fail(
            &sci,
            &[
                "edit",
                &task,
                "--no-depends",
                "--depends",
                &b,
                "--depends",
                "sci-000000"
            ]
        ),
        "unresolvable_id"
    );
    assert_eq!(std::fs::read_to_string(&task_path).unwrap(), before);

    // A: clear, alone, walks no graph: an unreachable stored dependency goes too.
    std::fs::write(
        &task_path,
        std::fs::read_to_string(&task_path)
            .unwrap()
            .replacen(&c, "zzz-000001", 1),
    )
    .unwrap();
    // EDITOR=false: if `--no-depends` alone fell through to the editor path, the call
    // would fail here instead of hanging on an inherited editor.
    env.cmd(&sci)
        .env("EDITOR", "false")
        .args(["edit", &task, "--no-depends"])
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &task])["task"]
            .get("depends")
            .is_none()
    );
}

#[test]
fn stored_retired_references_resolve_detect_cycles_and_keep_their_spelling() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "2"]));
    let child = id_of(env.json(&sci, &["add", "Child", "-p", "2", "--parent", &goal]));
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(&sci, &["add", "B", "-p", "2"]));
    env.json(&sci, &["dep", &a, "--on", &b]);
    alias_registry(&env, "old", "sci");

    let retired_goal = goal.replacen("sci-", "old-", 1);
    let retired_child = child.replacen("sci-", "old-", 1);
    let retired_b = b.replacen("sci-", "old-", 1);
    let child_path = sci.join("tasks").join(format!("{child}.md"));
    let a_path = sci.join("tasks").join(format!("{a}.md"));
    std::fs::write(
        &child_path,
        std::fs::read_to_string(&child_path).unwrap().replace(
            &format!("parent: {goal}"),
            &format!("parent: {retired_goal}"),
        ),
    )
    .unwrap();
    std::fs::write(
        &a_path,
        std::fs::read_to_string(&a_path).unwrap().replace(
            &format!("depends: [{b}]"),
            &format!("depends: [{retired_b}]"),
        ),
    )
    .unwrap();

    let shown = env.json(&sci, &["show", &child]);
    assert_eq!(shown["parent"]["id"], goal);
    assert_eq!(env.json(&sci, &["show", &goal])["children"][0]["id"], child);
    assert_eq!(
        env.json(&sci, &["list", "--parent", &goal])["tasks"][0]["id"],
        child
    );
    assert_eq!(
        env.json(&sci, &["tree", &goal])["nodes"][0]["children"][0]["id"],
        child
    );

    env.json(&sci, &["note", &child, "unrelated"]);
    assert!(
        std::fs::read_to_string(&child_path)
            .unwrap()
            .contains(&format!("parent: {retired_goal}"))
    );

    assert_eq!(
        env.fail(&sci, &["edit", &goal, "--parent", &retired_child]),
        "cycle"
    );
    assert_eq!(env.fail(&sci, &["dep", &b, "--on", &a]), "cycle");
}

#[test]
fn edit_tags_append_and_remove_instead_of_replacing() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let tags = |env: &TestEnv, id: &str| env.json(&sci, &["show", id])["task"]["tags"].clone();
    let id = id_of(env.json(
        &sci,
        &["add", "Triage me", "--tag", "feedback", "--tag", "gap"],
    ));
    assert_eq!(tags(&env, &id), serde_json::json!(["feedback", "gap"]));

    // the reported bug: adding one tag kept the provenance tags
    env.json(&sci, &["edit", &id, "--tag", "cli"]);
    assert_eq!(
        tags(&env, &id),
        serde_json::json!(["feedback", "gap", "cli"])
    );
    // appending is idempotent
    env.json(&sci, &["edit", &id, "--tag", "cli", "--tag", "gap"]);
    assert_eq!(
        tags(&env, &id),
        serde_json::json!(["feedback", "gap", "cli"])
    );

    // removal is explicit, and naming a tag the task lacks is an error
    env.json(&sci, &["edit", &id, "--rm-tag", "gap"]);
    assert_eq!(tags(&env, &id), serde_json::json!(["feedback", "cli"]));
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--rm-tag", "gap"]),
        "validation"
    );

    // --no-tags clears, and pairs with --tag to reproduce a wholesale replace
    env.json(&sci, &["edit", &id, "--no-tags", "--tag", "cli"]);
    assert_eq!(tags(&env, &id), serde_json::json!(["cli"]));
    env.json(&sci, &["edit", &id, "--no-tags"]);
    assert!(env.json(&sci, &["show", &id])["task"].get("tags").is_none());

    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--no-tags", "--rm-tag", "cli"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "--no-tags and --rm-tag conflict"
    );
}

#[test]
fn parallel_is_set_by_flag_and_cleared_by_no_parallel() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    let plain = id_of(env.json(&dir, &["add", "Plain"]));
    assert_eq!(env.json(&dir, &["show", &plain])["task"]["parallel"], false);

    let marked = id_of(env.json(&dir, &["add", "Marked", "--parallel"]));
    assert_eq!(env.json(&dir, &["show", &marked])["task"]["parallel"], true);
    assert!(
        env.read(&dir, &format!("tasks/{marked}.md"))
            .contains("\nparallel: true\n"),
        "the key is written unquoted"
    );

    // An unrelated edit must not disturb the flag.
    env.json(&dir, &["edit", &marked, "-p", "1"]);
    assert_eq!(env.json(&dir, &["show", &marked])["task"]["parallel"], true);

    env.json(&dir, &["edit", &marked, "--no-parallel"]);
    assert_eq!(
        env.json(&dir, &["show", &marked])["task"]["parallel"],
        false
    );
    assert!(
        !env.read(&dir, &format!("tasks/{marked}.md"))
            .contains("parallel"),
        "the key is dropped, not written false"
    );

    env.json(&dir, &["edit", &plain, "--parallel"]);
    assert_eq!(env.json(&dir, &["show", &plain])["task"]["parallel"], true);
}

#[test]
fn parallel_and_no_parallel_conflict() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "A"]));
    let out = env
        .cmd(&dir)
        .args(["edit", &id, "--parallel", "--no-parallel"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "clap must reject the pair");
}

#[test]
fn editor_revalidation_keeps_the_edit_when_the_local_prefix_is_retired() {
    let mut env = TestEnv::new();
    let local = env.init("sci");
    let live = env.init("fresh");
    let id = id_of(env.json(&local, &["add", "Original"]));
    let original = env.read(&local, &format!("tasks/{id}.md"));
    let registry = env.home.path().join(".config/tasks/projects.toml");
    let editor = editor_script(
        &local,
        &format!(
            "sed -i 's/^title: Original$/title: Edited/' \"$1\"\nprintf '[projects]\\nfresh = \"{}\"\\n[aliases]\\nsci = \"fresh\"\\n' > \"{}\"",
            live.display(),
            registry.display()
        ),
    );
    let out = env
        .cmd(&local)
        .env("EDITOR", editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "editor wrote after its prefix was retired"
    );
    assert_eq!(err_kind(&out), "config");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(".edit.md"),
        "{error}"
    );
    assert_eq!(env.read(&local, &format!("tasks/{id}.md")), original);
    assert!(
        std::fs::read_dir(local.join("tasks"))
            .unwrap()
            .any(|entry| {
                let path = entry.unwrap().path();
                path.to_string_lossy().ends_with(".edit.md")
                    && std::fs::read_to_string(path)
                        .unwrap()
                        .contains("title: Edited")
            })
    );
}

#[test]
fn start_on_a_closed_task_names_the_reopen_edit() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let done = id_of(env.json(&sci, &["add", "Done"]));
    env.json(&sci, &["done", &done]);
    let dropped = id_of(env.json(&sci, &["add", "Dropped"]));
    env.json(&sci, &["drop", &dropped, "not needed"]);

    for (id, status) in [(&done, "done"), (&dropped, "dropped")] {
        let err = error_of(&env, &sci, &["start", id]);
        assert_eq!(err["error"]["kind"], "invalid_transition");
        assert_eq!(
            err["error"]["detail"],
            format!("invalid transition {status} -> doing (`tasks edit {id} --status todo` first)")
        );
        assert_eq!(env.json(&sci, &["show", id])["task"]["status"], status);
        // The named edit is the reopen path.
        env.json(&sci, &["edit", id, "--status", "todo"]);
        env.json(&sci, &["start", id]);
        assert_eq!(env.json(&sci, &["show", id])["task"]["status"], "doing");
    }

    // A closed recurrence still reopens straight to doing.
    let cadence = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    env.json(&sci, &["done", &cadence]);
    env.json(&sci, &["start", &cadence]);
    assert_eq!(
        env.json(&sci, &["show", &cadence])["task"]["status"],
        "doing"
    );
}

#[test]
fn process_round_trips_and_rejects_invalid_edits() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T", "--process", "direct"]));
    let path = dir.join(format!("tasks/{id}.md"));
    assert_eq!(env.json(&dir, &["show", &id])["task"]["process"], "direct");
    env.json(&dir, &["edit", &id, "--process", "planned"]);
    env.json(&dir, &["note", &id, "retain choice"]);
    assert_eq!(env.json(&dir, &["show", &id])["task"]["process"], "planned");
    let before = std::fs::read(&path).unwrap();
    let err = env.usage(&dir, &["edit", &id, "--process", "auto"]);
    assert!(err.contains("--process") && err.contains("auto"), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let out = env
        .cmd(&dir)
        .args(["edit", &id, "--process", "direct", "--no-process"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    env.json(&dir, &["edit", &id, "--no-process"]);
    env.json(&dir, &["note", &id, "retain absence"]);
    let task = env.json(&dir, &["show", &id]);
    assert!(task["task"].get("process").is_none());
    assert!(
        !std::fs::read_to_string(&path)
            .unwrap()
            .contains("\nprocess:")
    );
    let err = env.usage(&dir, &["add", "Bad", "--process", "auto"]);
    assert!(err.contains("--process") && err.contains("auto"), "{err}");
    assert_eq!(
        env.json(&dir, &["list"])["tasks"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        env.complete_values(&dir, "bash", 4, &["tasks", "add", "T", "--process", ""]),
        vec!["direct", "planned"]
    );
    assert!(
        env.complete_values(&dir, "zsh", 4, &["tasks", "edit", &id, "--process", ""])
            .iter()
            .any(|value| value.starts_with("planned"))
    );

    let editor = editor_script(&dir, "sed -i '/^priority:/a process: direct' \"$1\"");
    env.cmd(&dir)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    assert_eq!(env.json(&dir, &["show", &id])["task"]["process"], "direct");
    let before = std::fs::read(&path).unwrap();
    let editor = editor_script(&dir, "sed -i 's/process: direct/process: auto/' \"$1\"");
    env.cmd(&dir)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .failure();
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn process_survives_ready_and_parked_next() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T", "--process", "planned"]));
    assert_eq!(env.json(&dir, &["ready"])["tasks"][0]["process"], "planned");
    assert_eq!(env.json(&dir, &["prime"])["ready"][0]["process"], "planned");
    assert_eq!(
        env.json(&dir, &["next"])["next"]["task"]["process"],
        "planned"
    );
    assert!(env.pretty(&dir, &["ready"]).contains("planned"));
    assert_eq!(
        overview_value(&env.pretty(&dir, &["next"]), "process").as_deref(),
        Some("planned")
    );
    env.json(&dir, &["park", &id, "resume here"]);
    let parked = env.json(&dir, &["list", "--parked"]);
    assert_eq!(parked["tasks"][0]["process"], "planned");
    assert_eq!(parked["tasks"][0]["phase"], "implementing");
    assert_eq!(
        env.json(&dir, &["next"])["next"]["task"]["process"],
        "planned"
    );
    assert!(
        env.pretty(&dir, &["list", "--parked"])
            .contains("implementing")
    );
    env.json(&dir, &["edit", &id, "--no-process"]);
    assert_eq!(
        overview_value(&env.pretty(&dir, &["show", &id]), "process").as_deref(),
        Some("unassessed")
    );
    assert!(
        env.json(&dir, &["list", "--parked"])["tasks"][0]
            .get("process")
            .is_none()
    );
    assert_eq!(env.json(&dir, &["next"])["next"]["task"]["id"], id);

    // A surviving park with no record also omits unset fields.
    std::fs::remove_file(dir.join(format!("tasks/{id}.md"))).unwrap();
    let unresolved = env.json(&dir, &["list", "--parked"]);
    assert!(unresolved["tasks"][0].get("process").is_none());
}

#[test]
fn process_does_not_change_selection_or_starting() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let first = id_of(env.json(&dir, &["add", "First", "-p", "1"]));
    let second = id_of(env.json(&dir, &["add", "Second", "-p", "2"]));
    for process in ["planned", "direct"] {
        env.json(&dir, &["edit", &second, "--process", process]);
        let ready = env.json(&dir, &["ready"]);
        let ids: Vec<_> = ready["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, [first.as_str(), second.as_str()]);
        assert!(ready["tasks"][0].get("process").is_none());
        assert_eq!(env.json(&dir, &["next"])["next"]["task"]["id"], first);
    }
    env.json(&dir, &["start", &first]);
    assert!(
        env.json(&dir, &["show", &first])["task"]
            .get("process")
            .is_none()
    );
}

#[test]
fn edit_never_reads_tasks_agent_and_agent_flags_replace_and_clear() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Plain", "-p", "2"]));

    env.cmd(&sci)
        .args(["edit", &id, "--title", "Renamed"])
        .env("TASKS_AGENT", "crush/kimi-k3")
        .assert()
        .success();
    assert!(
        env.json(&sci, &["show", &id])["task"]["agent"].is_null(),
        "an edit under the variable does not claim creation"
    );

    env.json(&sci, &["edit", &id, "--agent", "codex/gpt-6"]);
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["agent"],
        "codex/gpt-6"
    );
    env.json(&sci, &["edit", &id, "--no-agent"]);
    assert!(env.json(&sci, &["show", &id])["task"]["agent"].is_null());
    assert!(!env.read(&sci, &format!("tasks/{id}.md")).contains("agent:"));

    assert_eq!(env.fail(&sci, &["edit", &id, "--agent", ""]), "validation");
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--agent", "a\nb"]),
        "validation"
    );
    env.cmd(&sci)
        .args(["edit", &id, "--agent", "x", "--no-agent"])
        .assert()
        .code(2);

    // an editor save is validated through the record parser: an empty value is refused
    // and the record is left as it was
    env.json(&sci, &["edit", &id, "--agent", "codex/gpt-6"]);
    let editor = editor_script(&sci, "sed -i 's|^agent: .*$|agent: \"\"|' \"$1\"");
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &editor)
        .output()
        .unwrap();
    assert!(!out.status.success(), "{}", err_detail(&out));
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["agent"],
        "codex/gpt-6"
    );

    // a value with reserved characters is quoted on disk and round-trips byte for byte
    env.json(
        &sci,
        &["edit", &id, "--agent", "crush/kimi-k3 [nightly]: b"],
    );
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["agent"],
        "crush/kimi-k3 [nightly]: b"
    );
    assert!(
        env.read(&sci, &format!("tasks/{id}.md"))
            .contains("\nagent: \"crush/kimi-k3 [nightly]: b\"\n")
    );
}

#[test]
fn an_earlier_lane_wins_a_contested_exclusive_need_without_reordering_next() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let first_lane = id_of(env.json(&sci, &["add", "First lane", "--lane", "-p", "1"]));
    let a1 = id_of(env.json(
        &sci,
        &[
            "add",
            "A1",
            "--parent",
            &first_lane,
            "--need",
            "quiet",
            "-p",
            "2",
        ],
    ));
    let second_lane = id_of(env.json(&sci, &["add", "Second lane", "--lane", "-p", "2"]));
    let b1 = id_of(env.json(
        &sci,
        &[
            "add",
            "B1",
            "--parent",
            &second_lane,
            "--need",
            "quiet",
            "-p",
            "0",
        ],
    ));
    let b2 = id_of(env.json(&sci, &["add", "B2", "--parent", &second_lane, "-p", "3"]));

    let view = env.json(&sci, &["lanes"]);
    let rows = view["lanes"].as_array().unwrap();
    assert_eq!(rows[0]["pick"]["id"], a1);
    assert_eq!(
        rows[1]["pick"]["id"], b2,
        "the later lane picks its next step"
    );
    assert_eq!(
        rows[1]["held"],
        serde_json::json!([{"id": b1, "need": "quiet", "holder": a1, "by": "pick"}])
    );
    assert_eq!(rows[1]["causes"], serde_json::json!({"held": 1}));
    assert_eq!(rows[1]["steps"], 0);
    assert_eq!(
        env.json(&sci, &["next"])["next"]["task"]["id"],
        b1,
        "lane order never reorders next"
    );

    env.json(&sci, &["drop", &b2, "not needed"]);
    let view = env.json(&sci, &["lanes"]);
    assert_eq!(view["lanes"][1]["state"], "held");
    assert_eq!(view["lanes"][1]["pick"], serde_json::Value::Null);
}

#[test]
fn dependency_resolver_preserves_local_and_foreign_authority() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let blocker = id_of(env.json(&sci, &["add", "Blocker", "-p", "2"]));
    let consumer = id_of(env.json(&sci, &["add", "Consumer", "-p", "2"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign", "-p", "2"]));
    env.json(&sci, &["dep", &consumer, "--on", &blocker]);
    env.json(&sci, &["dep", &consumer, "--on", &foreign]);
    let scratch = tempfile::tempdir().unwrap();
    let sci_tree = scratch.path().join("sci-tree");
    let fam_tree = scratch.path().join("fam-tree");
    isolated_worktree(&env, &sci, &sci_tree);
    isolated_worktree(&env, &fam, &fam_tree);

    // The registered sci root closes the blocker the worktree still holds open.
    env.json(&sci, &["done", &blocker, "registered copy"]);
    let ready = |dir: &std::path::Path| -> Vec<String> {
        env.json(dir, &["ready"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    let refusal = |dir: &std::path::Path| -> String {
        let out = env
            .cmd(dir)
            .args(["done", &consumer, "x"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{out:?}");
        String::from_utf8_lossy(&out.stderr).into_owned()
    };

    // The worktree's own file answers for its prefix, in the captured scan (ready) and in
    // the write-side check (done); the registered root answers for the foreign prefix.
    assert!(!ready(&sci_tree).contains(&consumer));
    let err = refusal(&sci_tree);
    assert!(err.contains("open_dependencies"), "{err}");
    assert!(err.contains(&blocker) && err.contains(&foreign), "{err}");

    // Closing the registered fam copy releases the foreign edge although a fam worktree
    // still holds it open, while the worktree's own open blocker holds the consumer.
    env.json(&fam, &["done", &foreign, "registered copy"]);
    assert!(!ready(&sci_tree).contains(&consumer));
    let err = refusal(&sci_tree);
    assert!(err.contains(&blocker) && !err.contains(&foreign), "{err}");
}

#[test]
fn done_and_note_refuse_multiline_text_and_point_to_tasks_attach() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Verify output"]));
    env.json(&dir, &["start", &id]);

    for cmd in ["done", "note"] {
        let out = env
            .cmd(&dir)
            .args([cmd, &id, "line one\nline two"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{cmd}: {out:?}");
        assert_eq!(err_kind(&out), "validation", "{cmd}");
        let detail = err_detail(&out);
        assert!(
            detail.contains("keep the message to one line")
                && detail.contains(&format!(
                    "tasks attach {id} - --name <file> --caption \"<what it shows>\""
                )),
            "{cmd}: {detail}"
        );
    }
    assert_eq!(env.json(&dir, &["show", &id])["task"]["status"], "doing");
}
