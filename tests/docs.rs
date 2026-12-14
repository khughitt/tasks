mod common;
use common::{TestEnv, id_of, write_doc};
use serde_json::{Value, json};
use std::path::Path;

/// One project holding a document of every kind, plus files the listing must skip, and
/// three tasks linking them through `spec`, `plan` and a `--ref` entry.
fn fixture(env: &mut TestEnv) -> (std::path::PathBuf, String, String, String) {
    let dir = env.init("pa");
    write_doc(
        &dir,
        "docs/specs/2026-01-01-alpha-design.md",
        "# Alpha design\n\nThe Widget Contract lives here.\n",
    );
    write_doc(
        &dir,
        "docs/plans/2026-01-02-alpha.md",
        "# Alpha plan\n\n### Task 1: Build it\n\nwidget contract steps\n",
    );
    write_doc(
        &dir,
        "docs/notes/2026-01-03-alpha-brief.md",
        "# Alpha brief\n",
    );
    write_doc(
        &dir,
        "docs/notes/2026-01-04-alpha-handoff.md",
        "# Alpha handoff\n",
    );
    write_doc(&dir, "docs/notes/scratch.md", "no heading here\n");
    write_doc(&dir, "docs/notes/data.txt", "# not markdown\n");
    write_doc(&dir, "docs/reference.md", "# A reference document\n");
    let spec = id_of(env.json(
        &dir,
        &[
            "add",
            "specced",
            "--spec",
            "docs/specs/2026-01-01-alpha-design.md",
        ],
    ));
    let plan = id_of(env.json(
        &dir,
        &[
            "add",
            "planned",
            "--plan",
            "docs/plans/2026-01-02-alpha.md",
            "--step",
            "Task 1: Build it",
        ],
    ));
    let referenced = id_of(env.json(
        &dir,
        &[
            "add",
            "referenced",
            "--spec",
            "docs/specs/2026-01-01-alpha-design.md",
            "--ref",
            "brief (input): docs/notes/2026-01-03-alpha-brief.md",
        ],
    ));
    (dir, spec, plan, referenced)
}

fn paths(out: &Value) -> Vec<String> {
    out["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["path"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn typed_paths_are_bounded() {
    use std::os::unix::fs::symlink;
    let mut env = TestEnv::new();
    let dir = env.init("pa");
    let other = env.init("pb");
    let gene = "docs/entities/gene/ab-1-hgnc-123.md";
    let overlap = "docs/entities/dataset/geo-gse12/index.md";
    let mut expected = std::collections::BTreeMap::from([
        (gene.to_string(), "gene"),
        ("docs/entities/gene/index.md".into(), "guide"),
        ("docs/entities/dataset/geo-gse01/index.md".into(), "dataset"),
        (
            "docs/entities/dataset/geo-gse01/my-topic.md".into(),
            "dataset",
        ),
        (overlap.into(), "spec"),
    ]);
    for kind in [
        "brief", "handoff", "report", "review", "decision", "receipt", "ledger", "retro",
    ] {
        expected.insert(
            format!("docs/process/2024-02-29-{kind}-pa-123abc-one-2.md"),
            kind,
        );
    }
    for name in expected.keys() {
        write_doc(&dir, name, "# Local\n");
    }
    for path in [
        "docs/entities/gene/AB-hgnc-12.md",
        "docs/entities/gene/a--b-hgnc-1.md",
        "docs/entities/gene/a-hgnc-1/more.md",
        "docs/entities/gene/a-hgnc-.md",
        "docs/entities/dataset/index.md",
        "docs/entities/dataset/geo-gse/index.md",
        "docs/entities/dataset/geo-gse01/one_two.md",
        "docs/entities/dataset/geo-gse01/more/index.md",
        "docs/entities/dataset/other/index.md",
        "docs/entities/other/index.md",
        "docs/process/2026-02-29-report-pa-123abc-no.md",
        "docs/process/2026-01-2-report-pa-123abc-no.md",
        "docs/process/2026-01-01-gene-pa-123abc-no.md",
        "docs/process/2026-01-01-report-pa-123ABC-no.md",
        "docs/process/2026-01-01-report-pa-123abc-.md",
        "docs/process/2026-01-01-report-pa-123abc-a--b.md",
        "docs/process/2026-01-01-report-pa-123abc-more/index.md",
        "docs/process/ééééé-report-pa-123abc-no.md",
    ] {
        write_doc(&dir, path, "# Irrelevant\n");
    }
    write_doc(&other, gene, "# Outside\n");
    write_doc(&other, "hidden/index.md", "# Outside\n");
    symlink(
        other.join(gene),
        dir.join("docs/entities/gene/escape-hgnc-2.md"),
    )
    .unwrap();
    symlink(
        other.join("hidden"),
        dir.join("docs/entities/dataset/geo-gse9"),
    )
    .unwrap();
    symlink(
        other.join(gene),
        dir.join("docs/entities/dataset/geo-gse12/linked.md"),
    )
    .unwrap();
    symlink("gone.md", dir.join("docs/entities/gene/gone-hgnc-3.md")).unwrap();
    let config = dir.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("prefix = \"pa\"\n",
        "prefix = \"pa\"\nspec_dirs = [\"docs/entities/dataset/geo-gse12\", \"docs/entities/dataset/geo-gse9\"]\nplan_dirs = [\"docs/entities/dataset/geo-gse12\"]\n")).unwrap();
    let out = env.json(&dir, &["docs"]);
    assert_eq!(paths(&out), expected.keys().cloned().collect::<Vec<_>>());
    for row in out["docs"].as_array().unwrap() {
        assert_eq!(row["kind"], expected[row["path"].as_str().unwrap()]);
        assert_eq!(row["tasks"], json!([]));
    }
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap().contains("gone-hgnc-3.md"))
    );
    assert!(paths(&env.json(&dir, &["docs", "--search", "Outside"])).is_empty());
    assert_eq!(paths(&env.json(&dir, &["docs", "--project", "pb"])), [gene]);
    std::fs::rename(dir.join("docs/entities"), dir.join("old")).unwrap();
    symlink(other.join("docs/entities"), dir.join("docs/entities")).unwrap();
    assert!(paths(&env.json(&dir, &["docs", "--kind", "gene"])).is_empty());
}

#[test]
fn flat_links_must_stay_in_records() {
    use std::os::unix::fs::symlink;
    let mut env = TestEnv::new();
    let dir = env.init("pa");
    let other = env.init("pb");
    write_doc(&other, "secret.md", "# Elsewhere\n");
    write_doc(&dir, "archive/original.md", "# Original\n");
    std::fs::create_dir_all(dir.join("docs/notes")).unwrap();
    symlink(
        "../../archive/original.md",
        dir.join("docs/notes/alias-brief.md"),
    )
    .unwrap();
    symlink(other.join("secret.md"), dir.join("docs/notes/escaped.md")).unwrap();
    std::fs::remove_dir(dir.join("docs/specs")).unwrap();
    symlink("../archive", dir.join("docs/specs")).unwrap();
    let out = env.json(&dir, &["docs"]);
    assert_eq!(
        paths(&out),
        ["docs/notes/alias-brief.md", "docs/specs/original.md"]
    );
    assert_eq!(out["docs"][0]["kind"], "brief");
    assert_eq!(out["docs"][1]["title"], "Original");
}

#[test]
fn creation_day_orders_process_rows() {
    let mut env = TestEnv::new();
    let dir = env.init("pa");
    let plan = "docs/plans/plan.md";
    let spec = "docs/specs/spec.md";
    let process = [
        "docs/process/2026-12-12-brief-pa-ff1345-earlier.md",
        "docs/process/2026-12-12-report-pa-123abc-prototype.md",
        "docs/process/2026-12-13-report-pa-88ffbb-options.md",
        "docs/process/2026-12-14-brief-pa-123abc-follow-up.md",
    ];
    for name in [plan, spec, "docs/notes/options-report.md"]
        .into_iter()
        .chain(process)
    {
        write_doc(&dir, name, "# Options\n");
    }
    for edited in [false, true] {
        if edited {
            write_doc(&dir, process[1], "# Prototype revised today\n");
        }
        let mut disk: Vec<_> = std::fs::read_dir(dir.join("docs/process"))
            .unwrap()
            .map(|e| {
                e.unwrap()
                    .path()
                    .strip_prefix(&dir)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        disk.sort();
        assert_eq!(disk, process);
        let rows: Vec<_> = paths(&env.json(&dir, &["docs"]))
            .into_iter()
            .filter(|p| p.starts_with("docs/process/"))
            .collect();
        assert_eq!(rows, process);
        let pretty = env.pretty(&dir, &["docs"]);
        let positions: Vec<_> = [plan]
            .into_iter()
            .chain(process)
            .chain([spec])
            .map(|name| pretty.find(name).unwrap())
            .collect();
        assert!(positions.windows(2).all(|w| w[0] < w[1]), "{pretty}");
    }
}

#[test]
fn older_report_coverage() {
    let mut env = TestEnv::new();
    let dir = env.init("pa");
    let other = env.init("pb");
    let old = "docs/notes/old-report.md";
    let reviewed = "docs/notes/old-review-report.md";
    let brief = "docs/notes/work-brief.md";
    let handoff = "docs/notes/work-handoff.md";
    let report = "docs/process/2026-12-10-report-pa-123abc-state.md";
    let review = "docs/process/2026-12-11-review-pa-123abc-state.md";
    let second = "docs/process/2026-12-12-report-pb-3300aa-state.md";
    for name in [old, reviewed, brief, handoff, report, review] {
        write_doc(&dir, name, "# Report\n");
    }
    write_doc(&other, second, "# Report\n");
    let id = id_of(env.json(
        &dir,
        &[
            "add",
            "link both",
            "--ref",
            &format!("old (input): {old}"),
            "--ref",
            &format!("new (input): {report}"),
        ],
    ));
    env.json(&dir, &["start", &id]);
    env.json(&dir, &["done", &id, "recorded"]);
    let notice = "Report and review filters cover dated files in docs/process/. Older reports and reviews in docs/notes/ are listed under note. Include --kind note to see those candidates too.";
    for (args, expected, warn) in [
        (
            vec!["docs"],
            vec![old, reviewed, brief, handoff, report, review],
            false,
        ),
        (vec!["docs", "--kind", "note"], vec![old, reviewed], false),
        (vec!["docs", "--kind", "report"], vec![report], true),
        (vec!["docs", "--kind", "review"], vec![review], true),
        (
            vec!["docs", "--kind", "review", "--search", "absent"],
            vec![],
            true,
        ),
        (
            vec!["docs", "--kind", "report", "--kind", "note"],
            vec![old, reviewed, report],
            true,
        ),
        (
            vec![
                "docs",
                "--kind",
                "report",
                "--kind",
                "review",
                "--kind",
                "report",
                "--all-projects",
            ],
            vec![report, review, second],
            true,
        ),
    ] {
        let out = env.json(&dir, &args);
        assert_eq!(paths(&out), expected);
        assert_eq!(
            out["warnings"],
            if warn { json!([notice]) } else { json!([]) }
        );
        let pretty = env.cmd(&dir).arg("--pretty").args(&args).output().unwrap();
        assert!(pretty.status.success());
        assert_eq!(
            String::from_utf8(pretty.stderr)
                .unwrap()
                .matches(notice)
                .count(),
            usize::from(warn)
        );
        for row in out["docs"].as_array().unwrap() {
            if row["path"] == old || row["path"] == report {
                let handle = if row["path"] == old { "old" } else { "new" };
                assert_eq!(
                    row["tasks"],
                    json!([{"id":id,"status":"done","via":"ref","handle":handle}])
                );
            } else {
                assert_eq!(row["tasks"], json!([]));
            }
        }
    }
}

#[test]
fn docs_lists_each_document_with_its_kind_title_and_linking_tasks() {
    let mut env = TestEnv::new();
    let (dir, spec, plan, referenced) = fixture(&mut env);
    let out = env.json(&dir, &["docs"]);
    assert_eq!(out["warnings"], json!([]));
    let docs = out["docs"].as_array().unwrap();
    // Spec, plan and notes directories only, Markdown only, in path order.
    assert_eq!(
        paths(&out),
        [
            "docs/notes/2026-01-03-alpha-brief.md",
            "docs/notes/2026-01-04-alpha-handoff.md",
            "docs/notes/scratch.md",
            "docs/plans/2026-01-02-alpha.md",
            "docs/specs/2026-01-01-alpha-design.md",
        ]
    );
    let kinds: Vec<&str> = docs
        .iter()
        .map(|row| row["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["brief", "handoff", "note", "plan", "spec"]);
    for row in docs {
        assert_eq!(row["project"], "pa");
        let file = Path::new(row["file"].as_str().unwrap());
        assert!(file.is_absolute() && file.is_file(), "{row}");
        assert_eq!(file, dir.join(row["path"].as_str().unwrap()));
    }
    assert_eq!(docs[0]["title"], "Alpha brief");
    // No level-one heading: the file's stem stands in.
    assert_eq!(docs[2]["title"], "scratch");
    assert_eq!(
        docs[0]["tasks"],
        json!([{"id": referenced, "status": "todo", "via": "ref", "handle": "brief"}])
    );
    assert_eq!(docs[1]["tasks"], json!([]));
    assert_eq!(
        docs[3]["tasks"],
        json!([{"id": plan, "status": "todo", "via": "plan"}])
    );
    let mut specced = [spec.clone(), referenced.clone()];
    specced.sort();
    assert_eq!(
        docs[4]["tasks"],
        json!([
            {"id": specced[0], "status": "todo", "via": "spec"},
            {"id": specced[1], "status": "todo", "via": "spec"},
        ])
    );
}

#[test]
fn docs_counts_links_from_closed_tasks_too() {
    let mut env = TestEnv::new();
    let (dir, _, plan, _) = fixture(&mut env);
    env.json(&dir, &["start", &plan]);
    env.json(&dir, &["done", &plan, "landed"]);
    let out = env.json(&dir, &["docs", "--kind", "plan"]);
    assert_eq!(
        out["docs"][0]["tasks"],
        json!([{"id": plan, "status": "done", "via": "plan"}])
    );
}

#[test]
fn docs_kind_filters_and_repeats_widen() {
    let mut env = TestEnv::new();
    let (dir, ..) = fixture(&mut env);
    let out = env.json(&dir, &["docs", "--kind", "plan"]);
    assert_eq!(paths(&out), ["docs/plans/2026-01-02-alpha.md"]);
    let out = env.json(&dir, &["docs", "--kind", "brief", "--kind", "spec"]);
    assert_eq!(
        paths(&out),
        [
            "docs/notes/2026-01-03-alpha-brief.md",
            "docs/specs/2026-01-01-alpha-design.md",
        ]
    );
    let err = env.usage(&dir, &["docs", "--kind", "design"]);
    assert!(err.contains("--kind") && err.contains("design"), "{err}");
}

#[test]
fn docs_search_matches_title_or_body_case_insensitively() {
    let mut env = TestEnv::new();
    let (dir, ..) = fixture(&mut env);
    let out = env.json(&dir, &["docs", "--search", "WIDGET contract"]);
    assert_eq!(
        paths(&out),
        [
            "docs/plans/2026-01-02-alpha.md",
            "docs/specs/2026-01-01-alpha-design.md",
        ]
    );
    let out = env.json(&dir, &["docs", "--search", "handoff"]);
    assert_eq!(paths(&out), ["docs/notes/2026-01-04-alpha-handoff.md"]);
    let out = env.json(&dir, &["docs", "--kind", "plan", "--search", "widget"]);
    assert_eq!(paths(&out), ["docs/plans/2026-01-02-alpha.md"]);
    let out = env.json(&dir, &["docs", "--search", "no such phrase"]);
    assert_eq!(out["docs"], json!([]));
    assert_eq!(env.fail(&dir, &["docs", "--search", "  "]), "validation");
}

#[test]
fn docs_search_matches_the_filename_stem() {
    let mut env = TestEnv::new();
    let dir = env.init("pa");
    // Only canonical lowercase slugs are dated records, so the mixed case lives in notes.
    let note = "docs/notes/Calibration-Sweep.md";
    let old = "docs/process/2026-03-01-brief-pa-123abc-exposure.md";
    let report = "docs/process/2026-03-01-report-pa-88ffbb-options.md";
    let prose = "docs/process/2026-03-05-report-pa-ff1345-later.md";
    write_doc(&dir, old, "# First\n");
    write_doc(&dir, report, "# Second\n");
    write_doc(&dir, prose, "# Third\n\nFollows the work of 2026-03-01.\n");
    write_doc(&dir, note, "# Fourth\n");
    let search = |phrase: &str| paths(&env.json(&dir, &["docs", "--search", phrase]));

    assert_eq!(search("2026-03-01"), [old, report, prose]);
    assert_eq!(search("calibration-sweep"), [note]);
    assert_eq!(search("EXPOSURE"), [old]);
    // Title and stem both match: still one row.
    write_doc(&dir, report, "# Options\n\noptions\n");
    assert_eq!(search("options"), [report]);
    // An edit does not move an older record out of its creation-day place.
    write_doc(&dir, old, "# First, revised\n");
    assert_eq!(search("2026-03-01"), [old, report, prose]);
    // Directories and the extension are not part of the stem.
    for phrase in ["docs", "process", "notes", ".md", "process/2026"] {
        assert!(search(phrase).is_empty(), "{phrase}");
    }
    let out = env.json(&dir, &["docs", "--kind", "brief", "--search", "2026-03-01"]);
    assert_eq!(paths(&out), [old]);
}

#[test]
fn docs_follows_configured_spec_and_plan_dirs() {
    let mut env = TestEnv::new();
    let dir = env.init("pc");
    let config = dir.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace(
            "prefix = \"pc\"\n",
            "prefix = \"pc\"\nspec_dirs = [\"design\"]\nplan_dirs = [\"design/plans\"]\n",
        ),
    )
    .unwrap();
    write_doc(&dir, "design/x.md", "# X\n");
    write_doc(&dir, "design/plans/y.md", "# Y\n");
    write_doc(&dir, "docs/specs/ignored.md", "# Not a spec dir here\n");
    let out = env.json(&dir, &["docs"]);
    let rows: Vec<(String, String)> = out["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["path"].as_str().unwrap().into(),
                row["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("design/plans/y.md".to_string(), "plan".to_string()),
            ("design/x.md".to_string(), "spec".to_string()),
        ]
    );
}

#[test]
fn docs_reads_another_project_or_every_project() {
    let mut env = TestEnv::new();
    let (dir, ..) = fixture(&mut env);
    let other = env.init("pb");
    write_doc(&other, "docs/plans/2026-02-01-beta.md", "# Beta plan\n");
    let out = env.json(&dir, &["docs", "--project", "pb"]);
    assert_eq!(paths(&out), ["docs/plans/2026-02-01-beta.md"]);
    assert_eq!(out["docs"][0]["project"], "pb");
    let out = env.json(&other, &["docs", "--all-projects", "--kind", "plan"]);
    let rows: Vec<(&str, &str)> = out["docs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["project"].as_str().unwrap(),
                row["path"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("pa", "docs/plans/2026-01-02-alpha.md"),
            ("pb", "docs/plans/2026-02-01-beta.md"),
        ]
    );
}

#[test]
fn docs_warns_about_a_document_that_is_not_utf8_and_lists_it() {
    let mut env = TestEnv::new();
    let dir = env.init("pd");
    let path = dir.join("docs/notes/binary.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, [0xff, 0xfe, b'#']).unwrap();
    let out = env.json(&dir, &["docs"]);
    assert_eq!(paths(&out), ["docs/notes/binary.md"]);
    assert_eq!(out["docs"][0]["title"], "binary");
    let warnings = out["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("docs/notes/binary.md"),
        "{warnings:?}"
    );
}

#[test]
fn docs_pretty_shows_kind_path_title_and_the_linking_tasks() {
    let mut env = TestEnv::new();
    let (dir, _, plan, _) = fixture(&mut env);
    let text = env.pretty(&dir, &["docs", "--kind", "plan"]);
    let mut lines = text.lines();
    let first = lines.next().unwrap();
    assert!(
        first.starts_with("plan")
            && first.contains("docs/plans/2026-01-02-alpha.md")
            && first.contains("Alpha plan"),
        "{text}"
    );
    let detail = lines.next().unwrap();
    assert!(
        detail.contains("tasks:") && detail.contains(&format!("{plan} plan")),
        "{text}"
    );
    // Under a wide scope each path names its project.
    let text = env.pretty(&dir, &["docs", "--all-projects", "--kind", "plan"]);
    assert!(text.contains("pa:docs/plans/2026-01-02-alpha.md"), "{text}");
}

#[test]
fn docs_lists_nothing_for_a_project_without_docs_directories() {
    let mut env = TestEnv::new();
    let dir = env.init("pe");
    let out = env.json(&dir, &["docs"]);
    assert_eq!(out, json!({"docs": [], "warnings": []}));
}

#[test]
fn docs_names_the_unreadable_file_in_its_io_error() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let dir = env.init("pf");
    write_doc(&dir, "docs/notes/locked.md", "# Locked\n");
    let path = dir.join("docs/notes/locked.md");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        // Running as root: permissions do not bind, so there is nothing to observe.
        return;
    }
    let out = env.cmd(&dir).args(["docs"]).output().unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "io", "{err}");
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains(path.to_str().unwrap()),
        "{err}"
    );
}

#[test]
fn docs_search_says_a_non_utf8_document_was_left_out() {
    let mut env = TestEnv::new();
    let dir = env.init("pg");
    let path = dir.join("docs/notes/binary.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, [0xff, 0xfe, b'#']).unwrap();
    // The phrase is the file's stem: an unreadable document still never matches.
    let out = env.json(&dir, &["docs", "--search", "binary"]);
    assert_eq!(out["docs"], json!([]));
    let warning = out["warnings"][0].as_str().unwrap();
    assert!(
        warning.contains("docs/notes/binary.md") && warning.contains("not listed"),
        "{out}"
    );
}

#[test]
fn docs_warns_about_a_dangling_markdown_symlink() {
    let mut env = TestEnv::new();
    let dir = env.init("ph");
    std::fs::create_dir_all(dir.join("docs/plans")).unwrap();
    std::os::unix::fs::symlink("gone.md", dir.join("docs/plans/broken.md")).unwrap();
    let out = env.json(&dir, &["docs"]);
    assert_eq!(out["docs"], json!([]));
    let warnings = out["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{out}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("docs/plans/broken.md"),
        "{out}"
    );
}
