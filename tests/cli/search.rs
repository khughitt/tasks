//! End-to-end CLI tests for `search` matching, ranking, filters, and project scopes.

use crate::cli_env::{
    SCI_HOT_TITLE, SCI_ID, has_ansi, search_ids, strip_ansi, two_roots, write_project_color,
};
use crate::common;
use crate::common::{TestEnv, as_agent, error_of, grouped_projects, id_of, warnings_of};

#[test]
fn search_usage_error_keeps_clap_tips_on_the_problem_line() {
    let env = TestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    let out = env
        .cmd(dir.path())
        .args(["search", "--context"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());

    let stderr = String::from_utf8(out.stderr).unwrap();
    let lines: Vec<_> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    assert!(
        lines[0].contains("unexpected argument '--context'"),
        "{stderr}"
    );
    assert!(
        lines[0].contains("tip: a similar argument exists: '--complexity'"),
        "{stderr}"
    );
    assert!(lines[0].contains("use '-- --context'"), "{stderr}");
    assert!(lines[1].starts_with("Usage: tasks search "), "{stderr}");
}

#[test]
fn search_matches_title_or_body_literally_and_never_notes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let title = id_of(env.json(&sci, &["add", "Cache the Parser", "-p", "2"]));
    let body = id_of(env.json(
        &sci,
        &[
            "add",
            "Plain",
            "-p",
            "2",
            "-b",
            "warm the parser cache (v2.1) first",
        ],
    ));
    let noted = id_of(env.json(
        &sci,
        &[
            "add",
            "Other",
            "-p",
            "2",
            "--tag",
            "parserish",
            "--source",
            "parser-src",
        ],
    ));
    env.json(&sci, &["note", &noted, "the parser broke"]);

    let v = env.json(&sci, &["search", "PARSER"]);
    let mut expected = vec![title.clone(), body.clone()];
    expected.sort();
    assert_eq!(search_ids(&v), expected, "{v}");
    assert!(v["warnings"].as_array().unwrap().is_empty(), "{v}");
    // A quoted phrase is one literal substring; punctuation is not a pattern.
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "cache (v2.1)"])),
        vec![body.clone()]
    );
    assert!(search_ids(&env.json(&sci, &["search", "cache (v2.)"])).is_empty());
    assert!(search_ids(&env.json(&sci, &["search", "parser cache first"])).is_empty());
    assert!(search_ids(&env.json(&sci, &["search", "broke"])).is_empty());
    // Frontmatter values are not text: the id, tags, and source never match.
    for query in [noted.as_str(), "parserish", "parser-src"] {
        assert!(
            search_ids(&env.json(&sci, &["search", query])).is_empty(),
            "{query}"
        );
    }

    // Refused before any project is read: outside every project it is still validation.
    let nowhere = tempfile::tempdir().unwrap();
    for (dir, query) in [
        (sci.as_path(), ""),
        (sci.as_path(), "  "),
        (nowhere.path(), ""),
    ] {
        let error = error_of(&env, dir, &["search", query]);
        assert_eq!(error["error"]["kind"], "validation", "{error}");
    }
    env.usage(&sci, &["search"]);
}

#[test]
fn search_word_requires_boundaries_around_the_literal_phrase() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let tab = id_of(env.json(&dir, &["add", "Tab", "-b", "x!!!"]));
    let completion = id_of(env.json(
        &dir,
        &["add", "Completion", "-b", "Open a new TAB-completion."],
    ));
    let stable = id_of(env.json(&dir, &["add", "stable"]));
    let table = id_of(env.json(&dir, &["add", "table"]));
    let embedded = id_of(env.json(
        &dir,
        &[
            "add",
            "Embedded",
            "-b",
            "tab_2 2tab étab tabé, renew tab_2, new tables",
        ],
    ));

    let mut words = vec![tab.clone(), completion.clone()];
    words.sort();
    assert_eq!(
        search_ids(&env.json(&dir, &["search", "--word", "tab"])),
        words
    );

    let mut substrings = vec![tab.clone(), completion.clone(), stable, table, embedded];
    substrings.sort();
    assert_eq!(search_ids(&env.json(&dir, &["search", "tab"])), substrings);
    assert_eq!(
        search_ids(&env.json(&dir, &["search", "--word", "new tab"])),
        vec![completion]
    );
    assert_eq!(
        search_ids(&env.json(&dir, &["search", "--word", "!!"])),
        vec![tab]
    );
}

#[test]
fn search_takes_list_filters_pools_and_order() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let p1 = id_of(env.json(&sci, &["add", "Alpha widget", "-p", "1", "--tag", "x"]));
    let p2 = id_of(env.json(&sci, &["add", "Beta widget", "-p", "2", "--size", "s"]));
    let p3 = id_of(env.json(&sci, &["add", "Gamma widget", "-p", "3", "--tag", "x"]));
    let closed = id_of(env.json(&sci, &["add", "Done widget", "-p", "2"]));
    env.json(&sci, &["done", &closed, "finished"]);
    env.json(&sci, &["add", "Unrelated", "-p", "1", "--tag", "x"]);

    // Every match is open and listed, so search and list agree row for row.
    let searched = env.json(
        &sci,
        &["search", "widget", "--sort", "created", "--reverse"],
    );
    let listed = env.json(&sci, &["list", "--sort", "created", "--reverse"]);
    let without_unrelated: Vec<_> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["title"] != "Unrelated")
        .cloned()
        .collect();
    assert_eq!(searched["tasks"].as_array().unwrap(), &without_unrelated);
    assert_eq!(searched["date"], listed["date"]);

    // Repeats of one filter widen; different filters narrow.
    let mut both = vec![p1.clone(), p2.clone()];
    both.sort();
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "widget", "-p", "1", "-p", "2"])),
        both
    );
    assert_eq!(
        search_ids(&env.json(
            &sci,
            &["search", "widget", "-p", "1", "-p", "3", "--tag", "x"]
        )),
        {
            let mut v = vec![p1.clone(), p3.clone()];
            v.sort();
            v
        }
    );
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "widget", "--size", "s"])),
        vec![p2.clone()]
    );
    // The default pool is open work; --status replaces it.
    assert!(search_ids(&env.json(&sci, &["search", "done widget"])).is_empty());
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "widget", "--status", "done"])),
        vec![closed.clone()]
    );
    // Mode conflicts are list's.
    env.usage(&sci, &["search", "widget", "--parked", "--sort", "updated"]);
    env.usage(&sci, &["search", "widget", "--deferred", "--periodic"]);

    let table = env.pretty(&sci, &["search", "beta"]);
    assert!(
        table.contains("Beta widget") && !table.contains("Alpha"),
        "{table}"
    );
}

#[test]
fn search_periodic_and_deferred_use_their_list_pools() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let sweep = id_of(env.json(
        &sci,
        &["add", "Sweep the logs", "-p", "2", "--every", "30d"],
    ));
    env.json(&sci, &["done", &sweep, "swept"]);
    env.json(&sci, &["add", "Read the logs", "-p", "2"]);
    let later = id_of(env.json(
        &sci,
        &[
            "add",
            "Rotate logs",
            "-p",
            "2",
            "--status",
            "idea",
            "--defer",
            "30d",
        ],
    ));
    let other = id_of(env.json(&sci, &["add", "Water plants", "-p", "2", "--every", "7d"]));
    env.json(&sci, &["done", &other, "watered"]);
    env.json(
        &sci,
        &[
            "add",
            "Repot plants",
            "-p",
            "2",
            "--status",
            "idea",
            "--defer",
            "30d",
        ],
    );
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "logs", "--periodic"])),
        [sweep]
    );
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "logs", "--deferred"])),
        [later]
    );
}

#[test]
fn search_reads_every_project_and_keeps_unreachable_warnings() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let gone = env.init("old");
    let here = id_of(env.json(&sci, &["add", "Shared phrase here", "-p", "2"]));
    let there = id_of(env.json(&fam, &["add", "There", "-p", "2", "-b", "a shared phrase"]));
    env.json(&fam, &["add", "Nothing to see", "-p", "2"]);
    std::fs::remove_dir_all(&gone).unwrap();

    assert_eq!(
        search_ids(&env.json(&sci, &["search", "shared phrase"])),
        vec![here.clone()]
    );
    assert_eq!(
        search_ids(&env.json(&sci, &["search", "shared phrase", "--project", "fam"])),
        vec![there.clone()]
    );
    let wide = env.json(&sci, &["search", "shared phrase", "--all-projects"]);
    let mut both = vec![here, there];
    both.sort();
    assert_eq!(search_ids(&wide), both);
    assert!(
        warnings_of(&wide)
            .iter()
            .any(|w| w.starts_with("project old at ") && w.ends_with(" is unreachable")),
        "{wide}"
    );
    let none = env.json(&sci, &["search", "no such words", "--all-projects"]);
    assert!(none["tasks"].as_array().unwrap().is_empty());
    assert!(
        warnings_of(&none).iter().any(|w| w.contains("unreachable")),
        "{none}"
    );
}

#[test]
fn search_projects_limits_results_and_warnings_to_the_named_projects() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let old = env.init("old");
    let here = id_of(env.json(&sci, &["add", "Shared phrase here", "-p", "1"]));
    let there = id_of(env.json(&fam, &["add", "Shared phrase there", "-p", "2"]));
    env.json(&old, &["add", "Shared phrase outside", "-p", "0"]);
    let outside = env.home.path();
    let selected = ["search", "shared phrase", "--projects", "fam,sci,sci"];
    assert_eq!(
        search_ids(&env.json(outside, &selected)),
        [there, here.clone()]
    );

    std::fs::remove_dir_all(old).unwrap();
    assert!(warnings_of(&env.json(outside, &selected)).is_empty());
    let partial = env.json(outside, &["search", "shared phrase", "--projects=sci,old"]);
    assert_eq!(search_ids(&partial), [here]);
    assert!(
        warnings_of(&partial)
            .iter()
            .any(|w| w.contains("project old") && w.contains("unreachable"))
    );
}

#[test]
fn search_projects_rejects_unknown_prefixes_and_conflicting_scopes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let missing = error_of(&env, &sci, &["search", "phrase", "--projects", "sci,typo"]);
    assert_eq!(missing["error"]["kind"], "config");
    assert!(
        missing["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("typo")
    );
    assert_eq!(
        env.fail(&sci, &["search", "phrase", "--projects", "sci,"]),
        "validation"
    );
    for conflict in [
        &["--all-projects"][..],
        &["--project", "sci"],
        &["--group", "team"],
    ] {
        let mut args = vec!["search", "phrase", "--projects", "sci"];
        args.extend_from_slice(conflict);
        assert!(env.usage(&sci, &args).contains("--projects"));
    }
}

#[test]
fn search_parked_matches_the_copy_the_row_shows() {
    let mut env = TestEnv::new();
    let (main, wt) = two_roots(&mut env);
    // A task that exists only in the other checkout is read, and matched, from there.
    let away = id_of(env.json(&wt, &["add", "Away", "-p", "2", "-b", "recorded body text"]));
    as_agent(&env, &wt, "agent-a")
        .args(["park", &away, "pick it up"])
        .assert()
        .success();
    let v = env.json(&main, &["search", "--parked", "recorded body"]);
    assert_eq!(search_ids(&v), vec![away.clone()], "{v}");
    // The parked container and rows, as list --parked gives them.
    assert_eq!(v["tasks"][0]["park"]["next_step"], "pick it up", "{v}");
    assert_eq!(v["tasks"][0]["phase"], "implementing", "{v}");
    assert!(
        v["warnings"]
            .to_string()
            .contains("resume it from that checkout"),
        "{v}"
    );
    assert!(search_ids(&env.json(&main, &["search", "--parked", "absent"])).is_empty());

    // A copy in the scanned checkout wins: its body is the one searched.
    let file = format!("tasks/{away}.md");
    let text = std::fs::read_to_string(wt.join(&file)).unwrap();
    std::fs::write(
        main.join(&file),
        text.replace("recorded body text", "registered body text"),
    )
    .unwrap();
    assert_eq!(
        search_ids(&env.json(&main, &["search", "--parked", "registered body"])),
        vec![away.clone()]
    );
    assert!(search_ids(&env.json(&main, &["search", "--parked", "recorded body"])).is_empty());
    std::fs::remove_file(main.join(&file)).unwrap();

    // An unresolved park has no text to match, and its warning stays.
    std::fs::remove_dir_all(wt.join("tasks")).unwrap();
    let v = env.json(&main, &["search", "--parked", "away"]);
    assert!(v["tasks"].as_array().unwrap().is_empty(), "{v}");
    assert!(v["warnings"].to_string().contains("unavailable"), "{v}");
    assert_eq!(
        env.json(&main, &["list", "--parked"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn search_rows_carry_the_project_color() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Colored match", "-p", "2"]));
    write_project_color(&sci, "sci", "#123456");
    let out = env
        .cmd(&sci)
        .args([
            "--pretty",
            "--color",
            "always",
            "search",
            "colored",
            "--all-projects",
        ])
        .output()
        .unwrap();
    assert!(out.status.success());
    let colored = String::from_utf8(out.stdout).unwrap();
    assert!(colored.contains(SCI_HOT_TITLE), "{colored:?}");
    assert!(colored.contains(&format!("{SCI_ID}{id}")), "{colored:?}");
    assert!(strip_ansi(&colored).contains("Colored match"));
}

#[test]
fn search_ranked_rows_and_filtered_statistics() {
    let mut env = TestEnv::new();
    let dir = env.init("abc");
    let id = id_of(env.json(&dir, &["add", "Archive", "-p", "2", "--tag", "x"]));
    env.json(
        &dir,
        &["add", "Archive archive archive", "-p", "1", "--tag", "x"],
    );
    env.json(&dir, &["add", "Archive", "-p", "2", "--tag", "y"]);
    let args = [
        "search",
        "--ranked",
        "archive",
        "-p",
        "2",
        "--tag",
        "x",
        "--actions",
    ];
    let mut got = env.json(&dir, &args);
    assert_eq!(search_ids(&got), [id.as_str()]);
    let row = got["tasks"][0].as_object_mut().unwrap();
    assert_eq!(
        row.remove("matched_fields").unwrap(),
        serde_json::json!(["title"])
    );
    assert!((row.remove("score").unwrap().as_f64().unwrap() - 0.4027549014324932).abs() < 1e-12);
    assert!(row["actions"].is_array());
    assert_eq!(
        got,
        env.json(&dir, &["list", "-p", "2", "--tag", "x", "--actions"])
    );
    env.json(&dir, &["note", &id, "archive --all-projects"]);
    env.json(
        &dir,
        &[
            "edit", &id, "--tldr", "archive", "--body", "archive", "--tag", "archive",
        ],
    );
    let row = &env.json(&dir, &["search", "--ranked", "archive", "--tag", "archive"])["tasks"][0];
    assert_eq!(
        row["matched_fields"],
        serde_json::json!(["title", "tldr", "body", "notes", "tags"])
    );
    assert_eq!(
        search_ids(&env.json(&dir, &["search", "--ranked", "--", "--all-projects"])),
        [id.as_str()]
    );
    for query in ["the", "!", "zzzz"] {
        assert!(search_ids(&env.json(&dir, &["search", "--ranked", query])).is_empty());
    }
    env.json(&dir, &["done", &id, "complete"]);
    for field in ["completed", "closed"] {
        assert_eq!(
            search_ids(&env.json(
                &dir,
                &[
                    "search",
                    "--ranked",
                    "archive",
                    "--date-field",
                    field,
                    "--since",
                    "1d"
                ]
            )),
            [id.as_str()]
        );
    }
    assert_eq!(
        search_ids(&env.json(&dir, &["search", "--ranked", "archive", "--status", "done"])),
        [id]
    );
}

#[test]
fn search_ranked_global_limit_ties_and_routes() {
    let mut env = TestEnv::new();
    let (sci, fam, ops) = grouped_projects(&mut env);
    let mut ids = Vec::new();
    for i in 0..8 {
        ids.push(id_of(env.json(
            if i % 2 == 0 { &sci } else { &fam },
            &["add", "Orchid", "-p", if i % 2 == 0 { "0" } else { "3" }],
        )));
    }
    env.json(&ops, &["add", "Orchid"]);
    ids.sort();
    let all = env.json(
        &sci,
        &[
            "search",
            "--ranked",
            "orchid",
            "--projects",
            "fam,sci,fam",
            "--limit",
            "10",
        ],
    );
    let tasks = all["tasks"].as_array().unwrap();
    assert_eq!(
        tasks
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ids
    );
    for (extra, n) in [
        (vec![], 5),
        (vec!["-n", "0"], 0),
        (vec!["-n", "1"], 1),
        (vec!["-n", "7"], 7),
    ] {
        let mut args = vec!["search", "--ranked", "orchid", "--group", "vf"];
        args.extend(extra);
        assert_eq!(
            env.json(&sci, &args)["tasks"],
            serde_json::json!(&tasks[..n])
        );
    }
    let outside = env.home.path();
    assert_eq!(
        search_ids(&env.json(
            outside,
            &["search", "--ranked", "orchid", "--project", "fam"]
        )),
        ids[..4]
    );
    assert_eq!(
        search_ids(&env.json(
            outside,
            &["-C", sci.to_str().unwrap(), "search", "--ranked", "orchid"]
        )),
        ids[4..]
    );
    let literal = env.json(&sci, &["search", "orchid", "--all-projects"]);
    assert_eq!(search_ids(&literal).len(), 9);
    for v in [
        literal,
        env.json(&sci, &["search", "--word", "orchid"]),
        env.json(&sci, &["search", "--deferred", "orchid"]),
    ] {
        for row in v["tasks"].as_array().unwrap() {
            assert!(row.get("score").is_none() && row.get("matched_fields").is_none());
        }
    }
    assert!(search_ids(&env.json(&sci, &["search", " orchid "])).is_empty());
}

#[test]
fn search_ranked_conflicts_errors_and_completion() {
    let mut env = TestEnv::new();
    let dir = env.init("abc");
    assert_eq!(env.fail(&dir, &["search", "--ranked", "  "]), "validation");
    assert_eq!(
        env.fail(&dir, &["search", "--ranked", "foo", "--by-project"]),
        "requires_pretty"
    );
    for flags in [
        "--word",
        "--reverse",
        "--sort priority",
        "--sort updated",
        "--pending",
        "--parked",
        "--parked --waiting-on user",
        "--waiting-on agent",
        "--periodic",
        "--deferred",
        "-n -1",
    ] {
        let mut args = vec!["search", "--ranked", "query"];
        args.extend(flags.split_whitespace());
        env.usage(&dir, &args);
    }
    assert!(
        env.complete(&dir, "bash", 2, &["tasks", "search", "--rank"])
            .contains(&"--ranked".to_string())
    );
}

#[test]
fn search_ranked_dependency_warnings_follow_the_cut() {
    let mut env = TestEnv::new();
    let dir = env.init("abc");
    let gone = env.init("gone");
    for (title, dep) in [
        ("Quartz", "abc-111111"),
        ("Very long quartz description", "abc-222222"),
    ] {
        let id = id_of(env.json(&dir, &["add", title]));
        let path = dir.join(format!("tasks/{id}.md"));
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            path,
            raw.replace("depends: []", &format!("depends: [{dep}]")),
        )
        .unwrap();
    }
    std::fs::remove_dir_all(gone).unwrap();
    let one = env.json(&dir, &["search", "--ranked", "quartz", "-n", "1"]);
    assert_eq!(one["tasks"][0]["title"], "Quartz");
    let warnings = warnings_of(&one);
    assert_eq!(warnings.len(), 1, "{one}");
    assert!(warnings[0].contains("abc-111111"));
    for query in ["quartz", "the"] {
        let zero = env.json(
            &dir,
            &["search", "--ranked", query, "--all-projects", "-n", "0"],
        );
        let warnings = warnings_of(&zero);
        assert_eq!(warnings.len(), 1, "{zero}");
        assert!(warnings[0].contains("project gone"));
    }
    assert_eq!(
        warnings_of(&env.json(&dir, &["search", "quartz", "-n", "0"])).len(),
        2
    );
}

#[test]
fn search_ranked_verified_history_and_future_warnings() {
    let mut env = TestEnv::new();
    let root = env.init("ab");
    let id = id_of(env.json(&root, &["add", "Current"]));
    env.json(&root, &["note", &id, "quartz"]);
    let (first, bytes) = common::archive_inline(&root, &id, true);
    env.json(&root, &["note", &id, "jasper"]);
    let (second, _) = common::archive_inline(&root, &id, false);
    let record = root.join(format!("tasks/{id}.md"));
    let raw = std::fs::read_to_string(&record).unwrap();
    let archive = root.join(format!("tasks/files/{id}/{first}"));
    std::fs::write(
        root.join("tasks/ab-000009.md"),
        "---\nformat: 9\nid: ab-000009\ntitle: Future\n---\n",
    )
    .unwrap();
    for word in ["quartz", "jasper"] {
        let v = env.json(&root, &["search", "--ranked", word]);
        assert_eq!(
            v["tasks"][0]["matched_fields"],
            serde_json::json!(["notes"])
        );
        assert!(
            warnings_of(&v)
                .iter()
                .any(|w| w.contains("unsupported_record_version"))
        );
    }
    let failure = |reason: &str| {
        let e = error_of(&env, &root, &["search", "--ranked", "quartz"]);
        assert!(e.to_string().contains(reason), "{e}");
    };
    std::fs::remove_file(&archive).unwrap();
    failure(&first);
    std::fs::write(&archive, "bad").unwrap();
    failure("SHA-256 mismatch");
    std::fs::write(&archive, bytes).unwrap();
    std::fs::write(&record, raw.replacen(":2\"", ":9\"", 1)).unwrap();
    failure("note count mismatch");
    std::fs::write(&record, raw.replace(&second, "other.notes")).unwrap();
    failure("no live attached ledger entry");
}

#[test]
fn search_ranked_observes_resolved_parks_without_repair() {
    let mut env = TestEnv::new();
    let dir = env.init("ab");
    let id = id_of(env.json(&dir, &["add", "Quartz", "-p", "1"]));
    let hidden = id_of(env.json(&dir, &["add", "Quartz", "-p", "2"]));
    let both = [
        (&id, "6f76bdab-e417-4ae7-81ce-09fc70d6487a"),
        (&hidden, "6f76bdab-e417-4ae7-81ce-09fc70d6487b"),
    ];
    for (task, decision) in both {
        env.cmd(&dir)
            .env("TASKS_SESSION", "test:host-a")
            .args([
                "park",
                task,
                "Next step",
                "--waiting-on",
                "user",
                "--reason",
                "approval",
                "--decision",
                decision,
                "--decision-kind",
                "approval",
                "--decision-origin",
                "workflow",
                "--decision-text",
                "Approve spec?",
                "--artifact-path",
                "docs/specs/s.md",
                "--artifact-sha256",
                &"a".repeat(64),
            ])
            .assert()
            .success();
    }
    let store = env.claim_store("ab");
    let stale = std::fs::read(&store).unwrap();
    for (task, decision) in both {
        env.json(
            &dir,
            &[
                "decision", "answer", task, decision, "--accept", "Yes", "--by", "reviewer",
            ],
        );
    }
    std::fs::write(&store, &stale).unwrap();
    for actions in [false, true] {
        let mut args = vec!["search", "--ranked", "quartz", "-p", "1"];
        if actions {
            args.push("--actions");
        }
        let v = env.json(&dir, &args);
        assert_eq!(search_ids(&v), [id.as_str()]);
        let row = &v["tasks"][0];
        assert_eq!(row["park"]["waiting_on"], "agent", "{v}");
        assert_eq!(row["actions"].is_array(), actions);
        assert_eq!(std::fs::read(&store).unwrap(), stale);
    }
    env.json(&dir, &["search", "quartz"]);
    assert_ne!(std::fs::read(store).unwrap(), stale);
}

#[test]
fn search_ranked_pretty_wraps_each_hit_before_grouped_actions() {
    use unicode_width::UnicodeWidthStr;
    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let beta = env.init("longproj");
    let mut tied = Vec::new();
    for _ in 0..2 {
        tied.push(id_of(env.json(
            &alpha,
            &[
                "add",
                "Topaz in the reference implementation",
                "--tag",
                "sample",
            ],
        )));
    }
    tied.sort();
    let top = id_of(env.json(
        &beta,
        &[
            "add",
            "Topaz recovery and diagnostic procedures",
            "--tag",
            "topaz",
            "--tag",
            "longer-label",
            "--tldr",
            "topaz",
            "-b",
            "topaz",
            "--size",
            "xl",
            "--complexity",
            "high",
            "--process",
            "planned",
            "--parallel",
            "-p",
            "0",
        ],
    ));
    env.json(&beta, &["note", &top, "topaz"]);
    let omitted = id_of(env.json(&alpha, &["add", "Other"]));
    env.json(&alpha, &["note", &omitted, "topaz"]);
    let args = [
        "search",
        "--ranked",
        "topaz",
        "--all-projects",
        "-n",
        "3",
        "--actions",
    ];
    let json = env.json(&alpha, &args);
    let rows = json["tasks"].as_array().unwrap();
    assert_eq!(rows[0]["id"], top);
    assert_eq!(rows[1]["id"], tied[0]);
    assert_eq!(rows[2]["id"], tied[1]);
    for grouped in [false, true] {
        for headers in [false, true] {
            for width in [Some("80"), Some("160"), None] {
                let mut cmd = env.cmd(&alpha);
                cmd.env("TZ", "UTC");
                cmd.args([
                    "--pretty",
                    "--color",
                    "always",
                    if headers { "--headers" } else { "--no-headers" },
                ])
                .args(args);
                if grouped {
                    cmd.arg("--by-project");
                }
                if let Some(w) = width {
                    cmd.env("COLUMNS", w);
                } else {
                    cmd.env_remove("COLUMNS");
                }
                let output = cmd.output().unwrap();
                assert!(output.status.success(), "{output:?}");
                assert!(has_ansi(&output.stdout));
                let plain = strip_ansi(std::str::from_utf8(&output.stdout).unwrap());
                assert!(!plain.contains(&omitted));
                let order = if grouped { [1, 2, 0] } else { [0, 1, 2] };
                let mut rest = plain.as_str();
                for i in order {
                    let row = &rows[i];
                    let id = row["id"].as_str().unwrap();
                    let after = rest.split_once(id).unwrap().1;
                    let (block, next) = after
                        .split_once("matched_fields:")
                        .unwrap_or_else(|| panic!("{plain}"));
                    let score = format!("{:.3}", row["score"].as_f64().unwrap());
                    assert!(
                        block.contains("score:") && block.contains(&score),
                        "{plain}"
                    );
                    assert!(
                        block.contains(&row["updated"].as_str().unwrap()[..10]),
                        "{plain}"
                    );
                    let fields = if i == 0 {
                        "title, tldr, body, notes, tags"
                    } else {
                        "title"
                    };
                    assert!(next.trim_start().starts_with(fields), "{plain}");
                    rest = next;
                }
                for i in order {
                    rest = rest.split_once(rows[i]["id"].as_str().unwrap()).unwrap().1;
                }
                assert_eq!(plain.matches("matched_fields:").count(), 3);
                let headings = plain
                    .lines()
                    .filter(|l| l.contains("date") && l.contains("title"))
                    .collect::<Vec<_>>();
                assert_eq!(
                    headings.len(),
                    if !headers {
                        0
                    } else if grouped {
                        2
                    } else {
                        1
                    },
                    "{plain}"
                );
                if grouped && headers {
                    assert_eq!(headings[0], headings[1]);
                }
                for value in [
                    "Topaz",
                    "procedures",
                    "longer-label",
                    "P0",
                    "planned",
                    "high",
                    "xl",
                    "todo",
                    "||",
                ] {
                    assert!(plain.contains(value), "{value} in {plain}");
                }
                if width == Some("80") {
                    assert!(plain.lines().all(|line| line.width() <= 80), "{plain}");
                    assert!(plain.contains("details:"), "{plain}");
                    assert!(headings.iter().all(|line| !line.contains("status")));
                } else {
                    assert!(!plain.contains("details:"));
                    assert!(headings.iter().all(|line| line.contains("status")));
                }
            }
        }
    }
}
