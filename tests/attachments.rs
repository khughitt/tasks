mod common;
use common::{TestEnv, git};
use sha2::Digest;
use std::path::{Path, PathBuf};

#[test]
fn attachments_git_fixtures_ignore_hostile_environment() {
    if common::git_fixture::hostile_parent("attachments_git_fixtures_ignore_hostile_environment") {
        return;
    }
    rename_moves_attachment_directories_with_their_records();
}

fn id_of(v: serde_json::Value) -> String {
    v["id"].as_str().unwrap().to_string()
}

fn write(path: &Path, bytes: &[u8]) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    path.to_path_buf()
}

/// The note texts after the leading `created` note every `add` writes.
fn notes(env: &TestEnv, dir: &Path, id: &str) -> Vec<String> {
    let all: Vec<String> = env.json(dir, &["show", id])["task"]["notes"]
        .as_array()
        .map(|notes| {
            notes
                .iter()
                .map(|note| note["text"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(all.first().map(String::as_str), Some("created"), "{all:?}");
    all[1..].to_vec()
}

fn set_cap(dir: &Path, bytes: u64) {
    let config = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(&format!("\n[attachments]\nmax_bytes = {bytes}\n"));
    std::fs::write(config, text).unwrap();
}

fn stored(dir: &Path, id: &str, name: &str) -> PathBuf {
    dir.join("tasks/files").join(id).join(name)
}

#[test]
fn attach_copies_a_file_and_records_a_ledger_note() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/before.png"), b"png bytes");
    let out = env.json(
        &dir,
        &[
            "attach",
            &id,
            source.to_str().unwrap(),
            "--caption",
            "the stale row",
        ],
    );
    assert_eq!(out["id"], id);
    assert_eq!(out["files"].as_array().unwrap().len(), 1);
    assert!(out.get("file").is_none());
    assert_eq!(out["files"][0]["name"], "before.png");
    assert_eq!(out["files"][0]["bytes"], 9);
    let path = stored(&dir, &id, "before.png");
    assert_eq!(out["files"][0]["path"], path.display().to_string());
    assert_eq!(std::fs::read(&path).unwrap(), b"png bytes");
    assert_eq!(
        notes(&env, &dir, &id),
        ["attached: before.png (9 bytes): the stale row"]
    );
}

#[test]
fn attach_batch_copies_each_file_with_its_own_ledger_note() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let a = write(&dir.join("scratch/a.png"), b"one");
    let b = write(&dir.join("scratch/b.txt"), b"second");
    let out = env.json(
        &dir,
        &[
            "attach",
            &id,
            a.to_str().unwrap(),
            b.to_str().unwrap(),
            "--caption",
            "chosen evidence",
        ],
    );
    assert_eq!(
        out["files"],
        serde_json::json!([
            {"name": "a.png", "path": stored(&dir, &id, "a.png"), "bytes": 3},
            {"name": "b.txt", "path": stored(&dir, &id, "b.txt"), "bytes": 6}
        ])
    );
    assert_eq!(std::fs::read(stored(&dir, &id, "a.png")).unwrap(), b"one");
    assert_eq!(
        std::fs::read(stored(&dir, &id, "b.txt")).unwrap(),
        b"second"
    );
    assert_eq!(
        notes(&env, &dir, &id),
        [
            "attached: a.png (3 bytes): chosen evidence",
            "attached: b.txt (6 bytes): chosen evidence"
        ]
    );
}

#[test]
fn attach_transaction_stamps_only_caller_notes_and_preserves_order() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write(&dir.join("z.txt"), b"z");
    write(&dir.join("a.txt"), b"aa");
    env.cmd(&dir)
        .env("CODEX_THREAD_ID", "review-session")
        .args([
            "attach",
            &id,
            "z.txt",
            "a.txt",
            "--note",
            "  first: café\t ",
            "--note",
            "second",
            "--stamp",
        ])
        .assert()
        .success();
    let shown = env.json(&dir, &["show", &id]);
    let added = &shown["task"]["notes"].as_array().unwrap()[1..];
    assert_eq!(
        added
            .iter()
            .map(|n| n["text"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "attached: z.txt (1 bytes)",
            "attached: a.txt (2 bytes)",
            "  first: café",
            "second"
        ]
    );
    for ledger in &added[..2] {
        assert!(ledger.get("harness_session").is_none());
    }
    for caller in &added[2..] {
        assert_eq!(caller["harness_session"], "codex:review-session");
        assert_eq!(caller["harness_session_source"], "CODEX_THREAD_ID");
    }
}

#[test]
fn attach_transaction_rejects_an_invalid_later_note_before_writing() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write(&dir.join("a.txt"), b"abc");
    let record = dir.join(format!("tasks/{id}.md"));
    let before = std::fs::read(&record).unwrap();
    for (text, error) in [
        (" \t", "validation"),
        ("line one\nline two", "validation"),
        ("retained: ordinary prose", "retained_input"),
    ] {
        assert_eq!(
            env.fail(
                &dir,
                &["attach", &id, "a.txt", "--note", "valid", "--note", text]
            ),
            error
        );
        assert_eq!(std::fs::read(&record).unwrap(), before);
        assert!(!stored(&dir, &id, "a.txt").exists());
    }
}

#[test]
fn attach_transaction_refuses_a_recorded_name_even_when_the_file_is_missing() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write(&dir.join("reserved.json"), b"one");
    env.json(&dir, &["attach", &id, "reserved.json"]);
    std::fs::remove_file(stored(&dir, &id, "reserved.json")).unwrap();
    write(&dir.join("report.md"), b"two");
    assert_eq!(
        env.fail(
            &dir,
            &[
                "attach",
                &id,
                "report.md",
                "reserved.json",
                "--note",
                "retry"
            ]
        ),
        "attachment_exists"
    );
    assert_eq!(
        notes(&env, &dir, &id),
        ["attached: reserved.json (3 bytes)"]
    );
    assert!(!stored(&dir, &id, "report.md").exists());
    assert!(!stored(&dir, &id, "reserved.json").exists());
}

#[cfg(debug_assertions)]
#[test]
fn attach_transaction_recovers_at_every_write_on_the_first_show_or_attach() {
    for (boundary, committed) in [
        ("staged:1", false),
        ("staged:2", false),
        ("probed", false),
        ("saved", true),
        ("published:1", true),
        ("published:2", true),
    ] {
        for first in ["show", "attach"] {
            let mut env = TestEnv::new();
            let dir = env.init("dot");
            common::configure_color(&dir);
            let id = id_of(env.json(&dir, &["add", "T"]));
            write(&dir.join("marker.json"), b"old");
            write(&dir.join("report.md"), b"old report");
            env.cmd(&dir)
                .env("TASKS_ATTACH_STOP_AFTER", boundary)
                .args([
                    "attach",
                    &id,
                    "marker.json",
                    "report.md",
                    "--note",
                    "original",
                ])
                .assert()
                .code(86);
            if !committed {
                assert!(!stored(&dir, &id, "marker.json").exists(), "{boundary}");
                assert!(!stored(&dir, &id, "report.md").exists(), "{boundary}");
            }
            // No tasks command may repair the state before the designated first observer.
            write(&dir.join("marker.json"), b"new");
            write(&dir.join("report.md"), b"new report");
            let retry = ["attach", &id, "marker.json", "report.md", "--note", "retry"];
            let (marker, report, note) = if committed {
                (b"old", b"old report", "original")
            } else {
                (b"new", b"new report", "retry")
            };
            let first_show = if first == "show" {
                Some(env.json(&dir, &["show", &id]))
            } else {
                if committed {
                    assert_eq!(env.fail(&dir, &retry), "attachment_exists", "{boundary}");
                } else {
                    env.json(&dir, &retry);
                }
                None
            };
            // A second show could otherwise conceal an attach that skipped recovery.
            if committed || first == "attach" {
                assert_eq!(
                    std::fs::read(stored(&dir, &id, "marker.json")).unwrap(),
                    marker
                );
                assert_eq!(
                    std::fs::read(stored(&dir, &id, "report.md")).unwrap(),
                    report
                );
            }
            let shown = first_show.unwrap_or_else(|| env.json(&dir, &["show", &id]));
            assert_eq!(
                shown["warnings"],
                serde_json::json!([]),
                "{boundary} {first}: {shown}"
            );
            let texts: Vec<_> = shown["task"]["notes"].as_array().unwrap()[1..]
                .iter()
                .map(|n| n["text"].as_str().unwrap())
                .collect();
            if !committed && first == "show" {
                assert!(texts.is_empty(), "{boundary}: {texts:?}");
                assert!(shown.get("files").is_none(), "{boundary}: {shown}");
                assert!(!stored(&dir, &id, "marker.json").exists());
                assert!(!stored(&dir, &id, "report.md").exists());
                continue;
            }
            assert_eq!(
                texts,
                [
                    "attached: marker.json (3 bytes)",
                    "attached: report.md (10 bytes)",
                    note
                ],
                "{boundary} {first}"
            );
            assert_eq!(shown["files"].as_array().unwrap().len(), 2);
            assert_eq!(shown["files"][0]["name"], "marker.json");
            assert_eq!(shown["files"][1]["name"], "report.md");
        }
    }
}

#[cfg(debug_assertions)]
#[test]
fn attach_transaction_eligibility_recovers_before_reading_paths() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let other = id_of(env.json(&dir, &["add", "Other"]));
    write(&dir.join("report.md"), b"report");
    env.cmd(&dir)
        .env("TASKS_ATTACH_STOP_AFTER", "saved")
        .args(["attach", &id, "report.md"])
        .assert()
        .code(86);
    let path = format!("tasks/files/{id}/report.md");
    env.json(
        &dir,
        &["attachments", &format!("tasks/files/{other}/receipt")],
    );
    assert!(
        !dir.join(&path).exists(),
        "querying another owner recovered this task"
    );
    let out = env.json(&dir, &["attachments", &path]);
    assert_eq!(out["attachments"][0]["eligible"], true, "{out}");
    assert_eq!(std::fs::read(dir.join(path)).unwrap(), b"report");
}

#[cfg(debug_assertions)]
#[test]
fn attach_transaction_resolve_leaves_a_pending_attachment_alone() {
    use std::os::unix::fs::PermissionsExt;
    fn tree(dir: &Path, found: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                tree(&path, found);
            } else {
                found.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let other = env.init("other");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write(&dir.join("report.md"), b"report");
    env.cmd(&dir)
        .env("TASKS_ATTACH_STOP_AFTER", "saved")
        .args(["attach", &id, "report.md"])
        .assert()
        .code(86);
    let journals = env.home.path().join(".local/state/tasks/attach");
    let snapshot = || {
        let mut found = std::collections::BTreeMap::new();
        tree(&dir, &mut found);
        tree(&journals, &mut found);
        found
    };
    let before = snapshot();
    assert!(before.keys().any(|path| path.starts_with(&journals)));

    // A read of the record would fail and show as the row's entry_error.
    let record = dir.join(format!("tasks/{id}.md"));
    let mode = std::fs::metadata(&record).unwrap().permissions();
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o000)).unwrap();
    let answers = [
        env.json(&other, &["resolve", "dot", "other"]),
        env.json(&other, &["resolve", "--all"]),
        serde_json::from_slice(
            &env.cmd(&other)
                .args(["resolve", "--stdin"])
                .write_stdin("other\ndot\n")
                .assert()
                .success()
                .get_output()
                .stdout,
        )
        .unwrap(),
    ];
    std::fs::set_permissions(&record, mode).unwrap();
    for answer in answers {
        assert_eq!(answer["warnings"], serde_json::json!([]), "{answer}");
        for row in answer["results"].as_array().unwrap() {
            assert!(row["entry"].is_object(), "{row}");
        }
    }
    assert_eq!(snapshot(), before);

    // `notices` rereads the config behind a registration that no longer matches it.
    let registry = env.home.path().join(".config/tasks/projects.toml");
    let registered = std::fs::read_to_string(&registry).unwrap();
    let renamed = registered.replace("dot = ", "dox = ");
    assert_ne!(renamed, registered);
    std::fs::write(&registry, renamed).unwrap();
    env.json(&other, &["notices"]);
    assert_eq!(snapshot(), before);
    std::fs::write(&registry, registered).unwrap();

    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["files"][0]["name"], "report.md", "{shown}");
    assert_eq!(
        std::fs::read(dir.join(format!("tasks/files/{id}/report.md"))).unwrap(),
        b"report"
    );
    assert!(!snapshot().keys().any(|path| path.starts_with(&journals)));
}

#[test]
fn attach_snapshot_in_flight_show_keeps_its_ledger_and_files_together() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    common::configure_color(&dir);
    let docs = common::docs::DocFixture::new(&env, "### Task 1: review\n");
    let id = id_of(env.json(
        &dir,
        &[
            "add",
            "T",
            "--plan",
            "stub:plan",
            "--step",
            "Task 1: review",
        ],
    ));
    write(&dir.join("round.json"), b"round");
    // show fetches the plan step after loading the task. Commit a real attachment
    // during that fetch, before returning the provider's normal response.
    let provider = std::fs::read_to_string(&docs.script).unwrap();
    let publish = r#"if [ ! -f "$HOME/published.json" ]; then
    "$TEST_TASKS" attach "$TEST_ID" round.json --note "review complete" > "$HOME/published.json" || exit 1
fi
"#;
    std::fs::write(&docs.script, publish.to_owned() + &provider).unwrap();
    let out = env
        .cmd(&dir)
        .env("TEST_TASKS", env!("CARGO_BIN_EXE_tasks"))
        .env("TEST_ID", &id)
        .args(["show", &id])
        .assert()
        .success()
        .get_output()
        .clone();
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shown["step_found"], true, "{shown}");
    assert_eq!(
        std::fs::read(stored(&dir, &id, "round.json")).unwrap(),
        b"round"
    );
    let note_texts = shown["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["text"].as_str().unwrap())
        .collect::<Vec<_>>();
    let expected = if shown.get("files").is_some() {
        assert_eq!(shown["files"][0]["name"], "round.json");
        vec![
            "created",
            "attached: round.json (5 bytes)",
            "review complete",
        ]
    } else {
        vec!["created"]
    };
    assert_eq!(note_texts, expected, "{shown}");
    assert_eq!(shown["warnings"], serde_json::json!([]), "{shown}");
}

#[cfg(all(unix, debug_assertions))]
#[test]
fn attach_snapshot_eligibility_refuses_pending_publication_with_symlink_owner() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    write(&dir.join("report.md"), b"report");
    env.cmd(&dir)
        .env("TASKS_ATTACH_STOP_AFTER", "saved")
        .args(["attach", &id, "report.md"])
        .assert()
        .code(86);
    let record = dir.join(format!("tasks/{id}.md"));
    let original = dir.join("original.md");
    std::fs::rename(&record, &original).unwrap();
    std::os::unix::fs::symlink(&original, &record).unwrap();
    let path = format!("tasks/files/{id}/report.md");
    let out = env.cmd(&dir).args(["attachments", &path]).output().unwrap();
    if out.status.success() {
        let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let row = &result["attachments"][0];
        assert_eq!(row["eligible"], false);
        assert_eq!(row["problems"][0]["kind"], "attachment_unsafe");
    } else {
        assert_eq!(common::err_kind(&out), "attachment_unsafe");
    }
    assert!(
        !dir.join(&path).exists(),
        "unsafe owner allowed publication"
    );
    std::fs::remove_file(&record).unwrap();
    std::fs::rename(&original, &record).unwrap();
    let result = env.json(&dir, &["attachments", &path]);
    assert_eq!(result["attachments"][0]["eligible"], true);
    assert_eq!(std::fs::read(dir.join(path)).unwrap(), b"report");
}

#[test]
fn attach_transaction_concurrent_round_writers_record_only_the_winner() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let lock = common::hold_project_lock(&env, "dot");
    let writers = ["alice", "brian"].map(|writer| {
        let marker = write(&dir.join(writer).join("round.json"), writer.as_bytes());
        let child = env
            .raw(&dir)
            .args(["attach", &id, marker.to_str().unwrap(), "--note", writer])
            .spawn()
            .unwrap();
        (writer, child)
    });
    drop(lock);
    let mut winners = Vec::new();
    for (writer, child) in writers {
        let result = common::reap(child, common::REAP).expect("attach must finish");
        if result.status.success() {
            winners.push(writer);
        } else {
            assert_eq!(common::err_kind(&result), "attachment_exists");
        }
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(
        std::fs::read(stored(&dir, &id, "round.json")).unwrap(),
        winners[0].as_bytes()
    );
    assert_eq!(
        notes(&env, &dir, &id),
        ["attached: round.json (5 bytes)", winners[0]]
    );
}

#[test]
fn attach_batch_preflights_every_source_before_writing() {
    for (case, expected) in [
        ("duplicate", "attachment_exists"),
        ("oversize", "attachment_too_large"),
        ("invalid-name", "invalid_attachment_name"),
        ("missing", "io"),
        ("collision", "attachment_exists"),
        ("live", "attachment_exists"),
    ] {
        let mut env = TestEnv::new();
        let dir = env.init("dot");
        set_cap(&dir, 4);
        let id = id_of(env.json(&dir, &["add", "T"]));
        let a = write(&dir.join("scratch/a.txt"), b"one");
        let b = match case {
            "duplicate" => write(&dir.join("other/a.txt"), b"two"),
            "oversize" => write(&dir.join("scratch/b.txt"), b"large"),
            "invalid-name" => write(&dir.join("scratch/bad name"), b"two"),
            "missing" => dir.join("scratch/missing.txt"),
            "collision" | "live" => {
                write(&stored(&dir, &id, "b.txt"), b"old");
                write(&dir.join("scratch/b.txt"), b"new")
            }
            _ => unreachable!(),
        };
        if case == "live" {
            env.json(
                &dir,
                &["attach", &id, stored(&dir, &id, "b.txt").to_str().unwrap()],
            );
        }
        let record = dir.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&record).unwrap();
        assert_eq!(
            env.fail(
                &dir,
                &["attach", &id, a.to_str().unwrap(), b.to_str().unwrap()]
            ),
            expected,
            "{case}"
        );
        assert!(!stored(&dir, &id, "a.txt").exists(), "{case}");
        assert_eq!(std::fs::read(&record).unwrap(), before, "{case}");
        if case == "collision" || case == "live" {
            assert_eq!(std::fs::read(stored(&dir, &id, "b.txt")).unwrap(), b"old");
        } else {
            assert!(!dir.join("tasks/files").exists(), "{case}");
        }
    }
}

#[cfg(unix)]
#[test]
fn attach_batch_refuses_an_unsafe_later_target_without_writing() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let a = write(&dir.join("scratch/a.txt"), b"one");
    let b = write(&dir.join("scratch/b.txt"), b"two");
    let target = stored(&dir, &id, "b.txt");
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&b, &target).unwrap();
    assert_eq!(
        env.fail(
            &dir,
            &["attach", &id, a.to_str().unwrap(), b.to_str().unwrap()]
        ),
        "attachment_unsafe"
    );
    assert!(!stored(&dir, &id, "a.txt").exists());
    assert!(target.is_symlink());
    assert_eq!(std::fs::read(b).unwrap(), b"two");
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn attach_batch_pretty_prints_one_path_per_source_in_order() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let a = write(&dir.join("scratch/z.txt"), b"one");
    let b = write(&dir.join("scratch/a.txt"), b"two");
    let out = env.pretty(
        &dir,
        &["attach", &id, a.to_str().unwrap(), b.to_str().unwrap()],
    );
    assert_eq!(
        out,
        format!(
            "{}\n{}\n",
            stored(&dir, &id, "z.txt").display(),
            stored(&dir, &id, "a.txt").display()
        )
    );
}

#[test]
fn attach_batch_refuses_single_source_options_before_reading() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    // Missing paths ensure restrictions are checked before opening a source.
    assert_eq!(
        env.fail(&dir, &["attach", &id, "a", "b", "--name", "chosen.txt"]),
        "validation"
    );
    for paths in [["-", "a"], ["a", "-"], ["-", "-"]] {
        assert_eq!(
            env.fail(
                &dir,
                &["attach", &id, paths[0], paths[1], "--name", "stdin.txt"]
            ),
            "validation"
        );
    }
    env.usage(&dir, &["attach", &id, "a", "b", "--clipboard"]);
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn attach_accepts_an_empty_file_and_names_it_with_name() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/empty"), b"");
    env.json(
        &dir,
        &[
            "attach",
            &id,
            source.to_str().unwrap(),
            "--name",
            "empty.txt",
        ],
    );
    assert_eq!(notes(&env, &dir, &id), ["attached: empty.txt (0 bytes)"]);
}

#[test]
fn attach_from_stdin_needs_a_name() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    assert_eq!(
        env.fail(&dir, &["attach", &id, "-"]),
        "invalid_attachment_name"
    );
    let out = env
        .cmd(&dir)
        .args(["attach", &id, "-", "--name", "piped.png"])
        .write_stdin(b"from stdin".to_vec())
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        std::fs::read(stored(&dir, &id, "piped.png")).unwrap(),
        b"from stdin"
    );
}

#[test]
fn attach_validates_the_caption_before_reading_stdin() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    assert_eq!(
        env.fail(
            &dir,
            &[
                "attach",
                &id,
                "-",
                "--name",
                "a.png",
                "--caption",
                "two\nlines"
            ]
        ),
        "validation"
    );
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn attach_rejects_invalid_names() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    let long = "a".repeat(129);
    for name in [".hidden", "a/b", "sp ace", "colon:png", "", long.as_str()] {
        assert_eq!(
            env.fail(
                &dir,
                &["attach", &id, source.to_str().unwrap(), "--name", name]
            ),
            "invalid_attachment_name",
            "{name:?}"
        );
    }
    assert!(!dir.join("tasks/files").exists());
}

#[test]
fn attach_rejects_a_blank_caption() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    for caption in ["", "  "] {
        assert_eq!(
            env.fail(
                &dir,
                &[
                    "attach",
                    &id,
                    source.to_str().unwrap(),
                    "--caption",
                    caption
                ]
            ),
            "validation",
            "{caption:?}"
        );
    }
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn attach_fails_before_writing_on_bad_input() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    // A directory as the source, an unknown id, and a multi-line caption.
    std::fs::create_dir_all(dir.join("scratch/folder")).unwrap();
    assert_eq!(
        env.fail(
            &dir,
            &[
                "attach",
                &id,
                dir.join("scratch/folder").to_str().unwrap(),
                "--name",
                "f.png"
            ]
        ),
        "io"
    );
    assert_eq!(
        env.fail(&dir, &["attach", "dot-ffffff", source.to_str().unwrap()]),
        "task_not_found"
    );
    assert_eq!(
        env.fail(
            &dir,
            &[
                "attach",
                &id,
                source.to_str().unwrap(),
                "--caption",
                "two\nlines"
            ]
        ),
        "validation"
    );
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn attach_refuses_a_live_name_and_an_unrecorded_name_with_different_bytes() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"one");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    assert_eq!(
        env.fail(&dir, &["attach", &id, source.to_str().unwrap()]),
        "attachment_exists"
    );
    write(&stored(&dir, &id, "b.png"), b"unrecorded");
    let other = write(&dir.join("scratch/b.png"), b"different");
    assert_eq!(
        env.fail(&dir, &["attach", &id, other.to_str().unwrap()]),
        "attachment_exists"
    );
    assert_eq!(
        std::fs::read(stored(&dir, &id, "b.png")).unwrap(),
        b"unrecorded"
    );
}

#[test]
fn attach_finishes_an_interrupted_attach_with_identical_bytes() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    write(&stored(&dir, &id, "a.png"), b"same");
    let source = write(&dir.join("scratch/a.png"), b"same");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    assert_eq!(notes(&env, &dir, &id), ["attached: a.png (4 bytes)"]);
}

#[test]
fn attach_enforces_the_configured_cap() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    set_cap(&dir, 8);
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let fits = write(&dir.join("scratch/fits.bin"), &[7; 8]);
    let over = write(&dir.join("scratch/over.bin"), &[7; 9]);
    env.json(&dir, &["attach", &id, fits.to_str().unwrap()]);
    assert_eq!(
        env.fail(&dir, &["attach", &id, over.to_str().unwrap()]),
        "attachment_too_large"
    );
    assert!(!stored(&dir, &id, "over.bin").exists());
}

#[test]
fn config_rejects_a_zero_cap_and_unknown_keys() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    set_cap(&dir, 0);
    assert_eq!(env.fail(&dir, &["list"]), "config");
    let config = dir.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config)
        .unwrap()
        .replace("max_bytes = 0", "max_size = 5");
    std::fs::write(&config, text).unwrap();
    assert_eq!(env.fail(&dir, &["list"]), "config");
}

#[test]
fn attach_routes_to_the_project_the_id_names() {
    let mut env = TestEnv::new();
    let here = env.init("dot");
    let there = env.init("ops");
    let id = id_of(env.json(&there, &["add", "T", "-p", "2"]));
    let source = write(&here.join("scratch/a.png"), b"x");
    env.json(&here, &["attach", &id, source.to_str().unwrap()]);
    assert!(stored(&there, &id, "a.png").is_file());
    assert!(!here.join("tasks/files").exists());
}

#[cfg(unix)]
#[test]
fn attach_removes_its_file_when_the_save_fails_and_keeps_an_earlier_one() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let earlier = write(&stored(&dir, &id, "earlier.png"), b"earlier");
    let source = write(&dir.join("scratch/new.png"), b"new");
    let second = write(&dir.join("scratch/second.png"), b"second");
    let tasks = dir.join("tasks");
    std::fs::set_permissions(&tasks, std::fs::Permissions::from_mode(0o555)).unwrap();
    let kind = env.fail(
        &dir,
        &[
            "attach",
            &id,
            earlier.to_str().unwrap(),
            source.to_str().unwrap(),
            second.to_str().unwrap(),
        ],
    );
    let adopted_kind = env.fail(&dir, &["attach", &id, earlier.to_str().unwrap()]);
    std::fs::set_permissions(&tasks, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(kind, "io");
    assert_eq!(adopted_kind, "io");
    assert!(!stored(&dir, &id, "new.png").exists());
    assert!(!stored(&dir, &id, "second.png").exists());
    assert_eq!(std::fs::read(earlier).unwrap(), b"earlier");
    assert!(notes(&env, &dir, &id).is_empty());
}

#[cfg(unix)]
#[test]
fn storage_symlinks_are_refused_and_nothing_outside_is_touched() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let outside = tempfile::tempdir().unwrap();
    let source = write(&dir.join("scratch/a.png"), b"x");

    // tasks/files itself is a symlink.
    std::os::unix::fs::symlink(outside.path(), dir.join("tasks/files")).unwrap();
    assert_eq!(
        env.fail(&dir, &["attach", &id, source.to_str().unwrap()]),
        "attachment_unsafe"
    );
    assert_eq!(
        env.fail(&dir, &["detach", &id, "a.png", "why"]),
        "attachment_unsafe"
    );
    assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    std::fs::remove_file(dir.join("tasks/files")).unwrap();

    // tasks/files/<id> is a symlink to a directory holding a file detach could delete.
    std::fs::create_dir(dir.join("tasks/files")).unwrap();
    write(&outside.path().join("a.png"), b"keep me");
    std::os::unix::fs::symlink(outside.path(), dir.join("tasks/files").join(&id)).unwrap();
    assert_eq!(
        env.fail(&dir, &["attach", &id, source.to_str().unwrap()]),
        "attachment_unsafe"
    );
    assert_eq!(
        env.fail(&dir, &["detach", &id, "a.png", "why"]),
        "attachment_unsafe"
    );
    assert_eq!(
        std::fs::read(outside.path().join("a.png")).unwrap(),
        b"keep me"
    );
    std::fs::remove_file(dir.join("tasks/files").join(&id)).unwrap();

    // tasks/files is a regular file.
    std::fs::remove_dir(dir.join("tasks/files")).unwrap();
    write(&dir.join("tasks/files"), b"not a directory");
    assert_eq!(
        env.fail(&dir, &["attach", &id, source.to_str().unwrap()]),
        "attachment_unsafe"
    );
}

#[cfg(unix)]
#[test]
fn attach_refuses_an_existing_symlink_or_fifo_without_reading_it() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"same");
    let target = write(&dir.join("scratch/target.png"), b"same");
    std::fs::create_dir_all(dir.join("tasks/files").join(&id)).unwrap();
    std::os::unix::fs::symlink(&target, stored(&dir, &id, "a.png")).unwrap();
    assert_eq!(
        env.fail(&dir, &["attach", &id, source.to_str().unwrap()]),
        "attachment_unsafe"
    );
    let status = std::process::Command::new("mkfifo")
        .arg(stored(&dir, &id, "b.png"))
        .status()
        .unwrap();
    assert!(status.success());
    let other = write(&dir.join("scratch/b.png"), b"same");
    // A FIFO would block a read forever; the refusal must come from its metadata. Run
    // it with a deadline so a regression that reads the FIFO fails the test rather than
    // hanging the suite, the same way `an_endless_clipboard_stops_at_the_cap` does.
    use std::io::Read;
    use std::time::{Duration, Instant};
    let mut child = env
        .raw(&dir)
        .args(["attach", &id, other.to_str().unwrap()])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("attach read the FIFO instead of refusing it from its metadata");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("attachment_unsafe"), "{stderr}");
    assert!(notes(&env, &dir, &id).is_empty());
    assert_eq!(
        env.fail(&dir, &["detach", &id, "a.png", "why"]),
        "attachment_unsafe"
    );
}

#[test]
fn detach_records_then_removes_and_prunes_the_directory() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    let out = env.json(&dir, &["detach", &id, "a.png", "wrong screenshot"]);
    assert_eq!(out["removed"], true);
    assert!(!dir.join("tasks/files").join(&id).exists());
    assert_eq!(
        notes(&env, &dir, &id),
        [
            "attached: a.png (1 bytes)",
            "detached: a.png: wrong screenshot"
        ]
    );
    assert_eq!(
        env.fail(&dir, &["detach", &id, "a.png", "again"]),
        "attachment_missing"
    );
}

#[cfg(unix)]
#[test]
fn detach_leaves_the_file_when_the_save_fails() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    let tasks = dir.join("tasks");
    std::fs::set_permissions(&tasks, std::fs::Permissions::from_mode(0o555)).unwrap();
    let kind = env.fail(&dir, &["detach", &id, "a.png", "why"]);
    std::fs::set_permissions(&tasks, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(kind, "io");
    assert!(stored(&dir, &id, "a.png").is_file());
}

#[test]
fn detach_finishes_an_interrupted_detach_without_a_second_note() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"x");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    env.json(&dir, &["note", &id, "detached: a.png: wrong"]);
    env.json(&dir, &["detach", &id, "a.png", "wrong"]);
    assert!(!stored(&dir, &id, "a.png").exists());
    assert_eq!(notes(&env, &dir, &id).len(), 2);
}

#[test]
fn detach_clears_an_unrecorded_file() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    write(&stored(&dir, &id, "stray.png"), b"x");
    env.json(&dir, &["detach", &id, "stray.png", "interrupted attach"]);
    assert!(!stored(&dir, &id, "stray.png").exists());
    assert_eq!(
        notes(&env, &dir, &id),
        ["detached: stray.png: interrupted attach"]
    );
}

/// A `wl-paste` stand-in: lists `$STUB_TYPES` and prints `$STUB_IMAGE`.
#[cfg(unix)]
fn stub_wl_paste() -> tempfile::TempDir {
    use std::os::unix::fs::PermissionsExt;
    let bin = tempfile::tempdir().unwrap();
    let script = bin.path().join("wl-paste");
    std::fs::write(
        &script,
        "#!/bin/sh\ncase \"$1\" in\n  --list-types) printf '%b' \"$STUB_TYPES\" ;;\n  *) exec cat \"$STUB_IMAGE\" ;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

#[cfg(unix)]
#[test]
fn clipboard_attach_reads_the_preferred_image_type() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let bin = stub_wl_paste();
    let image = write(&dir.join("scratch/clip"), b"clipboard png");
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let run = |types: &str, args: &[&str]| {
        env.cmd(&dir)
            .env("PATH", &path)
            .env("STUB_TYPES", types)
            .env("STUB_IMAGE", &image)
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(
        "text/plain\\nimage/jpeg\\nimage/png\\n",
        &["attach", &id, "--clipboard"],
    );
    assert!(out.status.success(), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let name = v["files"][0]["name"].as_str().unwrap().to_string();
    assert!(
        name.starts_with("clipboard-") && name.ends_with("Z.png"),
        "{name}"
    );
    assert_eq!(
        std::fs::read(stored(&dir, &id, &name)).unwrap(),
        b"clipboard png"
    );

    let out = run("text/plain\\n", &["attach", &id, "--clipboard"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("clipboard_no_image"));

    // Retry of an interrupted clipboard attach: the file exists unrecorded, --name finishes it.
    write(&stored(&dir, &id, "clipboard-retry.png"), b"clipboard png");
    let out = run(
        "image/png\\n",
        &[
            "attach",
            &id,
            "--clipboard",
            "--name",
            "clipboard-retry.png",
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert!(
        notes(&env, &dir, &id).contains(&"attached: clipboard-retry.png (13 bytes)".to_string())
    );
}

#[cfg(unix)]
#[test]
fn clipboard_attach_validates_name_before_reading_the_image() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let bin = stub_wl_paste();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    // A read would fail differently (no such file), so success here would mean the
    // stub's image was never read.
    let out = env
        .cmd(&dir)
        .env("PATH", &path)
        .env("STUB_TYPES", "image/png\\n")
        .env("STUB_IMAGE", dir.join("scratch/does-not-exist"))
        .args(["attach", &id, "--clipboard", "--name", ".bad"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["kind"], "invalid_attachment_name");
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[cfg(unix)]
#[test]
fn clipboard_attach_refuses_an_empty_image() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let bin = stub_wl_paste();
    let empty = write(&dir.join("scratch/empty-clip"), b"");
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    let out = env
        .cmd(&dir)
        .env("PATH", &path)
        .env("STUB_TYPES", "image/png\\n")
        .env("STUB_IMAGE", &empty)
        .args(["attach", &id, "--clipboard"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["kind"], "clipboard_no_image");
    assert!(!dir.join("tasks/files").exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[cfg(unix)]
#[test]
fn an_endless_clipboard_stops_at_the_cap() {
    use std::io::Read;
    use std::time::{Duration, Instant};
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    set_cap(&dir, 1024);
    let bin = stub_wl_paste();
    let path = format!(
        "{}:{}",
        bin.path().display(),
        std::env::var("PATH").unwrap()
    );
    // /dev/zero never ends, so a read that buffers the whole image before checking the
    // cap never returns; the deadline turns that hang into a failure.
    let mut child = env
        .raw(&dir)
        .env("PATH", &path)
        .env("STUB_TYPES", "image/png\\n")
        .env("STUB_IMAGE", "/dev/zero")
        .args(["attach", &id, "--clipboard"])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("attach kept reading an endless clipboard past the cap");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("attachment_too_large"), "{stderr}");
    assert!(!dir.join("tasks/files").join(&id).exists());
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn clipboard_without_wl_paste_is_unavailable() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let empty = tempfile::tempdir().unwrap();
    let out = env
        .cmd(&dir)
        .env("PATH", empty.path())
        .args(["attach", &id, "--clipboard"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("clipboard_unavailable"));
}

/// The kinds `tasks check` reports at `level`. Errors exit 1 and warnings alone exit 0,
/// so this asserts the exit status the parsed errors call for, where `TestEnv::check`
/// would assert success and panic on the error cases these tests exist to see.
fn check_kinds(env: &TestEnv, dir: &Path, level: &str) -> Vec<String> {
    let out = env.cmd(dir).args(["check"]).output().unwrap();
    let findings: serde_json::Value = if out.stdout.is_empty() {
        serde_json::json!({"errors": [], "warnings": []})
    } else {
        serde_json::from_slice(&out.stdout).unwrap_or_else(|error| panic!("{error}: {out:?}"))
    };
    let errors = findings["errors"].as_array().unwrap().len();
    assert_eq!(out.status.code(), Some(i32::from(errors > 0)), "{out:?}");
    findings[level]
        .as_array()
        .unwrap()
        .iter()
        .map(|finding| finding["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn show_and_next_list_files_with_absolute_paths() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/b.png"), b"bb");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    let source = write(&dir.join("scratch/a.png"), b"a");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    let show = env.json(&dir, &["show", &id]);
    assert_eq!(show["files"][0]["name"], "a.png");
    assert_eq!(show["files"][1]["name"], "b.png");
    assert_eq!(show["files"][1]["bytes"], 2);
    assert_eq!(
        show["files"][0]["path"],
        stored(&dir, &id, "a.png").display().to_string()
    );
    assert_eq!(
        env.json(&dir, &["next"])["next"]["files"][0]["name"],
        "a.png"
    );
    let pretty = env.pretty(&dir, &["show", &id]);
    assert!(pretty.contains("── files"), "{pretty}");
    assert!(
        pretty.contains(&format!("{} (2 B)", stored(&dir, &id, "b.png").display())),
        "{pretty}"
    );
    // No files: the key is absent.
    let bare = id_of(env.json(&dir, &["add", "U", "-p", "3"]));
    assert!(env.json(&dir, &["show", &bare]).get("files").is_none());
}

#[test]
fn show_warns_about_a_leftover_temp_file_and_does_not_list_it() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    common::configure_color(&dir);
    let id = id_of(env.json(&dir, &["add", "T", "--tldr", "T", "-p", "2"]));
    write(&stored(&dir, &id, ".a.png.tmp-123"), b"partial");
    let show = env.json(&dir, &["show", &id]);
    assert!(show.get("files").is_none());
    assert!(
        show["warnings"][0]
            .as_str()
            .unwrap()
            .contains("attachment_invalid"),
        "{show}"
    );
    assert_eq!(check_kinds(&env, &dir, "warnings"), ["attachment_invalid"]);
}

#[test]
fn check_reports_each_attachment_drift_kind() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    set_cap(&dir, 4);
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"a");
    env.json(&dir, &["attach", &id, source.to_str().unwrap()]);
    assert!(check_kinds(&env, &dir, "errors").is_empty());

    // Unnoted: a file no ledger entry covers.
    write(&stored(&dir, &id, "b.png"), b"b");
    // Missing: a live name with no file.
    std::fs::remove_file(stored(&dir, &id, "a.png")).unwrap();
    // Orphan: a directory for no record, and a stray file directly under tasks/files.
    write(&dir.join("tasks/files/dot-ffffff/x.png"), b"x");
    write(&dir.join("tasks/files/loose.png"), b"x");
    // Too large: above the configured cap of 4 bytes.
    write(&stored(&dir, &id, "big.png"), b"12345");
    let mut errors = check_kinds(&env, &dir, "errors");
    errors.sort();
    assert_eq!(
        errors,
        [
            "attachment_missing",
            "attachment_orphan",
            "attachment_orphan",
            "attachment_unnoted",
            "attachment_unnoted",
        ]
    );
    assert!(check_kinds(&env, &dir, "warnings").contains(&"attachment_too_large".to_string()));
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[cfg(unix)]
#[test]
fn check_and_show_report_an_unsafe_storage_directory_without_reading_through_it() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("a.png"), b"x");
    std::fs::create_dir(dir.join("tasks/files")).unwrap();
    std::os::unix::fs::symlink(outside.path(), dir.join("tasks/files").join(&id)).unwrap();
    assert_eq!(check_kinds(&env, &dir, "errors"), ["attachment_unsafe"]);
    let show = env.json(&dir, &["show", &id]);
    assert!(show.get("files").is_none());
    assert!(
        show["warnings"][0]
            .as_str()
            .unwrap()
            .contains("attachment_unsafe")
    );
}

#[test]
fn check_catches_a_collision_split_by_name_before_and_after_recovery() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let winner = id_of(env.json(&dir, &["add", "Winner", "-p", "2"]));
    let loser = id_of(env.json(&dir, &["add", "Loser", "-p", "2"]));
    let a = write(&dir.join("scratch/a.png"), b"a");
    let b = write(&dir.join("scratch/b.png"), b"b");
    env.json(&dir, &["attach", &winner, a.to_str().unwrap()]);
    env.json(&dir, &["attach", &loser, b.to_str().unwrap()]);
    // A merged directory: the loser's file sits under the winner's id.
    std::fs::rename(
        stored(&dir, &loser, "b.png"),
        stored(&dir, &winner, "b.png"),
    )
    .unwrap();
    std::fs::remove_dir(dir.join("tasks/files").join(&loser)).unwrap();
    let mut errors = check_kinds(&env, &dir, "errors");
    errors.sort();
    assert_eq!(errors, ["attachment_missing", "attachment_unnoted"]);
    // Recovery step 1: move each name live only in the loser's ledger.
    std::fs::create_dir(dir.join("tasks/files").join(&loser)).unwrap();
    std::fs::rename(
        stored(&dir, &winner, "b.png"),
        stored(&dir, &loser, "b.png"),
    )
    .unwrap();
    assert!(check_kinds(&env, &dir, "errors").is_empty());
}

/// A committed project `dot` with one task carrying `a.png` and one without files.
fn committed_project(env: &mut TestEnv) -> (PathBuf, String, String) {
    let dir = env.init("dot");
    git(&dir, &["init", "-q", "-b", "main"]);
    let with = id_of(env.json(&dir, &["add", "With", "-p", "2"]));
    let without = id_of(env.json(&dir, &["add", "Without", "-p", "2"]));
    let source = write(&dir.join("scratch/a.png"), b"a");
    env.json(&dir, &["attach", &with, source.to_str().unwrap()]);
    std::fs::remove_dir_all(dir.join("scratch")).unwrap();
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-qm", "seed"]);
    (dir, with, without)
}

fn renamed(id: &str) -> String {
    format!("dots-{}", id.split_once('-').unwrap().1)
}

fn hex(id: &str) -> &str {
    id.split_once('-').unwrap().1
}

fn explain_warning(env: &TestEnv, dir: &Path) -> String {
    let out = env.json(dir, &["rename", "dot", "dots", "--explain"]);
    assert_eq!(out["recovery"], "refuse", "{out}");
    out["warnings"][0].as_str().unwrap().to_string()
}

fn stop_after(env: &TestEnv, dir: &Path, boundary: &str) {
    let out = env
        .raw(dir)
        .env("TASKS_RENAME_STOP_AFTER", boundary)
        .args(["rename", "dot", "dots"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn rename_moves_attachment_directories_with_their_records() {
    let mut env = TestEnv::new();
    let (dir, with, without) = committed_project(&mut env);
    env.json(&dir, &["rename", "dot", "dots"]);
    assert!(!dir.join("tasks/files").join(&with).exists());
    assert!(stored(&dir, &renamed(&with), "a.png").is_file());
    assert!(!dir.join("tasks/files").join(renamed(&without)).exists());
    assert_eq!(
        env.json(&dir, &["show", &renamed(&with)])["files"][0]["name"],
        "a.png"
    );
    assert!(check_kinds(&env, &dir, "errors").is_empty());
}

/// A reference into another task's attachment directory follows the directory the rename
/// moves, fresh and on resume; body prose and notes keep their historical bytes.
#[test]
fn rename_rewrites_references_into_moved_attachment_directories() {
    for stop in [None, Some("file:0"), Some("file:1")] {
        let mut env = TestEnv::new();
        let dir = env.init("dot");
        git(&dir, &["init", "-q", "-b", "main"]);
        let with = id_of(env.json(&dir, &["add", "With", "-p", "2"]));
        let source = write(&dir.join("scratch/a.png"), b"a");
        env.json(&dir, &["attach", &with, source.to_str().unwrap()]);
        std::fs::remove_dir_all(dir.join("scratch")).unwrap();
        let file = format!("tasks/files/{with}/a.png");
        let folder = format!("tasks/files/{with}");
        let body = format!("See [ref:image] and [ref:folder]; prose cites {folder} as written.");
        let citing = id_of(env.json(
            &dir,
            &[
                "add",
                "Citing",
                "-p",
                "2",
                "--body",
                &body,
                "--ref",
                &format!("image (input, required, kind=image): {file} — the image"),
                "--ref",
                &format!("folder (context): {folder}"),
            ],
        ));
        env.json(&dir, &["note", &citing, &format!("reviewed {file}")]);
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", "seed"]);
        if let Some(boundary) = stop {
            stop_after(&env, &dir, boundary);
        }
        env.json(&dir, &["rename", "dot", "dots"]);
        let shown = env.json(&dir, &["show", &renamed(&citing)])["task"].clone();
        let refs = shown["refs"].as_array().unwrap();
        let new_folder = format!("tasks/files/{}", renamed(&with));
        assert_eq!(
            refs[0]["reference"],
            format!("{new_folder}/a.png"),
            "{stop:?}"
        );
        assert_eq!(refs[0]["description"], "the image");
        assert_eq!(refs[1]["reference"], new_folder);
        assert_eq!(shown["body"], body);
        assert_eq!(
            shown["notes"].as_array().unwrap().last().unwrap()["text"],
            format!("reviewed {file}")
        );
        assert!(
            check_kinds(&env, &dir, "errors").is_empty(),
            "{stop:?}: {:?}",
            check_kinds(&env, &dir, "errors")
        );
    }
}

#[test]
fn rename_resumes_between_the_directory_move_and_the_source_removal() {
    let mut env = TestEnv::new();
    let (dir, with, _) = committed_project(&mut env);
    stop_after(&env, &dir, &format!("attachments:{}", hex(&with)));
    assert!(
        dir.join(format!("tasks/{with}.md")).is_file(),
        "source record not yet removed"
    );
    assert!(
        stored(&dir, &renamed(&with), "a.png").is_file(),
        "directory already moved"
    );
    assert!(!dir.join("tasks/files").join(&with).exists());
    let out = env.json(&dir, &["rename", "dot", "dots"]);
    assert_eq!(out["recovery"], "resume_files");
    assert!(!dir.join(format!("tasks/{with}.md")).exists());
    assert!(stored(&dir, &renamed(&with), "a.png").is_file());
}

#[test]
fn rename_resumes_between_the_file_write_and_the_directory_move() {
    let mut env = TestEnv::new();
    let (dir, with, without) = committed_project(&mut env);
    // Entries are processed sorted by hex; find `with`'s index so `file:<index>`
    // stops right after its destination .md is written.
    let index = if hex(&with) < hex(&without) { 0 } else { 1 };
    stop_after(&env, &dir, &format!("file:{index}"));
    assert!(
        dir.join(format!("tasks/{with}.md")).is_file(),
        "source record still present"
    );
    assert!(
        dir.join(format!("tasks/{}.md", renamed(&with))).is_file(),
        "destination record already written"
    );
    assert!(
        stored(&dir, &with, "a.png").is_file(),
        "source directory still present"
    );
    assert!(
        !dir.join("tasks/files").join(renamed(&with)).exists(),
        "destination directory not yet moved"
    );
    let out = env.json(&dir, &["rename", "dot", "dots"]);
    assert_eq!(out["recovery"], "resume_files");
    assert!(stored(&dir, &renamed(&with), "a.png").is_file());
    assert!(!dir.join("tasks/files").join(&with).exists());
    assert!(!dir.join(format!("tasks/{with}.md")).exists());
}

#[test]
fn rename_refuses_a_destination_orphan_up_front_as_r9() {
    let mut env = TestEnv::new();
    let (dir, _, without) = committed_project(&mut env);
    // Git does not track an empty directory, so the tree stays clean.
    std::fs::create_dir(dir.join("tasks/files").join(renamed(&without))).unwrap();
    assert!(explain_warning(&env, &dir).starts_with("R9:"));
    let out = env
        .cmd(&dir)
        .args(["rename", "dot", "dots"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("R9"));
    assert!(
        !env.home
            .path()
            .join(".local/state/tasks/rename/dot.toml")
            .exists()
    );
}

#[test]
fn rename_refuses_a_stray_under_tasks_files_as_r5_before_a_fresh_inventory() {
    // An empty directory for no record, then a regular file. Git does not see the empty
    // directory and the file is committed, so neither trips the uncommitted-changes
    // refusal first; each reaches the inventory build.
    for stray in ["dir", "file"] {
        let mut env = TestEnv::new();
        let (dir, with, _) = committed_project(&mut env);
        let path = dir.join("tasks/files/dot-ffffff");
        match stray {
            "dir" => std::fs::create_dir(&path).unwrap(),
            _ => {
                write(&path, b"x");
                git(&dir, &["add", "-A"]);
                git(&dir, &["commit", "-qm", "stray"]);
            }
        }
        let out = env
            .cmd(&dir)
            .args(["rename", "dot", "dots"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{stray}: {out:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("R5") && stderr.contains("dot-ffffff"),
            "{stray}: {stderr}"
        );
        assert!(
            !env.home
                .path()
                .join(".local/state/tasks/rename/dot.toml")
                .exists()
        );
        assert!(dir.join(format!("tasks/{with}.md")).is_file());
        assert!(stored(&dir, &with, "a.png").is_file());
        assert!(!dir.join(format!("tasks/{}.md", renamed(&with))).exists());
    }
}

#[test]
fn rename_refuses_r10_r11_and_an_r5_stray_directory_after_the_inventory() {
    // R10: the baseline had attachments, and they vanished from both sides.
    let mut env = TestEnv::new();
    let (dir, with, _) = committed_project(&mut env);
    stop_after(&env, &dir, "inventory");
    std::fs::remove_dir_all(dir.join("tasks/files").join(&with)).unwrap();
    assert!(explain_warning(&env, &dir).starts_with("R10:"));

    // R11: attachments appeared for a task whose baseline had none.
    let mut env = TestEnv::new();
    let (dir, _, without) = committed_project(&mut env);
    stop_after(&env, &dir, "inventory");
    std::fs::create_dir(dir.join("tasks/files").join(&without)).unwrap();
    assert!(explain_warning(&env, &dir).starts_with("R11:"));

    // R5: a directory under tasks/files for no inventoried task.
    let mut env = TestEnv::new();
    let (dir, _, _) = committed_project(&mut env);
    stop_after(&env, &dir, "inventory");
    std::fs::create_dir(dir.join("tasks/files/dot-ffffff")).unwrap();
    assert!(explain_warning(&env, &dir).starts_with("R5:"));
}

#[test]
fn an_inventory_without_the_attachments_baseline_fails_to_load() {
    let mut env = TestEnv::new();
    let (dir, _, _) = committed_project(&mut env);
    stop_after(&env, &dir, "inventory");
    let path = env.home.path().join(".local/state/tasks/rename/dot.toml");
    let text: String = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("attachments"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&path, text).unwrap();
    let out = env
        .cmd(&dir)
        .args(["rename", "dot", "dots"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("\"config\"") && stderr.contains("attachments"),
        "{stderr}"
    );
}

#[test]
fn task_revision_guards_attachment_sources_and_atomic_notes() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "Guarded attachment"]));
    let snapshot = env.json(&dir, &["show", &id]);
    let revision = snapshot["task_revision"]
        .as_str()
        .expect("show supplies the task revision");
    let raw = std::fs::read(dir.join("tasks").join(format!("{id}.md"))).unwrap();
    assert_eq!(revision, format!("{:x}", sha2::Sha256::digest(&raw)));
    env.json(&dir, &["note", &id, "An independent impl writer"]);
    let after_writer = env.json(&dir, &["show", &id]);
    let fresh = after_writer["task_revision"].as_str().unwrap();
    assert_ne!(fresh, revision);

    let refusal = env
        .cmd(&dir)
        .args([
            "attach",
            &id,
            "missing.txt",
            "--note",
            "must not land",
            "--expect-task-revision",
            revision,
        ])
        .output()
        .unwrap();
    assert!(!refusal.status.success());
    let error: serde_json::Value = serde_json::from_slice(&refusal.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "task_revision_mismatch");
    assert_eq!(env.json(&dir, &["show", &id]), after_writer);

    write(&dir.join("result.txt"), b"Published bytes");
    env.cmd(&dir)
        .args([
            "attach",
            &id,
            "result.txt",
            "--expect-task-revision",
            "invalid",
        ])
        .assert()
        .failure();
    assert_eq!(env.json(&dir, &["show", &id]), after_writer);
    env.json(
        &dir,
        &[
            "attach",
            &id,
            "result.txt",
            "--note",
            "published",
            "--expect-task-revision",
            fresh,
        ],
    );
    assert_eq!(
        std::fs::read(stored(&dir, &id, "result.txt")).unwrap(),
        b"Published bytes"
    );
    assert_eq!(
        notes(&env, &dir, &id).last().map(String::as_str),
        Some("published")
    );
    assert_ne!(env.json(&dir, &["show", &id])["task_revision"], fresh);
}

#[test]
fn task_revision_guards_note_and_preserves_the_competing_writer() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "Guarded note"]));
    let snapshot = env.json(&dir, &["show", &id]);
    let revision = snapshot["task_revision"]
        .as_str()
        .expect("show supplies the task revision");
    env.json(&dir, &["note", &id, "An independent impl writer"]);
    let after_writer = env.json(&dir, &["show", &id]);
    let refusal = env
        .cmd(&dir)
        .args([
            "note",
            &id,
            "gate: verified",
            "--expect-task-revision",
            revision,
        ])
        .output()
        .unwrap();
    assert!(!refusal.status.success());
    let error: serde_json::Value = serde_json::from_slice(&refusal.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "task_revision_mismatch");
    env.cmd(&dir)
        .args([
            "note",
            &id,
            "must not land",
            "--expect-task-revision",
            "invalid",
        ])
        .assert()
        .failure();
    assert_eq!(env.json(&dir, &["show", &id]), after_writer);
    let fresh = after_writer["task_revision"].as_str().unwrap();
    env.json(
        &dir,
        &[
            "note",
            &id,
            "Checked after refreshing",
            "--expect-task-revision",
            fresh,
        ],
    );
    assert_eq!(
        notes(&env, &dir, &id),
        ["An independent impl writer", "Checked after refreshing"]
    );
    assert_ne!(env.json(&dir, &["show", &id])["task_revision"], fresh);
}

fn children_revision(env: &TestEnv, dir: &Path, children: &[&str]) -> String {
    let mut lines: Vec<_> = children
        .iter()
        .map(|id| {
            let view = env.json(dir, &["show", id]);
            format!("{id} {}\n", view["task_revision"].as_str().unwrap())
        })
        .collect();
    lines.sort();
    format!("{:x}", sha2::Sha256::digest(lines.concat().as_bytes()))
}

#[test]
fn task_revision_guards_empty_and_changed_child_inputs() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let parent = id_of(env.json(&dir, &["add", "Guarded parent"]));
    let other = id_of(env.json(&dir, &["add", "Other parent"]));
    let view = env.json(&dir, &["show", &parent]);
    let target = view["task_revision"].as_str().unwrap();
    let empty = children_revision(&env, &dir, &[]);
    env.cmd(&dir)
        .args([
            "note",
            &parent,
            "missing target",
            "--expect-task-children-revision",
            &empty,
        ])
        .assert()
        .failure();

    let child = id_of(env.json(&dir, &["add", "New child", "--parent", &parent]));
    let initial_child = children_revision(&env, &dir, &[&child]);
    for (verb, expected) in [
        ("note", &empty),
        ("attach", &empty),
        ("attach", &initial_child),
    ] {
        if expected == &initial_child {
            env.json(&dir, &["note", &child, "Competing child note"]);
        }
        let before = env.json(&dir, &["show", &parent]);
        assert_eq!(before["task_revision"], target);
        let out = env
            .cmd(&dir)
            .args([
                verb,
                &parent,
                "missing.txt",
                "--expect-task-revision",
                target,
                "--expect-task-children-revision",
                expected,
            ])
            .output()
            .unwrap();
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert!(!out.status.success());
        assert_eq!(error["error"]["kind"], "task_children_revision_mismatch");
        assert_eq!(env.json(&dir, &["show", &parent]), before);
    }

    let changed_child = children_revision(&env, &dir, &[&child]);
    env.json(&dir, &["edit", &child, "--parent", &other]);
    let out = env
        .cmd(&dir)
        .args([
            "note",
            &parent,
            "stale children",
            "--expect-task-revision",
            target,
            "--expect-task-children-revision",
            &changed_child,
        ])
        .output()
        .unwrap();
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(!out.status.success());
    assert_eq!(error["error"]["kind"], "task_children_revision_mismatch");
    assert!(notes(&env, &dir, &parent).is_empty());

    let extra = id_of(env.json(&dir, &["add", "Second child", "--parent", &other]));
    let other_view = env.json(&dir, &["show", &other]);
    let both = children_revision(&env, &dir, &[&extra, &child]);
    write(&dir.join("result.txt"), b"Published bytes");
    env.json(
        &dir,
        &[
            "attach",
            &other,
            "result.txt",
            "--expect-task-revision",
            other_view["task_revision"].as_str().unwrap(),
            "--expect-task-children-revision",
            &both,
        ],
    );
    env.json(
        &dir,
        &[
            "note",
            &parent,
            "empty set verified",
            "--expect-task-revision",
            target,
            "--expect-task-children-revision",
            &empty,
        ],
    );
    assert_eq!(notes(&env, &dir, &parent), ["empty set verified"]);
}

#[test]
fn task_revision_guards_the_current_same_project_parent() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let parent = id_of(env.json(&dir, &["add", "Plan"]));
    let child = id_of(env.json(&dir, &["add", "Step", "--parent", &parent]));
    let revision = |id: &str| {
        env.json(&dir, &["show", id])["task_revision"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let target = revision(&child);
    let before = std::fs::read(dir.join(format!("tasks/{child}.md"))).unwrap();
    let prior = revision(&parent);
    env.cmd(&dir)
        .args([
            "note",
            &child,
            "Missing child pin",
            "--expect-task-parent-revision",
            &prior,
        ])
        .assert()
        .failure();
    env.json(&dir, &["note", &parent, "Changed independently"]);

    let guarded = |id: &str, task: &str, expected: &str| {
        env.cmd(&dir)
            .args([
                "note",
                id,
                "Gate",
                "--expect-task-revision",
                task,
                "--expect-task-parent-revision",
                expected,
            ])
            .output()
            .unwrap()
    };
    for (id, task) in [(&child, target.clone()), (&parent, revision(&parent))] {
        let out = guarded(id, &task, &prior);
        assert!(!out.status.success());
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "task_parent_revision_mismatch");
    }
    assert_eq!(
        std::fs::read(dir.join(format!("tasks/{child}.md"))).unwrap(),
        before
    );
    assert!(
        guarded(&child, &target, &revision(&parent))
            .status
            .success()
    );
    assert_eq!(notes(&env, &dir, &child), ["Gate"]);

    // Even matching bytes from the previous parent cannot authorize a dangling reference.
    let expected = revision(&parent);
    std::fs::remove_file(dir.join(format!("tasks/{parent}.md"))).unwrap();
    let path = dir.join(format!("tasks/{child}.md"));
    let local = std::fs::read_to_string(&path).unwrap();
    let foreign = local.replace(&format!("parent: {parent}"), "parent: other-000001");
    assert_ne!(local, foreign);
    for raw in [&local, &foreign] {
        std::fs::write(&path, raw).unwrap();
        let digest = format!("{:x}", sha2::Sha256::digest(raw.as_bytes()));
        let out = guarded(&child, &digest, &expected);
        assert!(!out.status.success());
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "task_parent_revision_mismatch");
        assert_eq!(&std::fs::read_to_string(&path).unwrap(), raw);
    }
}

fn append_raw_note(dir: &Path, id: &str, text: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let mut raw = std::fs::read_to_string(&path).unwrap();
    raw.push_str(&format!("- 2026-12-01T12:00:00Z (fixture): {text}\n"));
    std::fs::write(&path, raw).unwrap();
}

fn valid_blob_note(name: &str, store: &str) -> String {
    format!(
        r#"blob: {{"version":1,"name":"{name}","bytes":3145728,"sha256":"{}","store":"{store}","caption":"Captured evidence"}}"#,
        "a".repeat(64)
    )
}

#[test]
fn blob_declaration_rejects_forged_user_notes_and_edit_bypass() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "T"]));
    let forged = valid_blob_note("capture.bin", "tasks-private");

    // Direct `tasks note` must reject blob: notes (valid JSON or malformed).
    for bad in [forged.as_str(), "blob:not-json", "blob: {}"] {
        let out = env.cmd(&dir).args(["note", &id, bad]).output().unwrap();
        assert!(!out.status.success(), "note should reject {bad}");
    }

    // `tasks note --stdin` must reject blob: notes.
    let out = env
        .cmd(&dir)
        .args(["note", &id, "--stdin"])
        .write_stdin(format!("ordinary line\n{forged}\n"))
        .output()
        .unwrap();
    assert!(!out.status.success(), "note --stdin should reject blob:");

    // `tasks attach --note` must reject blob: notes.
    let small = write(&dir.join("scratch/small.txt"), b"ok");
    let out = env
        .cmd(&dir)
        .args(["attach", &id, small.to_str().unwrap(), "--note", &forged])
        .output()
        .unwrap();
    assert!(!out.status.success(), "attach --note should reject blob:");

    // `tasks done` completion message must reject blob: notes.
    let out = env.cmd(&dir).args(["done", &id, &forged]).output().unwrap();
    assert!(!out.status.success(), "done should reject blob:");

    // Ordinary prose not starting with `blob:` succeeds.
    env.json(&dir, &["note", &id, "Blob note: ordinary prose"]);
    assert_eq!(notes(&env, &dir, &id), ["Blob note: ordinary prose"]);
}

fn check_json(env: &TestEnv, dir: &Path) -> (bool, serde_json::Value) {
    let out = env.cmd(dir).args(["check"]).output().unwrap();
    let val: serde_json::Value = if out.stdout.is_empty() {
        serde_json::json!({"errors": [], "warnings": []})
    } else {
        serde_json::from_slice(&out.stdout).unwrap()
    };
    (out.status.success(), val)
}

#[test]
fn blob_declaration_strict_schema_and_conflicting_ownership() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");

    // Strictness: malformed versions, duplicate/unknown keys, bad digest/name/store/size.
    let sha = "a".repeat(64);
    let bad_cases = [
        format!(
            r#"blob: {{"version":2,"name":"a.bin","bytes":10,"sha256":"{sha}","store":"tasks-private"}}"#
        ),
        format!(
            r#"blob: {{"version":1,"version":1,"name":"a.bin","bytes":10,"sha256":"{sha}","store":"tasks-private"}}"#
        ),
        format!(
            r#"blob: {{"version":1,"name":"a.bin","bytes":10,"sha256":"{sha}","store":"tasks-private","extra":true}}"#
        ),
        format!(
            r#"blob: {{"version":1,"name":"a.bin","bytes":10,"sha256":"{}","store":"tasks-private"}}"#,
            "A".repeat(64)
        ),
        format!(
            r#"blob: {{"version":1,"name":".bad","bytes":10,"sha256":"{sha}","store":"tasks-private"}}"#
        ),
        format!(
            r#"blob: {{"version":1,"name":"a.bin","bytes":10,"sha256":"{sha}","store":"Bad_Store"}}"#
        ),
        format!(
            r#"blob: {{"version":1,"name":"a.bin","bytes":-1,"sha256":"{sha}","store":"tasks-private"}}"#
        ),
        format!(
            r#"blob:{{"version":1,"name":"a.bin","bytes":10,"sha256":"{sha}","store":"tasks-private"}}"#
        ),
    ];
    for (idx, bad) in bad_cases.iter().enumerate() {
        let id = id_of(env.json(&dir, &["add", &format!("Bad {idx}")]));
        append_raw_note(&dir, &id, bad);
        let raw_before = std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap();
        let _ = env.json(&dir, &["show", &id]);
        let raw_after = std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap();
        assert_eq!(raw_before, raw_after, "read must preserve original bytes");
        let (ok, check) = check_json(&env, &dir);
        assert!(!ok, "case {idx} should exit 1");
        assert!(
            check["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == id && e["kind"] == "blob_declaration_invalid"),
            "case {idx} ({bad}) should fail check: {check}"
        );
    }

    // Conflicting live ownership in either order.
    let id1 = id_of(env.json(&dir, &["add", "OrdThenBlob"]));
    let src = write(&dir.join("scratch/a.bin"), b"abc");
    env.json(&dir, &["attach", &id1, src.to_str().unwrap()]);
    append_raw_note(&dir, &id1, &valid_blob_note("a.bin", "tasks-private"));
    let (ok1, check1) = check_json(&env, &dir);
    assert!(!ok1);
    assert!(
        check1["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id1 && e["kind"] == "attachment_ownership_conflict"),
        "ordinary -> blob conflict expected: {check1}"
    );

    let id2 = id_of(env.json(&dir, &["add", "BlobThenOrd"]));
    append_raw_note(&dir, &id2, &valid_blob_note("b.bin", "tasks-private"));
    // Attempting to attach an ordinary file over a live blob name must fail.
    let src_b = write(&dir.join("scratch/b.bin"), b"xyz");
    let out = env
        .cmd(&dir)
        .args(["attach", &id2, src_b.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out.status.success(), "attach over live blob must fail");
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "attachment_exists", "{err}");

    // Forged attached note after live blob also reports conflict in check.
    write(&stored(&dir, &id2, "b.bin"), b"xyz");
    append_raw_note(&dir, &id2, "attached: b.bin (3 bytes)");
    let (ok2, check2) = check_json(&env, &dir);
    assert!(!ok2);
    assert!(
        check2["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id2 && e["kind"] == "attachment_ownership_conflict"),
        "blob -> ordinary conflict expected: {check2}"
    );

    // Detach releases blob ownership so reuse as ordinary attachment is clean.
    let id3 = id_of(env.json(&dir, &["add", "BlobDetachReuse"]));
    append_raw_note(&dir, &id3, &valid_blob_note("c.bin", "tasks-private"));
    append_raw_note(&dir, &id3, "detached: c.bin: replaced by small file");
    let src_c = write(&dir.join("scratch/c.bin"), b"new");
    env.json(&dir, &["attach", &id3, src_c.to_str().unwrap()]);
    let (_, check3) = check_json(&env, &dir);
    assert!(
        !check3["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id3),
        "detach + reuse should have no errors for {id3}: {check3}"
    );
}

#[test]
fn blob_declaration_config_and_missing_host_binding() {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    let id = id_of(env.json(&dir, &["add", "HistoricalStore"]));
    append_raw_note(&dir, &id, &valid_blob_note("big.bin", "legacy-store"));

    // No host binding configured and no [attachments].store configured: metadata reads and check still pass.
    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["task"]["id"], id);
    let check = env.check(&dir);
    assert!(
        !check["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == id),
        "missing host binding must not fail metadata check: {check}"
    );

    // Valid project [attachments].store parses cleanly.
    let config_path = dir.join("tasks/.config.toml");
    let orig_config = std::fs::read_to_string(&config_path).unwrap();
    std::fs::write(
        &config_path,
        format!("{orig_config}\n[attachments]\nstore = \"tasks-private\"\n"),
    )
    .unwrap();
    env.json(&dir, &["show", &id]);

    // Invalid project [attachments].store fails config parse.
    std::fs::write(
        &config_path,
        format!("{orig_config}\n[attachments]\nstore = \"Bad_Store\"\n"),
    )
    .unwrap();
    let out = env.cmd(&dir).args(["show", &id]).output().unwrap();
    assert!(!out.status.success());
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "config", "{err}");
    std::fs::write(&config_path, &orig_config).unwrap();

    // Valid host [blob_stores.<id>] parses cleanly.
    let host_cfg = env.home.path().join(".config/tasks/config.toml");
    let cache = env.home.path().join("blob-cache");
    write(
        &host_cfg,
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"crypt:blobs\"\nquota_remote = \"gdrive\"\nreserve_bytes = 1073741824\n",
            cache.display()
        )
        .as_bytes(),
    );
    env.json(&dir, &["show", &id]);

    // Relative cache_dir fails host config parse.
    write(
        &host_cfg,
        b"[blob_stores.tasks-private]\ncache_dir = \"relative/cache\"\nremote = \"crypt:blobs\"\nquota_remote = \"gdrive\"\nreserve_bytes = 1024\n",
    );
    let out = env.cmd(&dir).args(["show", &id]).output().unwrap();
    assert!(!out.status.success());
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "config", "{err}");

    // Zero reserve_bytes fails host config parse.
    write(
        &host_cfg,
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"crypt:blobs\"\nquota_remote = \"gdrive\"\nreserve_bytes = 0\n",
            cache.display()
        )
        .as_bytes(),
    );
    let out = env.cmd(&dir).args(["show", &id]).output().unwrap();
    assert!(!out.status.success());
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "config", "{err}");
}

fn setup_blob_env(
    max_bytes: u64,
    reserve_bytes: u64,
    about_queue: serde_json::Value,
) -> (TestEnv, PathBuf, PathBuf, PathBuf) {
    let mut env = TestEnv::new();
    let dir = env.init("dot");
    // Enable git commit so publication verification runs end-to-end.
    git(&dir, &["init", "-b", "main"]);
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-m", "init"]);

    let cfg = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    text.push_str(&format!(
        "\n[git]\ncommit = true\n\n[attachments]\nmax_bytes = {max_bytes}\nstore = \"tasks-private\"\n"
    ));
    std::fs::write(&cfg, text).unwrap();
    git(&dir, &["add", "tasks/.config.toml"]);
    git(&dir, &["commit", "-m", "enable blob store"]);

    let cache_dir = env.home.path().join("blob-cache");
    let fake_dir = env.home.path().join("fake-rclone");
    std::fs::create_dir_all(&fake_dir).unwrap();
    std::fs::write(
        fake_dir.join("state.json"),
        serde_json::to_string(&serde_json::json!({
            "config": {
                "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
            },
            "about_queue": about_queue
        }))
        .unwrap(),
    )
    .unwrap();

    let host_cfg = env.home.path().join(".config/tasks/config.toml");
    write(
        &host_cfg,
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:blobs\"\nquota_remote = \"gdrive\"\nreserve_bytes = {reserve_bytes}\n",
            cache_dir.display()
        )
        .as_bytes(),
    );
    (env, dir, cache_dir, fake_dir)
}

fn blob_cmd(env: &TestEnv, dir: &Path, fake_dir: &Path) -> assert_cmd::Command {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-rclone.py");
    let mut cmd = env.cmd(dir);
    cmd.env("TASKS_RCLONE_BIN", script);
    cmd.env("FAKE_RCLONE_DIR", fake_dir);
    cmd
}

/// rclone's answer when the configured remote's own directory does not exist.
fn missing_store_directory(stderr: &str) -> serde_json::Value {
    serde_json::json!({
        "config": { "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" } },
        "about_queue": [{ "free": 999_999_999 }],
        "list_override": { "code": 3, "stderr": stderr }
    })
}

#[test]
fn blob_missing_store_directory_names_the_provisioning_command() {
    let (env, dir, _cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "Fresh remote"]));
    let source = write(&dir.join("scratch/big.bin"), &[0x41u8; 64]);
    let state = fake_dir.join("state.json");
    let provisioned = std::fs::read(&state).unwrap();
    let attach = || {
        blob_cmd(&env, &dir, &fake_dir)
            .args(["attach", &id, source.to_str().unwrap()])
            .output()
            .unwrap()
    };
    let detail_of = |out: &std::process::Output| {
        assert!(!out.status.success(), "{out:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        error["error"]["detail"].as_str().unwrap().to_string()
    };

    let missing = missing_store_directory("ERROR : error listing: directory not found");
    std::fs::write(&state, missing.to_string()).unwrap();
    let detail = detail_of(&attach());
    assert!(detail.contains("stage=remote_verify_failed"), "{detail}");
    assert!(
        detail.contains("remote store directory not found: tasks-crypt:blobs"),
        "{detail}"
    );
    assert!(
        detail.contains("`rclone mkdir tasks-crypt:blobs`"),
        "{detail}"
    );
    assert!(!detail.contains("remote unavailable"), "{detail}");
    let calls = std::fs::read_to_string(fake_dir.join("calls.jsonl")).unwrap();
    assert!(
        !calls.contains("mkdir"),
        "never created implicitly: {calls}"
    );
    assert!(!calls.contains("rcat"), "nothing uploaded: {calls}");

    // An authentication failure keeps its own class whatever the exit code.
    let auth = missing_store_directory("401 Unauthorized");
    std::fs::write(&state, auth.to_string()).unwrap();
    let detail = detail_of(&attach());
    assert!(detail.contains("remote authentication failure"), "{detail}");

    // Any other listing failure is still remote unavailability.
    let mut offline = missing_store_directory("dial tcp: no route to host");
    offline["list_override"]["code"] = serde_json::json!(1);
    std::fs::write(&state, offline.to_string()).unwrap();
    let detail = detail_of(&attach());
    assert!(detail.contains("remote unavailable"), "{detail}");

    std::fs::write(&state, provisioned).unwrap();
    assert!(attach().status.success());

    // A probe reports the same reason instead of calling the blob missing.
    std::fs::write(&state, missing.to_string()).unwrap();
    let out = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "check", &id, "big.bin"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["remote_state"], "unknown", "{report}");
    assert!(
        report["remote_detail"]
            .as_str()
            .unwrap()
            .contains("rclone mkdir"),
        "{report}"
    );
}

fn set_noisy_cat_auth_failure(fake_dir: &Path, diagnostic: &str) {
    let state_path = fake_dir.join("state.json");
    let mut state: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&state_path).unwrap()).unwrap();
    state["cat_fail"] = serde_json::json!({
        "code": 17,
        "stderr": format!("{diagnostic}\n{}\n401 Unauthorized", "x".repeat(1024 * 1024)),
    });
    std::fs::write(state_path, serde_json::to_vec(&state).unwrap()).unwrap();
}

#[test]
fn blob_attach_mixed_order_collisions_and_unchanged_small_json() {
    let (env, dir, _cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "Mixed"]));

    // Small-file-only batch keeps exact existing JSON shape (no `blobs`, no `publication`).
    let s0 = write(&dir.join("scratch/tiny.txt"), b"tiny");
    let out_small: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["attach", &id, s0.to_str().unwrap()])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert!(out_small.get("blobs").is_none(), "{out_small}");
    assert!(out_small.get("publication").is_none(), "{out_small}");
    assert_eq!(out_small["files"].as_array().unwrap().len(), 1);

    // Mixed batch preserves argument order in both `files` and `blobs` and commits atomically.
    let s1 = write(&dir.join("scratch/s1.txt"), b"one");
    let b1_bytes = vec![0x41u8; 64];
    let b1 = write(&dir.join("scratch/b1.bin"), &b1_bytes);
    let s2 = write(&dir.join("scratch/s2.txt"), b"two");
    let b2_bytes = vec![0x42u8; 80];
    let b2 = write(&dir.join("scratch/b2.bin"), &b2_bytes);

    let out_mixed: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args([
                "attach",
                &id,
                s1.to_str().unwrap(),
                b1.to_str().unwrap(),
                s2.to_str().unwrap(),
                b2.to_str().unwrap(),
                "--caption",
                "mixed batch",
            ])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let file_names: Vec<&str> = out_mixed["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    let blob_names: Vec<&str> = out_mixed["blobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["name"].as_str().unwrap())
        .collect();
    assert_eq!(file_names, vec!["s1.txt", "s2.txt"]);
    assert_eq!(blob_names, vec!["b1.bin", "b2.bin"]);
    assert_eq!(out_mixed["blobs"][0]["bytes"], 64);
    assert_eq!(out_mixed["blobs"][0]["store"], "tasks-private");
    assert_eq!(out_mixed["blobs"][0]["caption"], "mixed batch");
    assert_eq!(
        out_mixed["publication"]["state"], "published",
        "{out_mixed}"
    );
    assert!(out_mixed["publication"]["commit"].as_str().is_some());

    // Duplicate name against live blob fails before mutating records.
    let dup = write(&dir.join("scratch/dup/b1.bin"), b"small");
    let out_dup = blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, dup.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!out_dup.status.success());
    let err: serde_json::Value = serde_json::from_slice(&out_dup.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "attachment_exists", "{err}");
}

#[test]
fn blob_attach_quota_refusal_item_two_lands_no_subset() {
    let b1_bytes = vec![0x51u8; 64];
    let b2_bytes = vec![0x52u8; 64];
    // Encrypted size for 64 bytes = 64 + 32 + 16 = 112; reserve = 1000 -> needs 1112.
    let (env, dir, _cache_dir, fake_dir) = setup_blob_env(
        32,
        1000,
        serde_json::json!([{ "free": 1112 }, { "free": 1111 }]),
    );
    let id = id_of(env.json(&dir, &["add", "QuotaItemTwo"]));
    let s1 = write(&dir.join("scratch/small.txt"), b"ok");
    let b1 = write(&dir.join("scratch/b1.bin"), &b1_bytes);
    let b2 = write(&dir.join("scratch/b2.bin"), &b2_bytes);

    let out = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "attach",
            &id,
            s1.to_str().unwrap(),
            b1.to_str().unwrap(),
            b2.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "item 2 quota refusal must fail batch"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("b1.bin") && stderr.contains("b2.bin") && stderr.contains("sha256"),
        "error must report staged cache paths for recovery: {stderr}"
    );
    // No subset of names landed (neither small.txt nor b1.bin).
    assert!(notes(&env, &dir, &id).is_empty());
    assert!(!stored(&dir, &id, "small.txt").exists());
}

#[test]
fn blob_attach_stdin_failed_retry_from_cache_path_without_second_staging() {
    use std::os::unix::fs::PermissionsExt;

    let payload = vec![0x66u8; 96];
    let want_sha = format!("{:x}", sha2::Sha256::digest(&payload));
    // First attempt: quota 0 -> stages into cache, then fails remote upload and reports cache path.
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 0 }]));
    let id = id_of(env.json(&dir, &["add", "StdinRetry"]));

    let first = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "attach",
            &id,
            "-",
            "--name",
            "stream.bin",
            "--caption",
            "from stdin",
            "--note",
            "caller note",
        ])
        .write_stdin(payload.clone())
        .output()
        .unwrap();
    assert!(!first.status.success());
    let cache_path = cache_dir
        .join("sha256")
        .join(&want_sha[..2])
        .join(&want_sha);
    assert!(cache_path.is_file(), "staged blob must remain in cache");
    let first_err = String::from_utf8_lossy(&first.stderr);
    assert!(
        first_err.contains(&cache_path.display().to_string()),
        "failure must report cache path: {first_err}"
    );
    assert!(notes(&env, &dir, &id).is_empty());

    // Now restore quota and make staging directory read-only so a second staging file is impossible!
    std::fs::write(
        fake_dir.join("state.json"),
        serde_json::to_string(&serde_json::json!({
            "config": {
                "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
            },
            "about_queue": [{ "free": 999_999_999 }]
        }))
        .unwrap(),
    )
    .unwrap();
    let staging_dir = cache_dir.join("staging");
    std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o500)).unwrap();

    let retry_path = cache_dir
        .join("staging/../sha256/./")
        .join(&want_sha[..2])
        .join(&want_sha);
    let retry = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "attach",
            &id,
            retry_path.to_str().unwrap(),
            "--name",
            "stream.bin",
            "--caption",
            "from stdin",
            "--note",
            "caller note",
        ])
        .output()
        .unwrap();
    // Restore staging dir perms before asserting so TempDir cleanup succeeds.
    std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    assert!(
        retry.status.success(),
        "cache-path retry must succeed without staging: {}",
        String::from_utf8_lossy(&retry.stderr)
    );
    let out: serde_json::Value = serde_json::from_slice(&retry.stdout).unwrap();
    assert_eq!(out["blobs"][0]["name"], "stream.bin");
    assert_eq!(out["blobs"][0]["sha256"], want_sha);
    assert_eq!(out["blobs"][0]["caption"], "from stdin");
    assert_eq!(out["publication"]["state"], "published");
    let task_notes = notes(&env, &dir, &id);
    assert!(
        task_notes
            .iter()
            .any(|n| n.starts_with("blob: ") && n.contains("stream.bin"))
    );
    assert!(task_notes.iter().any(|n| n == "caller note"));
}

#[test]
fn blob_attach_retry_at_the_current_cap_stays_in_git() {
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 0 }]));
    let id = id_of(env.json(&dir, &["add", "Retry with a higher cap"]));
    let payload = [0x68u8; 96];
    let sha = format!("{:x}", sha2::Sha256::digest(payload));
    let source = write(&dir.join("scratch/capture.bin"), &payload);
    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, source.to_str().unwrap()])
        .assert()
        .failure();
    let cache_path = cache_dir.join("sha256").join(&sha[..2]).join(&sha);
    assert_eq!(std::fs::read(&cache_path).unwrap(), payload);
    let calls_path = fake_dir.join("calls.jsonl");
    let previous_calls = std::fs::read(&calls_path).unwrap();

    let config = dir.join("tasks/.config.toml");
    let config_text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        config_text.replace("max_bytes = 32", "max_bytes = 96"),
    )
    .unwrap();
    blob_cmd(&env, &dir, &fake_dir)
        .args([
            "attach",
            &id,
            cache_path.to_str().unwrap(),
            "--name",
            "capture.bin",
        ])
        .assert()
        .success();
    assert_eq!(
        std::fs::read(stored(&dir, &id, "capture.bin")).unwrap(),
        payload
    );
    assert_eq!(std::fs::read(calls_path).unwrap(), previous_calls);
}

#[test]
fn blob_attach_retired_project_refuses_before_cache_or_remote_io() {
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999 }]));
    let id = id_of(env.json(&dir, &["add", "Retired attachment target"]));
    let config = dir.join("tasks/.config.toml");
    let mut config_text = std::fs::read_to_string(&config).unwrap();
    config_text.push_str("\n[retired]\ndate = \"2026-11-01\"\nreason = \"done\"\n");
    std::fs::write(config, config_text).unwrap();
    let source = write(&dir.join("scratch/capture.bin"), &[0x68u8; 96]);

    let output = blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, source.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(common::err_kind(&output), "retired_project");
    assert!(!cache_dir.exists(), "retired attach created the cache");
    assert!(
        !fake_dir.join("calls.jsonl").exists(),
        "retired attach called rclone"
    );
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn blob_attach_upload_drains_and_bounds_noisy_rclone_stderr() {
    let (env, dir, _cache_dir, fake_dir) = setup_blob_env(32, 1000, serde_json::json!([]));
    let id = id_of(env.json(&dir, &["add", "Noisy upload"]));
    let src = write(&dir.join("scratch/capture.bin"), &[0x68u8; 96]);
    let state = fake_dir.join("state.json");
    let mut config: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&state).unwrap()).unwrap();
    config["about_queue"] = serde_json::json!([{ "free": 999_999 }]);
    config["rcat_fail"] = serde_json::json!({
        "code": 17,
        "stderr": format!("upload diagnostic\n{}\n401 Unauthorized", "x".repeat(1024 * 1024)),
    });
    std::fs::write(state, serde_json::to_vec(&config).unwrap()).unwrap();

    let output = blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .timeout(std::time::Duration::from_secs(5))
        .output()
        .unwrap();
    assert_eq!(
        output.status.code(),
        Some(1),
        "upload should return an error before the timeout"
    );
    assert!(
        output.stderr.len() < 32 * 1024,
        "upload error retained too much stderr"
    );
    let detail = common::err_detail(&output);
    assert!(detail.contains("remote authentication failure"), "{detail}");
    assert!(detail.contains("exit status: 17"), "{detail}");
    assert!(detail.contains("upload diagnostic"), "{detail}");
    assert!(notes(&env, &dir, &id).is_empty());
}

#[test]
fn blob_attach_cat_drains_and_bounds_noisy_rclone_stderr() {
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999 }]));
    let id = id_of(env.json(&dir, &["add", "Noisy read-back"]));
    let src = write(&dir.join("scratch/capture.bin"), &[0x68u8; 96]);
    set_noisy_cat_auth_failure(&fake_dir, "read-back diagnostic");

    let output = blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .timeout(std::time::Duration::from_secs(5))
        .output()
        .expect("noisy cat read-back should finish before the timeout");
    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stderr.len() < 32 * 1024,
        "cat read-back error retained too much stderr"
    );
    let detail = common::err_detail(&output);
    assert!(detail.contains("remote authentication failure"), "{detail}");
    assert!(detail.contains("exit status: 17"), "{detail}");
    assert!(detail.contains("read-back diagnostic"), "{detail}");
    assert!(notes(&env, &dir, &id).is_empty());
    assert!(
        std::fs::read_dir(cache_dir.join("staging"))
            .unwrap()
            .next()
            .is_none(),
        "failed read-back left a staged file"
    );
}

#[test]
fn blob_export_cat_drains_stderr_without_replacing_destination() {
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999 }]));
    let id = id_of(env.json(&dir, &["add", "Noisy cold export"]));
    let payload = [0x68u8; 96];
    let src = write(&dir.join("scratch/capture.bin"), &payload);
    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .assert()
        .success();

    std::fs::remove_dir_all(&cache_dir).unwrap();
    let destination = dir.join("scratch/existing-export.bin");
    write(&destination, b"previous destination bytes");
    set_noisy_cat_auth_failure(&fake_dir, "cold export diagnostic");
    let output = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "export",
            &id,
            "capture.bin",
            "-o",
            destination.to_str().unwrap(),
        ])
        .timeout(std::time::Duration::from_secs(5))
        .output()
        .expect("noisy cold export should finish before the timeout");

    assert_eq!(output.status.code(), Some(1));
    assert!(
        output.stderr.len() < 32 * 1024,
        "cold export error retained too much stderr"
    );
    let detail = common::err_detail(&output);
    assert!(detail.contains("remote authentication failure"), "{detail}");
    assert!(detail.contains("exit status: 17"), "{detail}");
    assert!(detail.contains("cold export diagnostic"), "{detail}");
    assert_eq!(
        std::fs::read(&destination).unwrap(),
        b"previous destination bytes"
    );
    assert!(
        std::fs::read_dir(cache_dir.join("staging"))
            .unwrap()
            .next()
            .is_none(),
        "failed cold export left a staged file"
    );
}

#[test]
fn blob_read_two_hosts_cold_list_offline_export_doc_nofetch_and_utf8() {
    let (env1, dir, _cache1, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env1.json(&dir, &["add", "ReadTest"]));

    let text_payload = "hello verified blob document across chunks\n".repeat(4);
    let mut bin_payload = vec![b'a'; 64];
    bin_payload.push(0xFF); // Invalid final UTF-8 byte!

    let text_src = write(&dir.join("scratch/doc.txt"), text_payload.as_bytes());
    let bin_src = write(&dir.join("scratch/bin.dat"), &bin_payload);
    blob_cmd(&env1, &dir, &fake_dir)
        .args([
            "attach",
            &id,
            text_src.to_str().unwrap(),
            bin_src.to_str().unwrap(),
        ])
        .assert()
        .success();

    env1.json(
        &dir,
        &[
            "edit",
            &id,
            "--ref",
            "doc-ref (context): files:doc.txt",
            "--ref",
            "bin-ref (context): files:bin.dat",
        ],
    );

    // Host 2: separate HOME/config/cache pointing at the same records checkout and fake remote.
    let env2 = TestEnv::new();
    let cache2 = env2.home.path().join("blob-cache-host2");
    write(
        &env2.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\n",
            cache2.display()
        )
        .as_bytes(),
    );

    // Cold offline `show` on Host 2 lists blobs with cached=false and makes ZERO network calls.
    let _ = std::fs::remove_file(fake_dir.join("calls.jsonl"));
    let shown: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env2, &dir, &fake_dir)
            .args(["show", &id])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let blobs = shown["blobs"].as_array().expect("show must expose blobs");
    assert_eq!(blobs.len(), 2, "{shown}");
    assert!(blobs.iter().all(|b| b["cached"] == false), "{blobs:?}");
    assert!(
        !fake_dir.join("calls.jsonl").exists(),
        "metadata show must make zero remote calls"
    );

    // Cold `doc --no-fetch` fails explicitly with zero network calls.
    let no_fetch = blob_cmd(&env2, &dir, &fake_dir)
        .args(["doc", &id, "doc-ref", "--no-fetch"])
        .output()
        .unwrap();
    assert!(!no_fetch.status.success());
    assert!(no_fetch.stdout.is_empty());
    assert!(!fake_dir.join("calls.jsonl").exists());

    // First `doc` fetches on demand, verifies, and streams exact UTF-8 bytes.
    let doc_out = blob_cmd(&env2, &dir, &fake_dir)
        .args(["doc", &id, "doc-ref"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(doc_out, text_payload.as_bytes());

    // Subsequent `doc --no-fetch` succeeds offline from warm cache with zero network calls!
    let _ = std::fs::remove_file(fake_dir.join("calls.jsonl"));
    let warm_doc = blob_cmd(&env2, &dir, &fake_dir)
        .args(["doc", &id, "doc-ref", "--no-fetch"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(warm_doc, text_payload.as_bytes());
    assert!(!fake_dir.join("calls.jsonl").exists());

    // Binary document with invalid final UTF-8 byte fails `doc` with zero stdout.
    let bad_doc = blob_cmd(&env2, &dir, &fake_dir)
        .args(["doc", &id, "bin-ref"])
        .output()
        .unwrap();
    assert!(!bad_doc.status.success());
    assert!(bad_doc.stdout.is_empty(), "zero stdout on invalid UTF-8");
    let err: serde_json::Value = serde_json::from_slice(&bad_doc.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "ref_not_text", "{err}");

    // Export to file, stdout pipe, and --verify on Host 2.
    let dest = env2.home.path().join("exported.dat");
    let exp_file: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env2, &dir, &fake_dir)
            .args(["export", &id, "bin.dat", "-o", dest.to_str().unwrap()])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(exp_file["integrity"]["passed"], true);
    assert_eq!(std::fs::read(&dest).unwrap(), bin_payload);

    let exp_pipe = blob_cmd(&env2, &dir, &fake_dir)
        .args(["export", &id, "bin.dat", "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(exp_pipe, bin_payload);

    let exp_verify: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env2, &dir, &fake_dir)
            .args(["export", &id, "bin.dat", "--verify"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(exp_verify["integrity"]["passed"], true);

    // Corrupt Host 2's cache: export fails integrity, writes zero stdout, and preserves existing dest!
    let bin_sha = format!("{:x}", sha2::Sha256::digest(&bin_payload));
    let cached_bin = cache2.join("sha256").join(&bin_sha[..2]).join(&bin_sha);
    std::fs::write(&cached_bin, vec![0x00u8; bin_payload.len()]).unwrap();
    std::fs::write(&dest, b"previous-destination-content").unwrap();

    let corrupt_file = blob_cmd(&env2, &dir, &fake_dir)
        .args(["export", &id, "bin.dat", "-o", dest.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!corrupt_file.status.success());
    assert_eq!(
        std::fs::read(&dest).unwrap(),
        b"previous-destination-content",
        "destination must be preserved on integrity failure"
    );
    let corrupt_pipe = blob_cmd(&env2, &dir, &fake_dir)
        .args(["export", &id, "bin.dat", "-o", "-"])
        .output()
        .unwrap();
    assert!(!corrupt_pipe.status.success());
    assert!(
        corrupt_pipe.stdout.is_empty(),
        "zero stdout on corrupt cache"
    );
}

#[test]
fn blob_read_pinned_historical_after_detach_reuse_and_host_loss() {
    let (env1, dir, cache1, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env1.json(&dir, &["add", "HistoricalBlob"]));

    let v1 = vec![0x11u8; 64];
    let v2 = vec![0x22u8; 80];
    let src1 = write(&dir.join("scratch/artifact.bin"), &v1);
    let out1: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env1, &dir, &fake_dir)
            .args(["attach", &id, src1.to_str().unwrap()])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let c1 = out1["publication"]["commit"].as_str().unwrap().to_string();

    // Detach and reuse the same logical name with v2.
    blob_cmd(&env1, &dir, &fake_dir)
        .args(["detach", &id, "artifact.bin", "superseded by v2"])
        .assert()
        .success();
    let src2 = write(&dir.join("scratch/v2/artifact.bin"), &v2);
    let out2: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env1, &dir, &fake_dir)
            .args(["attach", &id, src2.to_str().unwrap()])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let c2 = out2["publication"]["commit"].as_str().unwrap().to_string();

    // Lose original source files and Host 1's entire cache.
    std::fs::remove_file(&src1).unwrap();
    std::fs::remove_file(&src2).unwrap();
    std::fs::remove_dir_all(&cache1).unwrap();

    // Cold Host 2 recovers both historical C1 and C2 cleanly!
    let env2 = TestEnv::new();
    let cache2 = env2.home.path().join("blob-cache-host2");
    write(
        &env2.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\n",
            cache2.display()
        )
        .as_bytes(),
    );

    let out_v1 = blob_cmd(&env2, &dir, &fake_dir)
        .args(["export", &id, "artifact.bin", "--at", &c1, "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(out_v1, v1);

    let out_v2 = blob_cmd(&env2, &dir, &fake_dir)
        .args(["export", &id, "artifact.bin", "--at", &c2, "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(out_v2, v2);
}

#[test]
fn blob_maintenance_check_repair_prune_abandon_and_gc() {
    let (env, dir, cache_dir, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "MaintTest"]));
    let payload = vec![0x77u8; 96];
    let sha = format!("{:x}", sha2::Sha256::digest(&payload));
    let src = write(&dir.join("scratch/maint.bin"), &payload);

    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .assert()
        .success();

    // 1. Healthy local + remote -> present_local (exit 0).
    let chk: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "check", &id, "maint.bin"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(chk["state"], "present_local", "{chk}");
    assert_eq!(chk["local_state"], "verified");
    assert_eq!(chk["remote_candidates"], 1);

    // 2. Corrupt local cache -> check exits 1 with state="corrupt".
    let obj_path = cache_dir.join("sha256").join(&sha[..2]).join(&sha);
    std::fs::write(&obj_path, vec![0x00u8; 96]).unwrap();
    let corrupt_out = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "check", &id, "maint.bin"])
        .output()
        .unwrap();
    assert!(!corrupt_out.status.success());
    let corrupt_json: serde_json::Value = serde_json::from_slice(&corrupt_out.stdout).unwrap();
    assert_eq!(corrupt_json["state"], "corrupt", "{corrupt_json}");

    // Neither an unavailable remote nor an unverifiable candidate displaces the local object.
    let state = fake_dir.join("state.json");
    let original_state = std::fs::read(&state).unwrap();
    let candidate = std::fs::read_dir(fake_dir.join("objects"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name()
        .into_string()
        .unwrap();
    for (key, value) in [
        (
            "list_override",
            serde_json::json!({ "code": 1, "stderr": "offline" }),
        ),
        ("read_fail", serde_json::json!({ (candidate): "corrupt" })),
    ] {
        let mut config: serde_json::Value = serde_json::from_slice(&original_state).unwrap();
        config[key] = value;
        std::fs::write(&state, serde_json::to_vec(&config).unwrap()).unwrap();
        blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "repair", &id, "maint.bin"])
            .assert()
            .failure();
        assert_eq!(std::fs::read(&obj_path).unwrap(), vec![0x00u8; 96]);
        assert!(!cache_dir.join("quarantine").exists());
        assert!(
            std::fs::read_dir(cache_dir.join("staging"))
                .unwrap()
                .next()
                .is_none()
        );
    }
    std::fs::write(state, original_state).unwrap();

    // 3. Repair preserves suspect bytes and installs verified replacement.
    let rep: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "repair", &id, "maint.bin"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let preserved = PathBuf::from(rep["preserved_path"].as_str().unwrap());
    assert!(preserved.is_file(), "suspect bytes must be preserved");
    assert_eq!(std::fs::read(&preserved).unwrap(), vec![0x00u8; 96]);
    assert_eq!(std::fs::read(&obj_path).unwrap(), payload);

    // Repair preserves the public error for an unsafe object path, even with a valid remote.
    let displaced = obj_path.with_extension("displaced");
    std::fs::rename(&obj_path, &displaced).unwrap();
    std::os::unix::fs::symlink(&displaced, &obj_path).unwrap();
    let unsafe_repair = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "repair", &id, "maint.bin"])
        .output()
        .unwrap();
    assert_eq!(common::err_kind(&unsafe_repair), "attachment_unsafe");
    assert!(std::fs::symlink_metadata(&obj_path).unwrap().is_symlink());
    assert!(
        std::fs::read_dir(cache_dir.join("staging"))
            .unwrap()
            .next()
            .is_none()
    );
    std::fs::rename(displaced, &obj_path).unwrap();

    // 4. Normal prune proves remote copy and removes local cache; check now says remote_present (exit 0).
    let pruned: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "prune", "tasks-private", &sha])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(pruned["removed"], true);
    assert!(pruned["verified_remote_candidate"].as_str().is_some());
    assert!(!obj_path.exists());

    let remote_only: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "check", &id, "maint.bin"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(remote_only["state"], "remote_present", "{remote_only}");

    // 5. GC report classifies referenced vs candidate_orphan without deleting anything.
    let orphan_sha = "f".repeat(64);
    let orphan_name = format!("{orphan_sha}.orphan-uuid");
    std::fs::write(fake_dir.join("objects").join(&orphan_name), b"orphan").unwrap();
    let gc: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "gc", "tasks-private"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(gc["complete"], true, "{gc}");
    assert!(
        gc["referenced_digests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d == &sha)
    );
    assert_eq!(gc["candidate_orphans"], serde_json::json!([orphan_name]));
    assert!(
        fake_dir.join("objects").join(&orphan_name).is_file(),
        "gc must never delete remote bytes"
    );

    // 6. --abandon refuses referenced digest, succeeds on unreferenced stranded cache entry.
    let bad_abandon = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "prune", "tasks-private", &sha, "--abandon"])
        .output()
        .unwrap();
    assert!(!bad_abandon.status.success());

    let stranded_path = cache_dir
        .join("sha256")
        .join(&orphan_sha[..2])
        .join(&orphan_sha);
    write(&stranded_path, b"stranded-stdin");
    let ok_abandon: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "prune", "tasks-private", &orphan_sha, "--abandon"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(ok_abandon["mode"], "abandon");
    assert_eq!(ok_abandon["removed"], true);
    assert!(!stranded_path.exists());

    // 7. Missing remote + absent local -> check exits 1 with state="missing".
    for entry in std::fs::read_dir(fake_dir.join("objects")).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let missing_out = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "check", &id, "maint.bin"])
        .output()
        .unwrap();
    assert!(!missing_out.status.success());
    let missing_json: serde_json::Value = serde_json::from_slice(&missing_out.stdout).unwrap();
    assert_eq!(missing_json["state"], "missing", "{missing_json}");

    // 8. Auth failure -> check exits 1 with state="unknown" and remote_state="auth_error".
    std::fs::write(
        fake_dir.join("state.json"),
        serde_json::to_string(&serde_json::json!({
            "list_override": { "code": 1, "stderr": "401 Unauthorized" }
        }))
        .unwrap(),
    )
    .unwrap();
    let auth_out = blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "check", &id, "maint.bin"])
        .output()
        .unwrap();
    assert!(!auth_out.status.success());
    let auth_json: serde_json::Value = serde_json::from_slice(&auth_out.stdout).unwrap();
    assert_eq!(auth_json["state"], "unknown", "{auth_json}");
    assert_eq!(auth_json["remote_state"], "auth_error", "{auth_json}");
}

fn isolated_cmd(home: &std::path::Path, bin: &str) -> std::process::Command {
    let mut cmd = std::process::Command::new(bin);
    cmd.env_clear();
    for (k, v) in common::isolated_env(home) {
        cmd.env(k, v);
    }
    cmd
}

fn git_head(env: &TestEnv, dir: &std::path::Path) -> String {
    let out = isolated_cmd(env.home.path(), "git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git rev-parse HEAD failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn find_real_rclone(env: &TestEnv) -> String {
    let out = isolated_cmd(env.home.path(), "which")
        .arg("rclone")
        .output()
        .expect("check rclone");
    assert!(
        out.status.success(),
        "rclone must be installed for real crypt-over-local tests"
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[test]
fn blob_maintenance_migrate_protects_and_verifies_exports() {
    let (env, dir, _cache_dir, fake_dir) =
        setup_blob_env(64, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "MigrateTest"]));
    let bytes = b"ordinary-attachment-to-migrate";
    let src = write(&dir.join("scratch/legacy.bin"), bytes);
    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .assert()
        .success();
    let old_commit = git_head(&env, &dir);

    // Protected retained manifest name is refused.
    let bad = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "blob",
            "migrate",
            &id,
            "retained-manifest-abc.json",
            "--at",
            &old_commit,
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());

    // Eligible ordinary attachment migrates cleanly and removes working Git file.
    let mig: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "migrate", &id, "legacy.bin", "--at", &old_commit])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(mig["publication"]["state"], "published", "{mig}");
    assert!(!stored(&dir, &id, "legacy.bin").exists());

    // Old pinned commit and new commit both export identical bytes!
    let old_exp = blob_cmd(&env, &dir, &fake_dir)
        .args(["export", &id, "legacy.bin", "--at", &old_commit, "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(old_exp, bytes);

    let new_commit = mig["publication"]["commit"].as_str().unwrap();
    let new_exp = blob_cmd(&env, &dir, &fake_dir)
        .args(["export", &id, "legacy.bin", "--at", new_commit, "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(new_exp, bytes);
}

#[test]
fn blob_round_trip_real_crypt_over_local_no_spooling_retry() {
    use std::os::unix::fs::PermissionsExt;

    let (env1, dir, cache1, _unused_fake) =
        setup_blob_env(65_536, 10_000, serde_json::json!([{ "free": 0 }]));
    let real_rclone = find_real_rclone(&env1);
    let id = id_of(env1.json(&dir, &["add", "RealCryptRoundTrip"]));

    // Build an isolated real rclone crypt-over-local configuration.
    let rclone_root = env1.home.path().join("rclone-real");
    let remote_dir = rclone_root.join("backing-blobs");
    let watched_tmp = rclone_root.join("watched-tmp");
    std::fs::create_dir_all(&remote_dir).unwrap();
    std::fs::create_dir_all(&watched_tmp).unwrap();

    let obscure = |secret: &str| -> String {
        let out = isolated_cmd(env1.home.path(), &real_rclone)
            .args(["obscure", secret])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let pw = obscure("test-passphrase-for-blob-tier");
    let salt = obscure("test-salt-for-blob-tier");
    let rclone_conf = rclone_root.join("rclone.conf");
    std::fs::write(
        &rclone_conf,
        format!(
            "[gdrive]\ntype = local\n\n[tasks-crypt]\ntype = crypt\nremote = gdrive:{}\npassword = {pw}\npassword2 = {salt}\n",
            remote_dir.display()
        ),
    )
    .unwrap();

    // Wrapper delegates everything except `about` (which local backend lacks) to real rclone.
    // For `rcat`, pin both --temp-dir and TMPDIR to `watched_tmp` so inotify verifies zero spooling.
    let other_tmp = rclone_root.join("other-tmp");
    std::fs::create_dir_all(&other_tmp).unwrap();
    let quota_file = rclone_root.join("quota.json");
    std::fs::write(&quota_file, r#"{"free": 0}"#).unwrap();
    let wrapper = rclone_root.join("rclone-wrapper.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"about\" ]; then\n  cat '{}'\n  exit 0\nfi\nif [ \"$1\" = \"rcat\" ]; then\n  export TMPDIR='{}'\n  exec '{}' --config '{}' --temp-dir '{}' \"$@\"\nfi\nexport TMPDIR='{}'\nexec '{}' --config '{}' --temp-dir '{}' \"$@\"\n",
            quota_file.display(),
            watched_tmp.display(),
            real_rclone,
            rclone_conf.display(),
            watched_tmp.display(),
            other_tmp.display(),
            real_rclone,
            rclone_conf.display(),
            other_tmp.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    // Point host config at the real crypt remote root (the provisioned flat directory).
    let host_cfg = env1.home.path().join(".config/tasks/config.toml");
    write(
        &host_cfg,
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\nreserve_bytes = 10000\n",
            cache1.display()
        )
        .as_bytes(),
    );

    // Step 1: Above-threshold payload (200 KiB) via stdin fails quota=0 after staging into cache.
    let payload: Vec<u8> = (0..(200 * 1024))
        .map(|i| ((i * 31 + 17) % 251) as u8)
        .collect();
    let want_sha = format!("{:x}", sha2::Sha256::digest(&payload));

    let first = env1
        .cmd(&dir)
        .env("TASKS_RCLONE_BIN", &wrapper)
        .args(["attach", &id, "-", "--name", "real-stream.bin"])
        .write_stdin(payload.clone())
        .output()
        .unwrap();
    assert!(!first.status.success());
    let cache_path = cache1.join("sha256").join(&want_sha[..2]).join(&want_sha);
    assert!(cache_path.is_file());

    // Step 2: Restore quota, lock cache staging dir read-only, start Linux inotify watch on
    // `watched_tmp`, and run cache-path retry uploading to real crypt-over-local rclone!
    std::fs::write(&quota_file, r#"{"free": 1000000000}"#).unwrap();
    let staging_dir = cache1.join("staging");
    std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o500)).unwrap();

    let inotify_fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(inotify_fd >= 0, "inotify_init1 failed");
    let c_watch = std::ffi::CString::new(watched_tmp.to_str().unwrap()).unwrap();
    let wd = unsafe {
        libc::inotify_add_watch(
            inotify_fd,
            c_watch.as_ptr(),
            libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MODIFY | libc::IN_Q_OVERFLOW,
        )
    };
    assert!(wd >= 0, "inotify_add_watch failed");

    let retry = env1
        .cmd(&dir)
        .env("TASKS_RCLONE_BIN", &wrapper)
        .args([
            "attach",
            &id,
            cache_path.to_str().unwrap(),
            "--name",
            "real-stream.bin",
        ])
        .output()
        .unwrap();
    std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o700)).unwrap();

    // Drain inotify events: require zero file creation, move-in, modify, or overflow events!
    let mut ev_buf = [0u8; 4096];
    let n = unsafe { libc::read(inotify_fd, ev_buf.as_mut_ptr().cast(), ev_buf.len()) };
    unsafe {
        libc::close(inotify_fd);
    }
    if n > 0 {
        let mut names = Vec::new();
        let mut off = 0usize;
        while off + std::mem::size_of::<libc::inotify_event>() <= n as usize {
            let ev: libc::inotify_event =
                unsafe { std::ptr::read_unaligned(ev_buf.as_ptr().add(off).cast()) };
            let name_start = off + std::mem::size_of::<libc::inotify_event>();
            let name_end = (name_start + ev.len as usize).min(n as usize);
            let raw = &ev_buf[name_start..name_end];
            let name = String::from_utf8_lossy(raw)
                .trim_end_matches('\0')
                .to_string();
            names.push(format!("mask=0x{:x} name={name:?}", ev.mask));
            off = name_end;
        }
        panic!(
            "rclone or tasks created/wrote transient file in watched temp dir: {names:?}; retry status={:?} stderr={}",
            retry.status,
            String::from_utf8_lossy(&retry.stderr)
        );
    }
    assert!(
        retry.status.success(),
        "real crypt retry failed: {}",
        String::from_utf8_lossy(&retry.stderr)
    );

    // Step 3: Discard Host 1's cache completely and recover exact bytes on cold Host 2!
    std::fs::remove_dir_all(&cache1).unwrap();
    let env2 = TestEnv::new();
    let cache2 = env2.home.path().join("blob-cache-host2");
    write(
        &env2.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\n",
            cache2.display()
        )
        .as_bytes(),
    );

    let recovered = env2
        .cmd(&dir)
        .env("TASKS_RCLONE_BIN", &wrapper)
        .args(["export", &id, "real-stream.bin", "-o", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(recovered.len(), payload.len());
    assert_eq!(format!("{:x}", sha2::Sha256::digest(&recovered)), want_sha);
}

#[test]
fn blob_review_fix_same_digest_batch_no_deadlock() {
    let (env, dir, _cache, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "SameDigestBatch"]));
    let payload = vec![0x91u8; 64];
    let f1 = write(&dir.join("scratch/copy1.bin"), &payload);
    let f2 = write(&dir.join("scratch/copy2.bin"), &payload);

    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-rclone.py");
    let mut child = env
        .raw(&dir)
        .env("TASKS_RCLONE_BIN", script)
        .env("FAKE_RCLONE_DIR", &fake_dir)
        .args(["attach", &id, f1.to_str().unwrap(), f2.to_str().unwrap()])
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if std::time::Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("same-digest multi-blob attach deadlocked!");
    };
    assert!(status.success(), "same-digest batch must succeed: {status}");
    let out = child.wait_with_output().unwrap();
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(val["blobs"].as_array().unwrap().len(), 2);
    assert_eq!(val["blobs"][0]["sha256"], val["blobs"][1]["sha256"]);
}

#[test]
fn blob_review_fix_multipart_detach_then_blob_reuse_and_detach() {
    let (env, dir, _cache, fake_dir) =
        setup_blob_env(512, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let cfg = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&cfg).unwrap();
    text.push_str("multipart_validators = []\n");
    std::fs::write(&cfg, text).unwrap();
    git(&dir, &["add", "tasks/.config.toml"]);
    git(&dir, &["commit", "-m", "enable multipart validators"]);

    let id = id_of(env.json(&dir, &["add", "MpThenBlob"]));
    let mp_src = write(
        &dir.join("scratch/report.txt"),
        "line\n".repeat(150).as_bytes(),
    );
    env.json(
        &dir,
        &["attach", &id, mp_src.to_str().unwrap(), "--multipart"],
    );
    env.json(&dir, &["detach", &id, "report.txt", "replace with blob"]);

    let blob_src = write(&dir.join("scratch/report.txt"), &[0xABu8; 600]);
    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, blob_src.to_str().unwrap()])
        .assert()
        .success();

    let det: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["detach", &id, "report.txt", "remove blob"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(det["name"], "report.txt");
    let shown = env.json(&dir, &["show", &id]);
    assert!(
        shown.get("blobs").is_none() || shown["blobs"].as_array().unwrap().is_empty(),
        "blob must be detached, not left live: {shown}"
    );
}

#[test]
fn blob_review_fix_inventory_no_synthetic_path_and_pretty_blobs() {
    let (env1, dir, _cache1, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env1.json(&dir, &["add", "InventoryBlobs"]));
    let s1 = write(&dir.join("scratch/refd.bin"), &[0x31u8; 64]);
    let s2 = write(&dir.join("scratch/unrefd.bin"), &[0x32u8; 64]);
    blob_cmd(&env1, &dir, &fake_dir)
        .args(["attach", &id, s1.to_str().unwrap(), s2.to_str().unwrap()])
        .assert()
        .success();
    env1.json(
        &dir,
        &["edit", &id, "--ref", "r1 (context): files:refd.bin"],
    );

    let env2 = TestEnv::new();
    let cache2 = env2.home.path().join("blob-cache-host2");
    write(
        &env2.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:blobs\"\nquota_remote = \"gdrive\"\n",
            cache2.display()
        )
        .as_bytes(),
    );
    let shown: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env2, &dir, &fake_dir)
            .args(["show", &id])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let inv = shown["inventory"].as_array().unwrap();
    let r1 = inv
        .iter()
        .find(|r| r["reference"] == "files:refd.bin")
        .expect("referenced blob in inventory");
    assert_eq!(r1["status"], "not_local", "{r1}");
    assert!(
        r1.get("path").is_none(),
        "must not synthesize ordinary path: {r1}"
    );

    let r2 = inv
        .iter()
        .find(|r| r["reference"] == "files:unrefd.bin")
        .expect("unreferenced blob must appear in inventory");
    assert_eq!(r2["status"], "not_local", "{r2}");
    assert!(
        r2.get("path").is_none(),
        "must not synthesize ordinary path: {r2}"
    );

    let pretty = String::from_utf8(
        blob_cmd(&env2, &dir, &fake_dir)
            .args(["show", &id, "--pretty"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();
    assert!(
        pretty.contains("refd.bin") && pretty.contains("unrefd.bin"),
        "{pretty}"
    );
}

#[test]
fn blob_review_fix_migrate_journal_recovery_and_over_cap_legacy() {
    let (env, dir, _cache, fake_dir) =
        setup_blob_env(128, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "MigrateRecover"]));
    let bytes = vec![0x44u8; 96];
    let src = write(&dir.join("scratch/old-large.bin"), &bytes);
    blob_cmd(&env, &dir, &fake_dir)
        .args(["attach", &id, src.to_str().unwrap()])
        .assert()
        .success();
    let old_commit = git_head(&env, &dir);

    let cfg = dir.join("tasks/.config.toml");
    let updated = std::fs::read_to_string(&cfg)
        .unwrap()
        .replace("max_bytes = 128", "max_bytes = 32");
    std::fs::write(&cfg, updated).unwrap();
    git(&dir, &["add", "tasks/.config.toml"]);
    git(&dir, &["commit", "-m", "lower cap"]);

    let interrupted = blob_cmd(&env, &dir, &fake_dir)
        .env("TASKS_ATTACH_STOP_AFTER", "saved")
        .args(["blob", "migrate", &id, "old-large.bin", "--at", &old_commit])
        .output()
        .unwrap();
    assert_eq!(interrupted.status.code(), Some(86));
    assert!(
        stored(&dir, &id, "old-large.bin").exists(),
        "interrupted before removal"
    );

    let _ = blob_cmd(&env, &dir, &fake_dir)
        .args(["show", &id])
        .assert()
        .success();
    assert!(
        !stored(&dir, &id, "old-large.bin").exists(),
        "journal recovery must remove physical file atomically"
    );
    let (ok, check) = check_json(&env, &dir);
    assert!(ok, "check must be clean after journal recovery: {check}");
}

#[test]
#[ignore = "explicit multi-GiB streaming pilot; run with just test-one --test attachments -- --ignored blob_round_trip_multi_gib_streaming --nocapture"]
fn blob_round_trip_multi_gib_streaming() {
    use std::ffi::CString;
    use std::io::{Read, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::PermissionsExt;

    fn wait4_with_maxrss(mut child: std::process::Child) -> (i32, i64, Vec<u8>, Vec<u8>) {
        let mut stdout_pipe = child.stdout.take().unwrap();
        let mut stderr_pipe = child.stderr.take().unwrap();
        let t_out = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stdout_pipe.read_to_end(&mut buf);
            buf
        });
        let t_err = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = stderr_pipe.read_to_end(&mut buf);
            buf
        });
        let mut status: libc::c_int = 0;
        let mut rusage: libc::rusage = unsafe { std::mem::zeroed() };
        let pid = child.id() as libc::pid_t;
        let rc = unsafe { libc::wait4(pid, &mut status, 0, &mut rusage) };
        assert_eq!(rc, pid, "wait4 failed for pid {pid}");
        let exit_code = if libc::WIFEXITED(status) {
            libc::WEXITSTATUS(status)
        } else {
            -1
        };
        let stdout = t_out.join().unwrap();
        let stderr = t_err.join().unwrap();
        // Child was already reaped by wait4; forget `child` so its Drop doesn't wait again.
        std::mem::forget(child);
        (exit_code, rusage.ru_maxrss, stdout, stderr)
    }

    fn drain_inotify(fd: libc::c_int) -> (Vec<String>, bool) {
        let mut ev_buf = [0u8; 8192];
        let mut events = Vec::new();
        let mut overflow = false;
        loop {
            let n = unsafe { libc::read(fd, ev_buf.as_mut_ptr().cast(), ev_buf.len()) };
            if n <= 0 {
                break;
            }
            let mut off = 0usize;
            while off + std::mem::size_of::<libc::inotify_event>() <= n as usize {
                let ev: libc::inotify_event =
                    unsafe { std::ptr::read_unaligned(ev_buf.as_ptr().add(off).cast()) };
                if ev.mask & libc::IN_Q_OVERFLOW != 0 {
                    overflow = true;
                }
                let name_start = off + std::mem::size_of::<libc::inotify_event>();
                let name_end = name_start + ev.len as usize;
                let name = if ev.len > 0 && name_end <= n as usize {
                    let bytes = &ev_buf[name_start..name_end];
                    let nul = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                    String::from_utf8_lossy(&bytes[..nul]).into_owned()
                } else {
                    String::new()
                };
                events.push(format!("mask={:#x} name={name:?}", ev.mask));
                off = name_end;
            }
        }
        unsafe {
            libc::close(fd);
        }
        (events, overflow)
    }

    let (env1, dir, cache1, _) =
        setup_blob_env(1024 * 1024, 10_000, serde_json::json!([{ "free": 0 }]));
    let real_rclone = find_real_rclone(&env1);
    let id = id_of(env1.json(&dir, &["add", "MultiGiB"]));

    let rclone_root = env1.home.path().join("rclone-multi");
    let remote_dir = rclone_root.join("backing");
    let watched_tmp = rclone_root.join("watched-tmp");
    let other_tmp = rclone_root.join("other-tmp");
    let rcat_log = rclone_root.join("rcat.log");
    std::fs::create_dir_all(&remote_dir).unwrap();
    std::fs::create_dir_all(&watched_tmp).unwrap();
    std::fs::create_dir_all(&other_tmp).unwrap();

    let obscure = |s: &str| {
        let out = isolated_cmd(env1.home.path(), &real_rclone)
            .args(["obscure", s])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let rclone_conf = rclone_root.join("rclone.conf");
    std::fs::write(
        &rclone_conf,
        format!(
            "[gdrive]\ntype = local\n\n[tasks-crypt]\ntype = crypt\nremote = gdrive:{}\npassword = {}\npassword2 = {}\n",
            remote_dir.display(),
            obscure("multi-gib-pass"),
            obscure("multi-gib-salt")
        ),
    )
    .unwrap();
    let quota_file = rclone_root.join("quota.json");
    // Step 1 starts with free=0 so initial attach stages to cache1 then fails before upload.
    std::fs::write(&quota_file, r#"{"free": 0}"#).unwrap();
    let wrapper = rclone_root.join("wrapper.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"about\" ]; then cat '{}'; exit 0; fi\nif [ \"$1\" = \"rcat\" ]; then\n  echo \"rcat\" >> '{}'\n  export TMPDIR='{}'\n  exec '{}' --config '{}' --temp-dir '{}' \"$@\"\nfi\nexec '{}' --config '{}' --temp-dir '{}' \"$@\"\n",
            quota_file.display(),
            rcat_log.display(),
            watched_tmp.display(),
            real_rclone,
            rclone_conf.display(),
            watched_tmp.display(),
            real_rclone,
            rclone_conf.display(),
            other_tmp.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    write(
        &env1.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\nreserve_bytes = 10000\n",
            cache1.display()
        )
        .as_bytes(),
    );

    let total_mib = 2150usize;
    let total_bytes = (total_mib as u64) * 1024 * 1024;
    let src_path = env1.home.path().join("multi.bin");
    let mut f = std::fs::File::create(&src_path).unwrap();
    let mut hasher = sha2::Sha256::new();
    let chunk = vec![0x5Au8; 1024 * 1024];
    for _ in 0..total_mib {
        f.write_all(&chunk).unwrap();
        hasher.update(&chunk);
    }
    drop(f);
    let want_sha = format!("{:x}", hasher.finalize());

    // Step 1: Initial attach stages into cache1, then fails quota check with 0 rcat transfers.
    let mut c1 = env1.raw(&dir);
    c1.env("TASKS_RCLONE_BIN", &wrapper)
        .args(["attach", &id, src_path.to_str().unwrap()]);
    let (code1, rss1_kib, _out1, err1) = wait4_with_maxrss(c1.spawn().unwrap());
    assert_ne!(code1, 0, "initial attach must fail on free=0 quota");
    let err1_str = String::from_utf8_lossy(&err1);
    let cached_path = cache1.join("sha256").join(&want_sha[..2]).join(&want_sha);
    assert!(
        err1_str.contains(&cached_path.display().to_string()),
        "failure must report cache path for retry: {err1_str}"
    );
    assert!(cached_path.is_file(), "staged cache object must exist");
    assert!(
        !rcat_log.exists(),
        "zero rcat transfer attempts before quota passes"
    );

    // Step 2: Restore quota, watch rcat's temp dir AND cache1/staging with inotify, then retry
    // directly from the reported cache path.
    std::fs::write(&quota_file, r#"{"free": 100000000000}"#).unwrap();
    let staging_dir = cache1.join("staging");
    std::fs::create_dir_all(&staging_dir).unwrap();

    let tmp_fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(tmp_fd >= 0);
    let tmp_c = CString::new(watched_tmp.as_os_str().as_bytes()).unwrap();
    let tmp_wd = unsafe {
        libc::inotify_add_watch(
            tmp_fd,
            tmp_c.as_ptr(),
            libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MODIFY,
        )
    };
    assert!(tmp_wd >= 0);

    let stg_fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    assert!(stg_fd >= 0);
    let stg_c = CString::new(staging_dir.as_os_str().as_bytes()).unwrap();
    let stg_wd = unsafe {
        libc::inotify_add_watch(
            stg_fd,
            stg_c.as_ptr(),
            libc::IN_CREATE | libc::IN_MOVED_TO | libc::IN_MODIFY,
        )
    };
    assert!(stg_wd >= 0);

    let mut c2 = env1.raw(&dir);
    c2.env("TASKS_RCLONE_BIN", &wrapper).args([
        "attach",
        &id,
        cached_path.to_str().unwrap(),
        "--name",
        "multi.bin",
    ]);
    let (code2, rss2_kib, out2, err2) = wait4_with_maxrss(c2.spawn().unwrap());
    let (tmp_events, tmp_overflow) = drain_inotify(tmp_fd);
    let (stg_events, stg_overflow) = drain_inotify(stg_fd);

    assert_eq!(
        code2,
        0,
        "cache-path retry attach failed: {}",
        String::from_utf8_lossy(&err2)
    );
    assert!(!tmp_overflow, "inotify overflow on watched_tmp");
    assert!(
        tmp_events.is_empty(),
        "rcat spooled transient files into temp dir: {tmp_events:?}"
    );
    assert!(!stg_overflow, "inotify overflow on cache staging dir");
    assert!(
        stg_events.is_empty(),
        "cache-path retry created second staging files: {stg_events:?}"
    );
    let rcat_attempts = std::fs::read_to_string(&rcat_log)
        .unwrap_or_default()
        .lines()
        .count();
    assert_eq!(
        rcat_attempts, 1,
        "expected exactly 1 rcat transfer attempt on retry"
    );

    let out: serde_json::Value = serde_json::from_slice(&out2).unwrap();
    assert_eq!(out["blobs"][0]["sha256"], want_sha);
    assert_eq!(out["blobs"][0]["bytes"], total_bytes);

    let max_rss_bound_kib: i64 = 512 * 1024; // 512 MiB ceiling, far below 2150 MiB object size
    assert!(
        rss1_kib < max_rss_bound_kib,
        "initial stage MaxRSS {rss1_kib} KiB exceeded {max_rss_bound_kib} KiB"
    );
    assert!(
        rss2_kib < max_rss_bound_kib,
        "retry upload MaxRSS {rss2_kib} KiB exceeded {max_rss_bound_kib} KiB"
    );

    // Step 3: Discard Host 1 source and cache1 completely; recover on isolated cold Host 2.
    std::fs::remove_file(&src_path).unwrap();
    std::fs::remove_dir_all(&cache1).unwrap();

    let env2 = TestEnv::new();
    let cache2 = env2.home.path().join("blob-cache-host2");
    write(
        &env2.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"gdrive\"\nreserve_bytes = 10000\n",
            cache2.display()
        )
        .as_bytes(),
    );
    let exported_path = env2.home.path().join("recovered.bin");
    let mut c3 = env2.raw(&dir);
    c3.env("TASKS_RCLONE_BIN", &wrapper).args([
        "export",
        &id,
        "multi.bin",
        "--output",
        exported_path.to_str().unwrap(),
    ]);
    let (code3, rss3_kib, _out3, err3) = wait4_with_maxrss(c3.spawn().unwrap());
    assert_eq!(
        code3,
        0,
        "cold Host 2 export failed: {}",
        String::from_utf8_lossy(&err3)
    );
    assert!(
        rss3_kib < max_rss_bound_kib,
        "cold export MaxRSS {rss3_kib} KiB exceeded {max_rss_bound_kib} KiB"
    );

    let mut exp_file = std::fs::File::open(&exported_path).unwrap();
    let mut exp_hasher = sha2::Sha256::new();
    let mut exp_total = 0u64;
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = exp_file.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        exp_hasher.update(&buf[..n]);
        exp_total += n as u64;
    }
    assert_eq!(exp_total, total_bytes);
    assert_eq!(format!("{:x}", exp_hasher.finalize()), want_sha);

    let backing_bytes: u64 = std::fs::read_dir(&remote_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    let cache2_staging_entries = cache2
        .join("staging")
        .read_dir()
        .map(|rd| rd.count())
        .unwrap_or(0);
    assert_eq!(
        cache2_staging_entries, 0,
        "no leftover staging files in cache2"
    );

    println!(
        "MULTI_GIB_METRICS: object_bytes={total_bytes} backing_crypt_bytes={backing_bytes} stage_maxrss_kib={rss1_kib} retry_upload_maxrss_kib={rss2_kib} cold_export_maxrss_kib={rss3_kib} rcat_attempts={rcat_attempts} watched_tmp_events=0 retry_staging_events=0 sha256={want_sha}"
    );
}

#[test]
fn blob_revise_side_branch_merge_not_abandoned() {
    let (env, dir, cache, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "SideBranchBlob"]));

    // Create a side branch, attach a blob there, then merge it into main keeping main's tree (-s ours).
    git(&dir, &["checkout", "-b", "side"]);
    let payload = [0x61u8; 64];
    let src = write(&dir.join("scratch/side.bin"), &payload);
    let att: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["attach", &id, src.to_str().unwrap()])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let sha = att["blobs"][0]["sha256"].as_str().unwrap().to_string();
    let side_commit = git_head(&env, &dir);

    git(&dir, &["checkout", "main"]);
    git(
        &dir,
        &[
            "merge",
            "-s",
            "ours",
            "side",
            "-m",
            "merge side keeping main tasks tree",
        ],
    );
    git(&dir, &["branch", "-d", "side"]);

    // Remove the remote copy so --abandon would destroy the last local copy if reachability missed it.
    let remote_root = fake_dir.join("objects");
    for entry in std::fs::read_dir(&remote_root).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            std::fs::remove_file(p).unwrap();
        }
    }

    let gc: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "gc", "tasks-private"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(gc["complete"], true, "gc should be complete: {gc}");
    assert!(
        gc["referenced_digests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str() == Some(sha.as_str())),
        "side-branch commit reachable via merge parent must be referenced: {gc}"
    );

    blob_cmd(&env, &dir, &fake_dir)
        .args(["blob", "prune", "tasks-private", &sha, "--abandon"])
        .assert()
        .failure();

    assert!(
        cache.join("sha256").join(&sha[..2]).join(&sha).exists(),
        "local cache copy must remain intact after refused --abandon"
    );
    let exported = blob_cmd(&env, &dir, &fake_dir)
        .args([
            "export",
            &id,
            "side.bin",
            "--at",
            &side_commit,
            "--output",
            "-",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert_eq!(exported, payload);
}

#[test]
fn blob_revise_concurrent_opposite_order_batches_no_deadlock() {
    let (env, dir, _cache, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id1 = id_of(env.json(&dir, &["add", "Batch1"]));
    let id2 = id_of(env.json(&dir, &["add", "Batch2"]));

    // Use two distinct blobs; spawn two concurrent attach processes in opposite order ([A, B] vs [B, A])
    // repeated across a few pairs to reliably expose opposite-order lock cycles without hanging.
    let fa = write(&dir.join("scratch/a.bin"), &[0x71u8; 64]);
    let fb = write(&dir.join("scratch/b.bin"), &[0x72u8; 64]);
    let rclone_bin =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-rclone.py");

    let mut c1 = env.raw(&dir);
    c1.env("TASKS_RCLONE_BIN", &rclone_bin)
        .env("FAKE_RCLONE_DIR", &fake_dir)
        .args(["attach", &id1, fa.to_str().unwrap(), fb.to_str().unwrap()]);

    let mut c2 = env.raw(&dir);
    c2.env("TASKS_RCLONE_BIN", &rclone_bin)
        .env("FAKE_RCLONE_DIR", &fake_dir)
        .args(["attach", &id2, fb.to_str().unwrap(), fa.to_str().unwrap()]);

    let mut child1 = c1.spawn().unwrap();
    let mut child2 = c2.spawn().unwrap();

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    let mut done1 = false;
    let mut done2 = false;
    while !(done1 && done2) {
        if !done1 && child1.try_wait().unwrap().is_some() {
            done1 = true;
        }
        if !done2 && child2.try_wait().unwrap().is_some() {
            done2 = true;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child1.kill();
            let _ = child2.kill();
            panic!("concurrent opposite-order multi-blob batches deadlocked!");
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let out1 = child1.wait_with_output().unwrap();
    let out2 = child2.wait_with_output().unwrap();
    assert!(
        out1.status.success(),
        "batch 1 failed: {}",
        String::from_utf8_lossy(&out1.stderr)
    );
    assert!(
        out2.status.success(),
        "batch 2 failed: {}",
        String::from_utf8_lossy(&out2.stderr)
    );
}

#[test]
fn blob_revise_rejects_rclone_crypt_remote_env_override() {
    use std::os::unix::fs::PermissionsExt;

    let (env, dir, cache, _) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let real_rclone = find_real_rclone(&env);
    let id = id_of(env.json(&dir, &["add", "EnvOverride"]));

    let root = env.home.path().join("rclone-override");
    let backend_a = root.join("backend-a");
    let backend_b = root.join("backend-b");
    std::fs::create_dir_all(&backend_a).unwrap();
    std::fs::create_dir_all(&backend_b).unwrap();

    let obscure = |s: &str| {
        let out = isolated_cmd(env.home.path(), &real_rclone)
            .args(["obscure", s])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let conf = root.join("rclone.conf");
    std::fs::write(
        &conf,
        format!(
            "[backend-a]\ntype = local\n\n[backend-b]\ntype = local\n\n[tasks-crypt]\ntype = crypt\nremote = backend-a:{}\npassword = {}\npassword2 = {}\n",
            backend_a.display(),
            obscure("pass-a"),
            obscure("salt-a")
        ),
    )
    .unwrap();
    let quota_file = root.join("quota.json");
    std::fs::write(&quota_file, r#"{"free": 999999999}"#).unwrap();
    let wrapper = root.join("wrapper.sh");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"about\" ]; then cat '{}'; exit 0; fi\nexec '{}' --config '{}' \"$@\"\n",
            quota_file.display(),
            real_rclone,
            conf.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();

    write(
        &env.home.path().join(".config/tasks/config.toml"),
        format!(
            "[blob_stores.tasks-private]\ncache_dir = \"{}\"\nremote = \"tasks-crypt:\"\nquota_remote = \"backend-a\"\nreserve_bytes = 1000\n",
            cache.display()
        )
        .as_bytes(),
    );

    let payload = [0x88u8; 64];
    let want_sha = format!("{:x}", sha2::Sha256::digest(payload));
    let src = write(&dir.join("scratch/override.bin"), &payload);

    // Case 1: overridden backend-b is empty -> must refuse and write zero files to either backend.
    let out = env
        .cmd(&dir)
        .env("TASKS_RCLONE_BIN", &wrapper)
        .env(
            "RCLONE_CRYPT_REMOTE",
            format!("backend-b:{}", backend_b.display()),
        )
        .args(["attach", &id, src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "attach must refuse when RCLONE_CRYPT_REMOTE overrides crypt target; stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert_eq!(
        std::fs::read_dir(&backend_b).unwrap().count(),
        0,
        "zero files must be written to overridden backend-b"
    );
    assert_eq!(
        std::fs::read_dir(&backend_a).unwrap().count(),
        0,
        "zero files must be written to backend-a"
    );

    // Case 2: pre-seed a valid encrypted object for `payload` on overridden backend-b ->
    // attach must still validate binding BEFORE listing/reusing candidates and refuse!
    let mut seed = isolated_cmd(env.home.path(), &real_rclone)
        .env(
            "RCLONE_CRYPT_REMOTE",
            format!("backend-b:{}", backend_b.display()),
        )
        .args([
            "--config",
            conf.to_str().unwrap(),
            "rcat",
            &format!("tasks-crypt:{want_sha}.seeded-on-b"),
            "--size",
            "64",
            "--retries",
            "1",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        seed.stdin.take().unwrap().write_all(&payload).unwrap();
    }
    let seed_out = seed.wait_with_output().unwrap();
    assert!(
        seed_out.status.success(),
        "failed seeding backend-b: {}",
        String::from_utf8_lossy(&seed_out.stderr)
    );
    assert_eq!(std::fs::read_dir(&backend_b).unwrap().count(), 1);

    let out2 = env
        .cmd(&dir)
        .env("TASKS_RCLONE_BIN", &wrapper)
        .env(
            "RCLONE_CRYPT_REMOTE",
            format!("backend-b:{}", backend_b.display()),
        )
        .args(["attach", &id, src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        !out2.status.success(),
        "attach must refuse before reusing a valid object on overridden backend-b; stdout={}",
        String::from_utf8_lossy(&out2.stdout)
    );
    assert_eq!(
        std::fs::read_dir(&backend_a).unwrap().count(),
        0,
        "zero files must be written to backend-a"
    );
}

#[test]
fn blob_revise_migrate_empty_attachment_no_panic() {
    let (env, dir, _cache, fake_dir) =
        setup_blob_env(32, 1000, serde_json::json!([{ "free": 999_999_999 }]));
    let id = id_of(env.json(&dir, &["add", "EmptyMigrate"]));
    let empty_src = write(&dir.join("scratch/empty.bin"), b"");
    env.json(&dir, &["attach", &id, empty_src.to_str().unwrap()]);
    let pinned = git_head(&env, &dir);

    let migrated: serde_json::Value = serde_json::from_slice(
        &blob_cmd(&env, &dir, &fake_dir)
            .args(["blob", "migrate", &id, "empty.bin", "--at", &pinned])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    assert_eq!(migrated["bytes"], 0);
    assert_eq!(
        migrated["sha256"],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let exported = blob_cmd(&env, &dir, &fake_dir)
        .args(["export", &id, "empty.bin", "--output", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    assert!(exported.is_empty());
}
