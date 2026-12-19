//! End-to-end CLI tests for tag dictionaries, `tags`, and tag palettes.

use crate::cli_env::{strip_ansi, write_dictionary, write_project_color};
use crate::common;
use crate::common::{TestEnv, accept_feedback, err_detail, err_kind, git, grouped_projects, id_of};

#[test]
fn check_holds_feedback_tags_defined_on_feedback_records_in_an_accepting_project() {
    let mut env = TestEnv::new();
    let ai = env.init("ai");
    write_dictionary(&ai, "ai", &[("rules", "The instruction files.")]);
    common::configure_color(&ai);
    // A report synced from a host where its source is registered; here it is not.
    let args = [
        "add",
        "Report",
        "--tldr",
        "Report",
        "--status",
        "idea",
        "--tag",
        "feedback",
        "--tag",
        "friction",
        "--tag",
        "from:gone",
    ];
    env.json(&ai, &args);
    // Every project holds the feedback tags as defined on feedback records, with or without [feedback].
    let without_feedback = env.check(&ai);
    assert!(
        without_feedback["warnings"].as_array().unwrap().is_empty(),
        "{without_feedback}"
    );

    accept_feedback(&ai, "Agent instructions.");
    let clean = env.check(&ai);
    assert!(clean["warnings"].as_array().unwrap().is_empty(), "{clean}");

    // Any other tag on a feedback record is still held to the dictionary...
    env.json(
        &ai,
        &[
            "add",
            "Report two",
            "--tldr",
            "Report two",
            "--status",
            "idea",
            "--tag",
            "feedback",
            "--tag",
            "perf",
        ],
    );
    // Shared categories are known on any record. Origin exemptions still require feedback.
    env.json(
        &ai,
        &[
            "add", "Plain", "--tldr", "Plain", "--tag", "friction", "--tag", "from:ai",
        ],
    );
    let warnings = env.check(&ai)["warnings"].clone();
    let details: Vec<String> = warnings
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["detail"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(details.len(), 2, "{details:?}");
    for tag in ["\"perf\"", "\"from:ai\""] {
        assert!(
            details.iter().any(|d| d.contains(tag)),
            "{tag} in {details:?}"
        );
    }
}

#[test]
fn tags_carry_the_dictionary_meaning_and_check_holds_open_work_to_it() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    write_project_color(&sci, "sci", "#2f9fb1");
    let fam = env.init("fam");
    write_project_color(&fam, "fam", "#2f9fb1");
    env.json(
        &sci,
        &[
            "add", "A", "--tldr", "A", "--tag", "testing", "--tag", "perf", "--tag", "question",
        ],
    );
    env.json(&fam, &["add", "C", "--tldr", "C", "--tag", "testing"]);

    // With no local dictionary, the bundled meaning is still visible.
    let advisory = env.json(&sci, &["tags"]);
    assert!(advisory["tags"][0]["meaning"].is_null());
    assert_eq!(
        advisory["tags"][1]["meaning"],
        "An open question to investigate or answer."
    );
    assert!(env.check(&sci)["warnings"].as_array().unwrap().is_empty());

    write_dictionary(&sci, "sci", &[("testing", "Tests, gates, and CI.")]);
    common::configure_color(&sci);
    let local = env.json(&sci, &["tags"]);
    let row = |name: &str| {
        local["tags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["tag"] == name)
            .unwrap()
            .clone()
    };
    assert_eq!(row("testing")["meaning"], "Tests, gates, and CI.");
    assert!(row("perf")["meaning"].is_null(), "perf has no entry");
    let text = env.pretty(&sci, &["tags"]);
    assert!(text.contains("testing  Tests, gates, and CI."), "{text}");

    // The open task carrying the undefined tag is a finding; a closed one is not.
    let warnings = env.check(&sci)["warnings"].clone();
    let warnings = warnings.as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["kind"], "undefined_tag");
    assert!(warnings[0]["detail"].as_str().unwrap().contains("\"perf\""));
    let id = warnings[0]["id"].as_str().unwrap().to_string();
    env.json(&sci, &["done", &id, "landed"]);
    assert!(env.check(&sci)["warnings"].as_array().unwrap().is_empty());

    // Once the science task closes, only the remaining contributor supplies a meaning.
    write_dictionary(&fam, "fam", &[("testing", "fam's reading.")]);
    let nowhere = tempfile::tempdir().unwrap();
    let wide = env.json(nowhere.path(), &["tags", "--all-projects"]);
    let testing = wide["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["tag"] == "testing")
        .unwrap();
    assert_eq!(
        testing["meaning"], "fam's reading.",
        "the closed task is outside the open usage scope"
    );

    // A malformed entry is a config error, not a silent skip.
    std::fs::write(
        sci.join("tasks/.config.toml"),
        "prefix = \"sci\"\n\n[tags]\nx = \"\"\n",
    )
    .unwrap();
    let out = env.cmd(&sci).args(["tags"]).output().unwrap();
    assert_eq!(err_kind(&out), "config");
}

#[test]
fn tag_dictionary_distinguishes_advisory_and_empty_local_table_offline() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    common::configure_color(&dir);
    std::fs::remove_file(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    let id = id_of(env.json(
        &dir,
        &[
            "add",
            "Plan",
            "--tldr",
            "Plan",
            "--tag",
            "question",
            "--tag",
            "quarantine",
        ],
    ));
    assert!(env.check(&dir)["warnings"].as_array().unwrap().is_empty());

    let config = dir.join("tasks/.config.toml");
    let original = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{original}\n[tags]\n")).unwrap();
    let result = env.check(&dir);
    let warnings = result["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{result}");
    assert_eq!(warnings[0]["kind"], "undefined_tag");
    assert_eq!(warnings[0]["id"], id);
    assert!(
        warnings[0]["detail"]
            .as_str()
            .unwrap()
            .contains("quarantine")
    );

    env.json(&dir, &["done", &id]);
    assert!(env.check(&dir)["warnings"].as_array().unwrap().is_empty());
}

#[test]
fn tag_dictionary_rejects_invalid_project_entries_at_the_source() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let config = dir.join("tasks/.config.toml");
    for (entries, fragments) in [
        (
            "example = { meaning = 'Local.', color = '#111' }",
            ["example", "color"],
        ),
        ("example = { color = '#112233' }", ["example", "meaning"]),
        (
            "example = { meaning = 'Local.', extra = 1 }",
            ["example", "extra"],
        ),
        ("example = { meaning = 1 }", ["example", "meaning"]),
        (
            "example = { meaning = 'Local.', color = true }",
            ["example", "color"],
        ),
        ("example = 42", ["example", "string"]),
        ("example = 'a'\nexample = 'b'", ["example", "duplicate"]),
        (r#"example = "first\nsecond""#, ["example", "meaning"]),
        (r#""first\nsecond" = "a""#, ["second", "single line"]),
    ] {
        std::fs::write(&config, format!("prefix = 'sci'\n[tags]\n{entries}\n")).unwrap();
        let out = env.cmd(&dir).args(["tags"]).output().unwrap();
        assert_eq!(err_kind(&out), "config", "{entries}");
        let detail = err_detail(&out);
        for fragment in [".config.toml", fragments[0], fragments[1]] {
            assert!(detail.contains(fragment), "{entries}: {detail}");
        }
    }
}

#[test]
fn tag_dictionary_keeps_spellings_literal_on_list_and_ready() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    write_dictionary(&dir, "sci", &[("ask", "Use question for new tasks.")]);
    let add = |title: &str, tags: &[&str]| {
        let mut args = vec!["add", title, "--process", "direct"];
        for tag in tags {
            args.extend(["--tag", tag]);
        }
        id_of(env.json(&dir, &args))
    };
    let old = add("Older spelling", &["ask"]);
    let new = add("Current spelling", &["question"]);
    let both = add("Both spellings", &["ask", "question"]);
    for command in ["list", "ready"] {
        for (filters, mut wanted) in [
            (vec!["--tag", "ask"], vec![old.as_str(), both.as_str()]),
            (vec!["--tag", "question"], vec![new.as_str(), both.as_str()]),
            (
                vec!["--tag", "ask", "--tag", "question"],
                vec![both.as_str()],
            ),
        ] {
            let mut args = vec![command];
            args.extend(filters);
            let result = env.json(&dir, &args);
            let mut ids: Vec<_> = result["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap())
                .collect();
            ids.sort_unstable();
            wanted.sort_unstable();
            assert_eq!(ids, wanted, "{command}");
        }
    }
}

#[test]
fn tag_definitions_lists_unused_shared_entries_without_a_registry() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    std::fs::remove_file(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    let out = env
        .cmd(&dir)
        .args(["--color", "always", "tags", "--definitions", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!out.stdout.contains(&0x1b));
    let result: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["checked", "definitions", "warnings"]
    );
    assert_eq!(result["checked"], false);
    assert_eq!(result["warnings"], serde_json::json!([]));
    let rows = result["definitions"].as_array().unwrap();
    let tags: Vec<_> = rows
        .iter()
        .map(|row| row["tag"].as_str().unwrap())
        .collect();
    assert_eq!(
        tags,
        [
            "cross-project",
            "decayed",
            "docs",
            "feedback",
            "friction",
            "gap",
            "idea",
            "keep",
            "merge-hold",
            "needs-curation",
            "positive",
            "question",
            "quick-add"
        ]
    );
    let question = rows.iter().find(|row| row["tag"] == "question").unwrap();
    assert_eq!(
        question,
        &serde_json::json!({
            "tag": "question", "meaning": "An open question to investigate or answer.",
            "origin": "shared", "color": "#ffe08c",
        })
    );
    let text = env.pretty(&dir, &["tags", "--definitions"]);
    assert!(
        text.contains("advisory") && text.contains("question"),
        "{text}"
    );
    assert_eq!(env.json(&dir, &["tags"])["tags"], serde_json::json!([]));
}

#[test]
fn tag_definitions_reads_detached_records_and_normalizes_colors() {
    let env = TestEnv::new();
    let root = tempfile::tempdir().unwrap();
    let code = root.path().join("code");
    let records = root.path().join("records");
    std::fs::create_dir(&code).unwrap();
    std::fs::create_dir(&records).unwrap();
    git(&code, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &code);
    git(&records, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &records);
    env.json(
        &code,
        &[
            "init",
            "--prefix",
            "det",
            "--records",
            records.to_str().unwrap(),
        ],
    );
    let config = records.join("det/tasks/.config.toml");
    let existing = std::fs::read_to_string(&config).unwrap();
    let tags = "\n[tags]\nquestion = { meaning = 'Local investigation.', color = '#Ab12Cd' }\nlocal = 'Local work.'\n";
    std::fs::write(config, format!("{existing}{tags}")).unwrap();

    let args = ["tags", "--definitions", "--project", "det"];
    let result = env.json(root.path(), &args);
    assert_eq!(result["checked"], true);
    let rows = result["definitions"].as_array().unwrap();
    let row = |tag| rows.iter().find(|row| row["tag"] == tag).unwrap();
    assert_eq!(
        row("question"),
        &serde_json::json!({
            "tag": "question", "meaning": "Local investigation.", "origin": "project", "color": "#ab12cd",
        })
    );
    assert_eq!(
        row("local"),
        &serde_json::json!({
            "tag": "local", "meaning": "Local work.", "origin": "project", "color": null,
        })
    );
    let text = env.pretty(root.path(), &args);
    assert!(
        text.contains("checked") && text.contains("Local investigation."),
        "{text}"
    );
}

#[test]
fn tag_definitions_rejects_usage_flags_before_reading_the_scope() {
    let env = TestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    for conflicts in [
        &["--all-projects"][..],
        &["--group", "team"],
        &["--status", "todo"],
    ] {
        let mut args = vec!["tags", "--definitions"];
        args.extend(conflicts);
        let out = env.cmd(dir.path()).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{conflicts:?}");
        let detail = String::from_utf8(out.stderr).unwrap();
        assert!(
            detail.contains("--definitions") && detail.contains(conflicts[0]),
            "{detail}"
        );
        assert!(!detail.contains("unexpected"), "{detail}");
    }
}

#[test]
fn tags_counts_per_project_and_filters_by_status() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "A", "--tag", "testing", "--tag", "perf"]);
    // A repeated tag counts the task once.
    env.json(&sci, &["add", "B", "--tag", "testing", "--tag", "testing"]);
    env.json(&fam, &["add", "C", "--tag", "testing"]);
    let old = id_of(env.json(&fam, &["add", "D", "--tag", "legacy"]));
    env.json(&fam, &["done", &old]);

    let local = env.json(&sci, &["tags"]);
    assert_eq!(
        local["tags"],
        serde_json::json!([
            { "tag": "testing", "meaning": null, "count": 2, "projects": { "sci": 2 } },
            { "tag": "perf", "meaning": null, "count": 1, "projects": { "sci": 1 } }
        ])
    );

    let nowhere = tempfile::tempdir().unwrap();
    let wide = env.json(nowhere.path(), &["tags", "--all-projects"]);
    assert_eq!(wide["tags"][0]["tag"], "testing");
    assert_eq!(wide["tags"][0]["count"], 3);
    assert_eq!(
        wide["tags"][0]["projects"],
        serde_json::json!({ "fam": 1, "sci": 2 })
    );
    assert_eq!(
        wide["tags"].as_array().unwrap().len(),
        2,
        "legacy is on a done task"
    );

    let closed = env.json(
        nowhere.path(),
        &["tags", "--all-projects", "--status", "done"],
    );
    assert_eq!(
        closed["tags"],
        serde_json::json!([{ "tag": "legacy", "meaning": null, "count": 1, "projects": { "fam": 1 } }])
    );

    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "tags", "--all-projects"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("testing") && text.contains("fam 1, sci 2"),
        "{text}"
    );
}

#[test]
fn tag_usage_conflicts_consider_only_selected_contributors() {
    let mut env = TestEnv::new();
    let (sci, fam, ops) = grouped_projects(&mut env);
    std::fs::write(
        sci.join("tasks/.config.toml"),
        r##"
prefix = "sci"
[tags]
agree = "Shared interpretation."
split = "Science meaning."
mixed = "Defined in science."
styled = { meaning = "Style differs.", color = "#abcdef" }
one = "Only live use."
"##,
    )
    .unwrap();
    std::fs::write(
        fam.join("tasks/.config.toml"),
        r##"
prefix = "fam"
[tags]
agree = "Shared interpretation."
split = "Familiar meaning."
styled = { meaning = "Style differs.", color = "#123456" }
one = "Closed use."
"##,
    )
    .unwrap();
    write_dictionary(
        &ops,
        "ops",
        &[("one", "Unused definition."), ("agree", "Unused too.")],
    );

    env.json(
        &sci,
        &[
            "add", "First", "--tag", "agree", "--tag", "split", "--tag", "split", "--tag", "mixed",
            "--tag", "missing", "--tag", "styled", "--tag", "one",
        ],
    );
    env.json(
        &fam,
        &[
            "add", "Second", "--tag", "agree", "--tag", "split", "--tag", "mixed", "--tag",
            "missing", "--tag", "styled",
        ],
    );
    let closed = id_of(env.json(&fam, &["add", "Historical", "--tag", "one"]));
    env.json(&fam, &["done", &closed]);
    let work = tempfile::tempdir().unwrap();
    let args = ["tags", "--all-projects"];
    let scan = || env.cmd(work.path()).args(args).output().unwrap();
    let before = scan();
    assert!(before.status.success());
    let value: serde_json::Value = serde_json::from_slice(&before.stdout).unwrap();
    let row = |tag| {
        value["tags"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["tag"] == tag)
            .unwrap()
    };
    assert_eq!(row("agree")["meaning"], "Shared interpretation.");
    assert_eq!(row("styled")["meaning"], "Style differs.");
    assert_eq!(row("missing")["meaning"], serde_json::Value::Null);
    assert_eq!(row("mixed")["meaning"], serde_json::Value::Null);
    assert_eq!(row("one")["meaning"], "Only live use.");
    assert_eq!(
        row("split"),
        &serde_json::json!({
            "tag": "split", "meaning": null, "count": 2, "projects": {"fam": 1, "sci": 1}
        })
    );

    let warnings = value["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    let mixed = warnings[0].as_str().unwrap();
    for expected in ["mixed", "unknown", "fam", "Defined in science.", "sci"] {
        assert!(mixed.contains(expected), "{mixed}");
    }
    let split = warnings[1].as_str().unwrap();
    for expected in [
        "split",
        "Familiar meaning.",
        "fam",
        "Science meaning.",
        "sci",
    ] {
        assert!(split.contains(expected), "{split}");
    }

    let colored = env
        .cmd(work.path())
        .args(["--pretty", "--color", "always"])
        .args(args)
        .output()
        .unwrap();
    assert!(colored.status.success());
    let colored = String::from_utf8(colored.stdout).unwrap();
    for tag in ["split", "mixed", "styled"] {
        assert!(
            colored.contains(&format!("\x1b[2m{tag}\x1b[0m")),
            "{tag} must use Chrome: {colored:?}"
        );
    }

    let registry = env.home.path().join(".config/tasks/projects.toml");
    let registry_text = std::fs::read_to_string(&registry).unwrap();
    let mut sections: Vec<_> = registry_text.split("\n\n").map(str::to_owned).collect();
    let projects = sections
        .iter_mut()
        .find(|section| section.starts_with("[projects]\n"))
        .unwrap();
    let entries = projects
        .strip_prefix("[projects]\n")
        .unwrap()
        .lines()
        .rev()
        .collect::<Vec<_>>()
        .join("\n");
    *projects = format!("[projects]\n{entries}");
    std::fs::write(&registry, sections.join("\n\n")).unwrap();
    let after = scan();
    assert!(after.status.success());
    assert_eq!(before.stdout, after.stdout);
    assert_eq!(before.stderr, after.stderr);

    let group = env.json(work.path(), &["tags", "--group", "vf"]);
    assert_eq!(group, value);
    let historical = env.json(work.path(), &["tags", "--group", "vf", "--status", "done"]);
    assert_eq!(historical["warnings"], serde_json::json!([]));
    assert_eq!(
        historical["tags"],
        serde_json::json!([
            {"tag": "one", "meaning": "Closed use.", "count": 1, "projects": {"fam": 1}}
        ])
    );
}

#[test]
fn tag_palette_paints_the_same_labels_in_all_four_views() {
    let mut env = TestEnv::new();
    let hq = env.init("hq");
    let sci = env.init("sci");
    write_project_color(&hq, "hq", "#a77b50");
    write_project_color(&sci, "sci", "#2f9fb1");
    let config = hq.join("tasks/.config.toml");
    let old = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        config,
        format!("{old}\n[tags]\nfeedback = {{ meaning = 'Local feedback.', color = '#D59CCB' }}\n"),
    )
    .unwrap();
    let first = id_of(env.json(
        &hq,
        &[
            "add",
            "Review notes",
            "--process",
            "direct",
            "--tag",
            "feedback",
            "--tag",
            "gap",
            "--tag",
            "from:sci",
            "--tag",
            "hooks",
        ],
    ));
    env.json(
        &hq,
        &[
            "add",
            "Session report",
            "--process",
            "direct",
            "--tag",
            "feedback",
            "--tag",
            "gap",
            "--tag",
            "from:hq",
            "--tag",
            "session-logs",
        ],
    );
    let origin = env.json(&sci, &["where"]);
    let id_color = origin["project"]["id_color"].as_str().unwrap();
    let rgb = [1, 3, 5].map(|i| u8::from_str_radix(&id_color[i..i + 2], 16).unwrap());
    let origin_span = format!("\x1b[38;2;{};{};{}mfrom:sci\x1b[0m", rgb[0], rgb[1], rgb[2]);

    for args in [
        &["list"][..],
        &["show", first.as_str()],
        &["prime"],
        &["tags"],
    ] {
        for palette in [
            common::TEST_PALETTE,
            "fg=#13140d bg=#e5e3d7 cyan=#087a8e magenta=#84387e",
        ] {
            let render = |mode| {
                let out = env
                    .cmd(&hq)
                    .env("COLUMNS", "78")
                    .env("TASKS_PALETTE", palette)
                    .args(["--pretty", "--color", mode])
                    .args(args)
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                String::from_utf8(out.stdout).unwrap()
            };
            let colored = render("always");
            for span in [
                "\x1b[38;2;213;156;203mfeedback\x1b[0m",
                "\x1b[38;2;248;188;103mgap\x1b[0m",
                &origin_span,
                if args[0] == "show" {
                    "\x1b[2m, hooks\x1b[0m"
                } else {
                    "\x1b[2mhooks\x1b[0m"
                },
            ] {
                assert!(
                    colored.contains(span),
                    "{args:?}: missing {span:?} in {colored:?}"
                );
            }
            assert_eq!(strip_ansi(&colored), render("never"), "{args:?}");
        }
    }
    let data = env.json(&hq, &["--color", "always", "tags"]);
    let row = data["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["tag"] == "feedback")
        .unwrap();
    assert_eq!(
        row,
        &serde_json::json!({
            "tag": "feedback", "meaning": "Local feedback.", "count": 2, "projects": {"hq":2}
        })
    );
}

#[test]
fn tag_palette_conflicts_keep_known_origins_in_chrome() {
    let mut env = TestEnv::new();
    let hq = env.init("hq");
    let fam = env.init("fam");
    let sci = env.init("sci");
    write_project_color(&sci, "sci", "#2f9fb1");
    for (project, prefix, settings) in [
        (
            &hq,
            "hq",
            "{ meaning = 'Source science.', color = '#d59ccb' }",
        ),
        (&fam, "fam", "'Source science.'"),
    ] {
        std::fs::write(
            project.join("tasks/.config.toml"),
            format!("prefix = '{prefix}'\n[tags]\n'from:sci' = {settings}\n"),
        )
        .unwrap();
        env.json(
            project,
            &["add", "Report", "--tag", "from:sci", "--tag", "from:gone"],
        );
    }
    let source = env.json(&sci, &["where"]);
    let color = source["project"]["id_color"].as_str().unwrap();
    let rgb = [1, 3, 5].map(|at| u8::from_str_radix(&color[at..at + 2], 16).unwrap());
    let origin = format!("\x1b[38;2;{};{};{}mfrom:sci\x1b[0m", rgb[0], rgb[1], rgb[2]);
    let local = env
        .cmd(&fam)
        .args(["--pretty", "--color", "always", "tags"])
        .output()
        .unwrap();
    assert!(local.status.success());
    let local = String::from_utf8(local.stdout).unwrap();
    assert!(
        local.contains(&origin),
        "local origin should use its ID color: {local:?}"
    );
    let out = env
        .cmd(&hq)
        .args(["--pretty", "--color", "always", "tags", "--all-projects"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    for tag in ["from:sci", "from:gone"] {
        assert!(text.contains(&format!("\x1b[2m{tag}\x1b[0m")), "{text}");
    }
    let data = env.json(&hq, &["tags", "--all-projects"]);
    assert_eq!(data["warnings"], serde_json::json!([]));
    let known = data["tags"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["tag"] == "from:sci")
        .unwrap();
    assert_eq!(known["meaning"], "Source science.");
}

#[test]
fn tag_palette_warns_and_uses_chrome_for_a_broken_origin() {
    let mut env = TestEnv::new();
    let hq = env.init("hq");
    let sci = env.init("sci");
    common::configure_color(&hq);
    let id = id_of(env.json(
        &hq,
        &[
            "add",
            "Review science",
            "--process",
            "direct",
            "--tag",
            "from:sci",
        ],
    ));
    std::fs::write(
        sci.join("tasks/.config.toml"),
        "prefix = 'sci'\n[tags]\nbroken = { meaning = 42 }\n",
    )
    .unwrap();

    for args in [&["list"][..], &["show", id.as_str()], &["prime"], &["tags"]] {
        let run = |color| {
            env.cmd(&hq)
                .args(["--pretty", "--color", color])
                .args(args)
                .output()
                .unwrap()
        };
        let colored = run("always");
        let warning = String::from_utf8_lossy(&colored.stderr);
        assert!(colored.status.success(), "{args:?}: {warning}");
        assert!(
            warning.contains("project sci") && warning.contains("its color is not shown"),
            "{warning}"
        );
        assert!(
            warning.contains("broken") && warning.contains("meaning"),
            "{warning}"
        );
        let colored = String::from_utf8(colored.stdout).unwrap();
        assert!(
            colored.contains("\x1b[2mfrom:sci\x1b[0m"),
            "{args:?}: {colored}"
        );
        let plain = run("never");
        assert!(plain.status.success());
        assert_eq!(
            strip_ansi(&colored),
            String::from_utf8(plain.stdout).unwrap()
        );
    }
    assert_eq!(env.fail(&sci, &["tags", "--definitions"]), "config");
}
