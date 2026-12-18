//! End-to-end CLI tests for query filters, time/priority windows, and retrospective recipes.

use crate::cli_env::{list_ids, query_record, search_ids};
use crate::common::{TestEnv, alias_registry, error_of, id_of, warnings_of, write_park};

fn tree_ids(v: &serde_json::Value) -> Vec<&str> {
    let mut ids = Vec::new();
    if let Some(nodes) = v.as_array() {
        for node in nodes {
            ids.push(node["id"].as_str().unwrap());
            ids.extend(tree_ids(&node["children"]));
        }
    }
    ids
}

#[test]
fn query_filters_exclude_any_named_tag() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let day = "2026-12-08";
    let parent = "sci-000001";
    let child = "sci-000002";
    let untagged = "sci-000004";
    for (id, title, priority, fields) in [
        (parent, "Widget parent", 0, "tags: [cli, feedback]\n"),
        (
            child,
            "Widget child",
            1,
            "tags: [cli]\nparent: sci-000001\n",
        ),
        (
            "sci-000003",
            "Widget archived child",
            0,
            "tags: [cli, archived]\nparent: sci-000001\n",
        ),
        (untagged, "Other work", 2, ""),
    ] {
        query_record(&dir, id, title, "todo", priority, (day, day), fields);
    }

    let excluded = ["--exclude-tag", "feedback", "--exclude-tag", "archived"];
    let select = |args: &[&str]| env.json(&dir, &[args, &excluded].concat());
    assert_eq!(list_ids(&select(&["list"])), [child, untagged]);
    assert_eq!(list_ids(&select(&["list", "--tag", "cli"])), [child]);
    assert!(list_ids(&select(&["list", "--tag", "feedback"])).is_empty());
    assert_eq!(list_ids(&select(&["search", "widget", "-n", "1"])), [child]);
    assert_eq!(list_ids(&select(&["ready"])), [child, untagged]);

    let forest = select(&["tree"]);
    assert_eq!(tree_ids(&forest["nodes"]), [child, untagged]);
    let rooted = select(&["tree", parent]);
    assert_eq!(tree_ids(&rooted["nodes"]), [child]);
    assert_eq!(rooted["nodes"][0]["parent"], parent);

    for mode in [&["--deps"][..], &["--deps", "--frontier"][..]] {
        let args = [&["tree", parent][..], mode, &excluded].concat();
        let error = env.usage(&dir, &args);
        assert!(
            error.contains("--exclude-tag") && error.contains("--deps"),
            "{error}"
        );
    }
}

#[test]
fn query_filters_intersect_before_limit_and_keep_warnings_from_all_matches() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let day = "2026-12-07";
    for (id, title, priority, updated, fields) in [
        ("sci-000010", "Widget parent", 3, day, ""),
        ("sci-000011", "Widget child", 1, day, "parent: sci-000010\n"),
        (
            "sci-000012",
            "Widget late match",
            1,
            day,
            "depends: [foreign-000001]\n",
        ),
        ("sci-000013", "Widget low priority", 4, day, ""),
        ("sci-000014", "Not the query", 0, day, ""),
        ("sci-000015", "Widget before window", 0, "2026-12-04", ""),
    ] {
        query_record(
            &dir,
            id,
            title,
            "todo",
            priority,
            ("2026-12-04", updated),
            fields,
        );
    }

    let filters = [
        "--min-priority",
        "1",
        "--priority",
        "1",
        "--priority",
        "4",
        "--since",
        day,
        "--until",
        day,
        "--status",
        "todo",
    ];
    let seek = |prefix: &[&str], suffix: &[&str]| {
        let args = [prefix, &filters, suffix].concat();
        env.json(&dir, &args)
    };
    let first = seek(&["search", "widget"], &["-n", "1"]);
    assert_eq!(list_ids(&first), ["sci-000011"]);
    assert!(
        warnings_of(&first)
            .iter()
            .any(|warning| warning.contains("sci-000012") && warning.contains("foreign-000001")),
        "{first}"
    );
    assert_eq!(
        list_ids(&seek(&["search", "widget"], &["--reverse", "-n", "1"])),
        ["sci-000012"]
    );
    assert!(
        list_ids(&env.json(&dir, &["list", "--min-priority", "1", "--priority", "3"],)).is_empty()
    );

    let flat = seek(&["list"], &[]);
    let forest = seek(&["tree"], &[]);
    assert_eq!(list_ids(&flat), ["sci-000011", "sci-000012"]);
    assert_eq!(tree_ids(&forest["nodes"]), ["sci-000011", "sci-000012"]);
    assert_eq!(forest["nodes"][0]["parent"], "sci-000010");
    assert_eq!(
        forest.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["nodes", "warnings"]
    );
    let rooted = seek(&["tree", "sci-000010"], &[]);
    assert_eq!(tree_ids(&rooted["nodes"]), ["sci-000011"]);
    assert!(tree_ids(&seek(&["tree", "sci-000013"], &[])["nodes"]).is_empty());
}

#[test]
fn query_filters_closure_fields_widen_the_default_pool_and_exclude_missing_stamps() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let day = "2026-12-07";
    let in_window = "completed: 2026-12-07T00:00:00Z\n";
    for (id, status, fields) in [
        ("sci-000001", "done", in_window),
        ("sci-000002", "dropped", "closed: 2026-12-07T00:00:00Z\n"),
        ("sci-000003", "done", ""),
        ("sci-000004", "dropped", ""),
        ("sci-000005", "todo", ""),
        ("sci-000006", "done", "completed: 2026-12-06T00:00:00Z\n"),
    ] {
        query_record(&dir, id, id, status, 2, ("2026-12-05", day), fields);
    }
    let closed = ["--date-field", "closed", "--since", day, "--until", day];
    let completed = ["--date-field", "completed", "--since", day, "--until", day];
    let find = |command: &[&str], window: &[&str], statuses: &[&str]| {
        env.json(&dir, &[command, window, statuses].concat())
    };
    assert_eq!(
        list_ids(&find(&["list"], &closed, &[])),
        ["sci-000001", "sci-000002"]
    );
    assert_eq!(
        list_ids(&find(
            &["search", "sci"],
            &completed,
            &["--status", "todo", "--status", "done"]
        )),
        ["sci-000001"]
    );
    assert_eq!(
        list_ids(&find(
            &["list"],
            &closed,
            &["--status", "todo", "--status", "dropped"]
        )),
        ["sci-000002"]
    );
    assert_eq!(
        tree_ids(&find(&["tree"], &closed, &[])["nodes"]),
        ["sci-000001", "sci-000002"]
    );
    assert_eq!(
        tree_ids(&find(&["tree"], &closed, &["--all", "--status", "dropped"])["nodes"]),
        ["sci-000002"]
    );
    for (window, status) in [
        (&closed, "todo"),
        (&closed, "moved"),
        (&completed, "dropped"),
    ] {
        let args = [&["list"][..], window, &["--status", status]].concat();
        assert_eq!(env.fail(&dir, &args), "validation");
    }

    env.json(&dir, &["edit", "sci-000001", "--status", "todo"]);
    let reopened = env.json(&dir, &["show", "sci-000001"]);
    assert!(reopened["task"]["completed"].is_null());
    assert!(reopened["task"]["closed"].is_null());
    assert_eq!(list_ids(&find(&["list"], &closed, &[])), ["sci-000002"]);
}

#[test]
fn query_filters_enforce_time_and_priority_within_each_special_pool() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let old = ("2000-01-01", "2000-01-02");
    for (id, priority, stamps, fields) in [
        ("sci-000001", 1, old, ""),
        ("sci-000002", 3, old, ""),
        ("sci-000003", 1, ("2000-01-03", "2000-01-03"), ""),
        ("sci-000004", 1, old, "defer: 2099-01-01\n"),
    ] {
        query_record(&dir, id, id, "todo", priority, stamps, fields);
    }

    let bounded = ["--min-priority", "1", "--until", "2000-01-02"];
    assert_eq!(
        list_ids(&env.json(&dir, &[&["ready"][..], &bounded].concat())),
        ["sci-000001"]
    );
    assert_eq!(
        list_ids(&env.json(&dir, &[&["list", "--deferred"][..], &bounded].concat())),
        ["sci-000004"]
    );

    for id in ["sci-000001", "sci-000002", "sci-000003", "sci-ffffff"] {
        write_park(&env, "sci", id, "agent-a", "agent", dir.to_str().unwrap());
    }
    assert_eq!(
        list_ids(&env.json(&dir, &[&["list", "--parked"][..], &bounded].concat())),
        ["sci-000001"],
        "park timestamps fall outside this window, but the selected task's updated time matches"
    );
    let flat = env.json(&dir, &[&["list"][..], &bounded].concat());
    assert_eq!(
        flat.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["tasks", "warnings"]
    );
    let unbounded = env.json(&dir, &["list", "--parked", "--since", "unbounded"]);
    assert_eq!(
        unbounded.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["tasks", "warnings"]
    );
    let all = env.json(&dir, &["list", "--parked"]);
    assert_eq!(list_ids(&unbounded), list_ids(&all));
    assert!(list_ids(&all).iter().any(|id| id == "sci-ffffff"));

    for (id, prompt) in [
        ("sci-000001", "First decision?"),
        ("sci-000001", "Second decision?"),
        ("sci-000002", "Lower priority decision?"),
        ("sci-000003", "Later task decision?"),
    ] {
        env.json(
            &dir,
            &[
                "decision", "open", id, "--kind", "question", "--origin", "workflow", "--text",
                prompt,
            ],
        );
    }
    let all_pending = env.json(&dir, &["list", "--pending"]);
    let matching: Vec<_> = all_pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["task"]["id"] == "sci-000001")
        .map(|item| &item["decision"]["id"])
        .collect();
    assert_eq!(matching.len(), 2);
    let pending = env.json(
        &dir,
        &[
            "list",
            "--pending",
            "--min-priority",
            "1",
            "--date-field",
            "created",
            "--until",
            "2000-01-02",
        ],
    );
    assert_eq!(
        pending.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["coverage", "items", "observed_at", "warnings"]
    );
    let pending_ids: Vec<_> = pending["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            assert_eq!(item["task"]["id"], "sci-000001");
            &item["decision"]["id"]
        })
        .collect();
    assert_eq!(pending_ids, matching);

    for mode in ["--parked", "--pending", "--deferred"] {
        assert_eq!(
            env.fail(
                &dir,
                &[
                    "list",
                    mode,
                    "--since",
                    "2000-01-01",
                    "--date-field",
                    "closed"
                ]
            ),
            "validation"
        );
    }
}

#[test]
fn query_filters_ready_closure_windows_include_only_due_unblocked_recurrences() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let completed = "completed: 2000-01-01T00:00:00Z\nlast_done: 2000-01-01T00:00:00Z\n";
    for (id, status, priority, fields) in [
        ("sci-000001", "done", 1, format!("every: 1d\n{completed}")),
        (
            "sci-000002",
            "done",
            1,
            format!("every: 1d\ndepends: [sci-000004]\n{completed}"),
        ),
        ("sci-000003", "done", 3, format!("every: 1d\n{completed}")),
        ("sci-000004", "todo", 1, String::new()),
        (
            "sci-000005",
            "done",
            1,
            "completed: 2000-01-01T00:00:00Z\n".to_string(),
        ),
    ] {
        query_record(
            &dir,
            id,
            id,
            status,
            priority,
            ("1999-12-31", "2000-01-02"),
            &fields,
        );
    }
    for field in ["closed", "completed"] {
        let selection = [
            "--date-field",
            field,
            "--until",
            "2000-01-01",
            "--min-priority",
            "1",
        ];
        assert_eq!(
            list_ids(&env.json(&dir, &[&["ready"][..], &selection].concat())),
            ["sci-000001"]
        );
        assert_eq!(
            search_ids(&env.json(&dir, &[&["list", "--periodic"][..], &selection].concat())),
            ["sci-000001", "sci-000002"]
        );
    }
    assert_eq!(
        env.fail(
            &dir,
            &[
                "list",
                "--periodic",
                "--date-field",
                "completed",
                "--since",
                "7d",
                "--status",
                "todo"
            ]
        ),
        "validation"
    );
    assert!(
        env.usage(&dir, &["ready", "--status", "done"])
            .contains("--status")
    );
}

#[test]
fn query_filters_validate_inputs_and_modes_before_scanning() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    query_record(
        &dir,
        "sci-000001",
        "Calendar task",
        "todo",
        1,
        ("2026-12-07", "2026-12-08"),
        "",
    );

    assert_eq!(
        list_ids(&env.json(
            &dir,
            &[
                "list",
                "--since",
                "2026-12-07T19:00:00-05:00",
                "--until",
                "2026-12-08T00:00:00.000000001Z",
            ]
        )),
        ["sci-000001"]
    );
    assert_eq!(
        list_ids(&env.json(
            &dir,
            &[
                "search",
                "Calendar",
                "--since",
                "2026-12-07",
                "--until",
                "2026-12-07",
                "--date-field",
                "created",
                "--sort",
                "priority",
            ]
        )),
        ["sci-000001"]
    );
    assert!(list_ids(&env.json(&dir, &["list", "--until", "2026-12-08T00:00:00Z"])).is_empty());
    let fresh = id_of(env.json(&dir, &["add", "Just entered"]));
    assert_eq!(
        list_ids(&env.json(&dir, &["search", "Just entered", "--since", "2h"])),
        [fresh.as_str()]
    );
    assert!(
        list_ids(&env.json(
            &dir,
            &["search", "Just entered", "--since", "7d", "--until", "2h"]
        ))
        .is_empty()
    );
    assert_eq!(
        env.json(&dir, &["tree", "--since", "unbounded"]),
        env.json(&dir, &["tree"])
    );

    std::fs::write(dir.join("tasks/sci-000002.md"), "invalid record").unwrap();
    for args in [
        &["list", "--since", "7d", "--until", "10d"][..],
        &["list", "--date-field", "created"],
        &[
            "search",
            "Calendar",
            "--since",
            "unbounded",
            "--date-field",
            "updated",
        ],
        &["tree", "--since", "now", "--until", "now"],
        &[
            "tree",
            "--since",
            "2026-12-09",
            "--date-field",
            "completed",
            "--status",
            "todo",
        ],
    ] {
        assert_eq!(env.fail(&dir, args), "validation", "{args:?}");
    }
    for value in [
        "0h",
        "0d",
        "2026-12-08T00:00:00.0000000001Z",
        "2026-12-08T00:00:00.Z",
    ] {
        assert!(
            env.usage(&dir, &["list", "--since", value])
                .contains("--since")
        );
    }
    for (flag, value) in [
        ("--since", "2h"),
        ("--until", "unbounded"),
        ("--date-field", "created"),
        ("--min-priority", "1"),
        ("--priority", "1"),
        ("--status", "todo"),
    ] {
        for mode in [&["--deps"][..], &["--deps", "--frontier"]] {
            let args = [&["tree", "sci-000001"][..], mode, &[flag, value]].concat();
            let error = env.cmd(&dir).args(&args).output().unwrap();
            assert!(
                matches!(error.status.code(), Some(1 | 2)),
                "{args:?}: {error:?}"
            );
            let detail = String::from_utf8_lossy(&error.stderr);
            assert!(
                detail.contains(flag) && detail.contains("--deps"),
                "{detail}"
            );
            assert!(!detail.contains("invalid record"), "{detail}");
        }
    }
    assert!(
        env.usage(&dir, &["tree", "--parent", "none"])
            .contains("--parent")
    );
    assert!(
        env.usage(&dir, &["ready", "--min-priority", "5"])
            .contains("--min-priority")
    );
    assert!(
        env.usage(
            &dir,
            &["list", "--min-priority", "1", "--min-priority", "2"]
        )
        .contains("--min-priority")
    );
}

#[test]
fn query_filters_help_documents_closure_fallback_and_missing_timestamps() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for command in ["list", "search", "ready", "tree"] {
        let out = env.cmd(&dir).args([command, "--help"]).output().unwrap();
        assert!(out.status.success());
        let help = String::from_utf8_lossy(&out.stdout).to_lowercase();
        let help = help.split_whitespace().collect::<Vec<_>>().join(" ");
        for phrase in [
            "--min-priority",
            "--since",
            "--until",
            "--date-field",
            "stored `completed` on `done` tasks",
            "missing the applicable timestamp",
            "reopened",
        ] {
            assert!(
                help.contains(phrase),
                "{command}: expected {phrase:?} in {help}"
            );
        }
    }
}

#[test]
fn tree_filtered_min_priority_matches_spec_9_5_fixture() {
    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let beta = env.init("beta");
    for (dir, id, title, parent, size, priority, (created, updated)) in [
        (
            &alpha,
            "alpha-000010",
            "Excluded lane",
            None,
            None,
            4,
            (1, 1),
        ),
        (
            &alpha,
            "alpha-000020",
            "Hoisted goal",
            Some("alpha-000010"),
            None,
            2,
            (2, 4),
        ),
        (
            &alpha,
            "alpha-000021",
            "Ranked leaf",
            Some("alpha-000020"),
            Some("xs"),
            1,
            (3, 5),
        ),
        (
            &alpha,
            "alpha-000022",
            "Ranked branch",
            Some("alpha-000020"),
            None,
            2,
            (3, 3),
        ),
        (
            &alpha,
            "alpha-000023",
            "Nested leaf",
            Some("alpha-000022"),
            Some("s"),
            3,
            (2, 2),
        ),
        (
            &alpha,
            "alpha-000001",
            "Ungrouped leaf",
            None,
            Some("s"),
            1,
            (4, 5),
        ),
        (&beta, "beta-000010", "Beta goal", None, None, 2, (1, 4)),
        (
            &beta,
            "beta-000011",
            "Excluded middle",
            Some("beta-000010"),
            None,
            4,
            (1, 1),
        ),
        (
            &beta,
            "beta-000012",
            "Hoisted leaf",
            Some("beta-000011"),
            Some("xs"),
            1,
            (2, 4),
        ),
        (
            &beta,
            "beta-000013",
            "Second hoisted leaf",
            Some("beta-000011"),
            Some("m"),
            3,
            (3, 3),
        ),
    ] {
        let mut fields = String::new();
        if let Some(parent) = parent {
            fields.push_str(&format!("parent: {parent}\n"));
        }
        if let Some(size) = size {
            fields.push_str(&format!("size: {size}\n"));
        }
        if id == "alpha-000010" {
            fields.push_str("lane: true\n");
        }
        if priority <= 3 {
            fields.push_str("tags: [cli]\n");
        }
        query_record(
            dir,
            id,
            title,
            "todo",
            priority,
            (
                &format!("2026-12-{created:02}"),
                &format!("2026-12-{updated:02}"),
            ),
            &fields,
        );
    }

    let args = ["tree", "--all-projects", "--min-priority", "3"];
    let filtered = env.json(&alpha, &args);
    let ids = tree_ids(&filtered["nodes"]);
    assert_eq!(
        ids,
        [
            "alpha-000001",
            "alpha-000020",
            "alpha-000021",
            "alpha-000022",
            "alpha-000023",
            "beta-000012",
            "beta-000010",
            "beta-000013",
        ]
    );
    assert_eq!(filtered["nodes"][1]["parent"], "alpha-000010");
    assert_eq!(filtered["nodes"][2]["parent"], "beta-000011");
    let mut exact_membership = ids;
    exact_membership.sort_unstable();
    assert_eq!(
        exact_membership,
        search_ids(&env.json(&alpha, &["list", "--all-projects", "--tag", "cli"],))
    );

    let rendered = env.pretty(&alpha, &args);
    let position = |line: &str| {
        rendered
            .find(line)
            .unwrap_or_else(|| panic!("{line}: {rendered}"))
    };
    assert!(!rendered.contains("alpha-000010"), "{rendered}");
    assert!(!rendered.contains("beta-000011"), "{rendered}");
    assert!(
        position("Hoisted goal") < position("alpha-000020"),
        "{rendered}"
    );
    assert!(
        position("├─ alpha-000021") < position("└─ alpha-000022"),
        "{rendered}"
    );
    assert!(
        position("alpha-000023") < position("beta-000010"),
        "{rendered}"
    );
    let ungrouped = position("Ungrouped tasks:");
    for id in ["alpha-000001", "beta-000012", "beta-000013"] {
        assert!(ungrouped < position(id), "{rendered}");
    }

    let ordinary = env.pretty(&alpha, &["tree"]);
    assert!(ordinary.contains("alpha-000010"), "{ordinary}");
    assert!(
        ordinary.find("alpha-000022").unwrap() < ordinary.find("alpha-000021").unwrap(),
        "{ordinary}"
    );
    let disabled = env.pretty(&alpha, &["tree", "--until", "unbounded"]);
    assert_eq!(disabled, ordinary);
}

fn query_predecessor(env: &TestEnv, zeta: &std::path::Path) {
    alias_registry(env, "zetanext", "zeta");
    let predecessor =
        "prefix = \"alpha\"\nsuccessor_alias = \"zetanext\"\nsuffixes = [\"000001\"]\n";
    for (path, table) in [
        (
            env.home.path().join(".config/tasks/projects.toml"),
            "predecessors.zeta",
        ),
        (zeta.join("tasks/.config.toml"), "predecessor"),
    ] {
        let original = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, format!("{original}\n[{table}]\n{predecessor}")).unwrap();
    }
}

#[test]
fn query_filters_validate_canonical_duplicates_only_in_the_projected_selection() {
    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let zeta = env.init("zeta");
    query_predecessor(&env, &zeta);
    let stamps = ("2026-12-01", "2026-12-01");
    query_record(
        &alpha,
        "alpha-000001",
        "Matching current",
        "todo",
        1,
        stamps,
        "",
    );
    query_record(
        &zeta,
        "zeta-000001",
        "Matching displaced",
        "todo",
        2,
        stamps,
        "",
    );

    let error = error_of(
        &env,
        &alpha,
        &["tree", "--all-projects", "--min-priority", "2"],
    );
    assert_eq!(error["error"]["kind"], "validation");
    assert_eq!(
        error["error"]["detail"],
        "duplicate canonical task ID alpha-000001 in forest selection"
    );
    let one = env.json(&alpha, &["tree", "--all-projects", "--min-priority", "1"]);
    assert_eq!(tree_ids(&one["nodes"]), ["alpha-000001"]);

    let ordinary = env.json(&alpha, &["tree", "--all-projects"]);
    assert_eq!(
        tree_ids(&ordinary["nodes"]),
        ["alpha-000001", "zeta-000001"]
    );
    let list = env.json(&alpha, &["list", "--all-projects", "--min-priority", "2"]);
    assert_eq!(list_ids(&list), ["alpha-000001", "zeta-000001"]);
    let searched = env.json(
        &alpha,
        &[
            "search",
            "Matching",
            "--all-projects",
            "--min-priority",
            "2",
        ],
    );
    assert_eq!(list_ids(&searched), list_ids(&list));
    let limited = env.json(
        &alpha,
        &[
            "search",
            "Matching",
            "--all-projects",
            "--min-priority",
            "2",
            "-n",
            "1",
        ],
    );
    assert_eq!(list_ids(&limited), ["alpha-000001"]);
}

#[test]
fn query_filters_tree_ties_use_canonical_ids_and_keep_stored_fields() {
    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let zeta = env.init("zeta");
    query_predecessor(&env, &zeta);
    let stamps = ("2026-12-01", "2026-12-01");
    query_record(&alpha, "alpha-000010", "Parent", "todo", 1, stamps, "");
    let fields = "parent: alpha-000010\nsize: s\n";
    query_record(
        &alpha,
        "alpha-000002",
        "Current child",
        "todo",
        1,
        stamps,
        fields,
    );
    query_record(
        &zeta,
        "zeta-000001",
        "Displaced child",
        "todo",
        1,
        stamps,
        fields,
    );

    let ordinary = env.json(&alpha, &["tree", "--all-projects"]);
    assert_eq!(
        tree_ids(&ordinary["nodes"]),
        ["alpha-000010", "alpha-000002", "zeta-000001"]
    );
    let args = ["tree", "--all-projects", "--min-priority", "1"];
    let selected = env.json(&alpha, &args);
    assert_eq!(
        tree_ids(&selected["nodes"]),
        ["alpha-000010", "zeta-000001", "alpha-000002"]
    );
    let first = &selected["nodes"][0]["children"][0];
    assert_eq!(first["id"], "zeta-000001");
    assert_eq!(first["parent"], "alpha-000010");
    assert_eq!(first["created"], "2026-12-01T00:00:00Z");
    let rendered = env.pretty(&alpha, &args);
    assert!(
        rendered.find("├─ zeta-000001").unwrap() < rendered.find("└─ alpha-000002").unwrap(),
        "{rendered}"
    );
}

#[test]
fn query_filters_tree_pretty_uses_the_matching_copy_for_goal_work() {
    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let zeta = env.init("zeta");
    query_predecessor(&env, &zeta);
    let stamps = ("2026-12-01", "2026-12-01");
    query_record(
        &alpha,
        "alpha-000001",
        "Excluded leaf",
        "todo",
        3,
        stamps,
        "",
    );
    query_record(
        &alpha,
        "alpha-000002",
        "Closed piece",
        "done",
        4,
        stamps,
        "",
    );
    query_record(
        &zeta,
        "zeta-000001",
        "Selected goal",
        "todo",
        1,
        stamps,
        "depends: [alpha-000002]\npieces: [alpha-000002]\n",
    );

    let rendered = env.pretty(&alpha, &["tree", "--all-projects", "--min-priority", "1"]);
    let row = rendered
        .lines()
        .find(|line| line.contains("zeta-000001"))
        .unwrap();
    assert!(row.contains("1/1"), "{rendered}");
    assert!(!rendered.contains("Excluded leaf"), "{rendered}");
}

#[test]
fn query_filters_leave_recent_zero_day_and_forward_deferral_intact() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let old = "sci-000001";
    query_record(
        &dir,
        old,
        "Old work",
        "todo",
        2,
        ("2000-01-01", "2000-01-01"),
        "",
    );
    assert!(!list_ids(&env.json(&dir, &["recent"])).contains(&old.to_string()));
    assert_eq!(
        list_ids(&env.json(&dir, &["recent", "--since", "0d"])),
        [old]
    );

    let offset = time::Duration::days(2);
    let before = time::OffsetDateTime::now_utc().date() + offset;
    let deferred = id_of(env.json(&dir, &["add", "Deferred", "--defer", "2d"]));
    let after = time::OffsetDateTime::now_utc().date() + offset;
    let stored = env.json(&dir, &["show", &deferred]);
    assert!(
        [before, after]
            .into_iter()
            .any(|day| stored["task"]["defer"] == day.to_string()),
        "{stored}"
    );
    let recurring = id_of(env.json(&dir, &["add", "Recurring", "--every", "7d"]));
    assert_eq!(
        env.json(&dir, &["show", &recurring])["periodic"]["every"],
        "7d"
    );
}

#[test]
fn retrospective_recipe_commands_return_expected_ids_in_isolated_fixture() {
    fn rfc3339_utc(dt: time::OffsetDateTime) -> String {
        dt.replace_nanosecond(0)
            .unwrap()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap()
    }

    #[allow(clippy::too_many_arguments)]
    fn write_record(
        dir: &std::path::Path,
        id: &str,
        title: &str,
        status: &str,
        priority: u8,
        created: &str,
        updated: &str,
        fields: &str,
    ) {
        let depends = if fields.lines().any(|line| line.starts_with("depends:")) {
            ""
        } else {
            "depends: []\n"
        };
        let tags = if fields.lines().any(|line| line.starts_with("tags:")) {
            ""
        } else {
            "tags: []\n"
        };
        std::fs::write(
            dir.join("tasks").join(format!("{id}.md")),
            format!(
                "---\nid: {id}\ntitle: {title}\nstatus: {status}\npriority: {priority}\n\
                 created: {created}\nupdated: {updated}\n{depends}{tags}{fields}---\n"
            ),
        )
        .unwrap();
    }

    let mut env = TestEnv::new();
    let alpha = env.init("alpha");
    let beta = env.init("beta");

    let now = time::OffsetDateTime::now_utc();
    let recent_1h = rfc3339_utc(now - time::Duration::hours(1));
    let recent_24h = rfc3339_utc(now - time::Duration::hours(24));
    let recent_3d = rfc3339_utc(now - time::Duration::days(3));
    let older_10d = rfc3339_utc(now - time::Duration::days(10));

    // Project alpha: open roots, child, Nov 2026 closed/legacy records, recurrences, recent user completion.
    write_record(
        &alpha,
        "alpha-000001",
        "Nov root recently updated",
        "todo",
        2,
        "2026-11-01T00:00:00Z",
        &recent_1h,
        "",
    );
    write_record(
        &alpha,
        "alpha-000002",
        "Oct root updated 24h ago",
        "todo",
        2,
        "2026-10-31T23:59:59Z",
        &recent_24h,
        "",
    );
    write_record(
        &alpha,
        "alpha-000003",
        "Dec child updated 1h ago",
        "todo",
        2,
        "2026-12-01T00:00:00Z",
        &recent_1h,
        "parent: alpha-000002\n",
    );
    write_record(
        &alpha,
        "alpha-000004",
        "Older open root",
        "todo",
        2,
        "2026-10-15T00:00:00Z",
        &recent_3d,
        "",
    );
    write_record(
        &alpha,
        "alpha-000005",
        "Nov done user task",
        "done",
        2,
        "2026-11-10T12:00:00Z",
        "2026-11-20T12:00:00Z",
        "origin: user\ncompleted: 2026-11-20T12:00:00Z\nclosed: 2026-11-20T12:00:00Z\n",
    );
    write_record(
        &alpha,
        "alpha-000006",
        "Nov dropped task",
        "dropped",
        2,
        "2026-11-05T08:00:00Z",
        "2026-11-30T23:59:59Z",
        "closed: 2026-11-30T23:59:59Z\n",
    );
    write_record(
        &alpha,
        "alpha-000007",
        "Legacy done with completed only",
        "done",
        2,
        "2026-10-20T00:00:00Z",
        &recent_1h,
        "completed: 2026-11-18T09:00:00Z\n",
    );
    write_record(
        &alpha,
        "alpha-000008",
        "Legacy done missing both stamps",
        "done",
        2,
        "2026-10-20T00:00:00Z",
        "2026-11-15T12:00:00Z",
        "origin: user\n",
    );
    write_record(
        &alpha,
        "alpha-000009",
        "Legacy dropped missing closed",
        "dropped",
        2,
        "2026-10-20T00:00:00Z",
        "2026-11-15T12:00:00Z",
        "",
    );
    write_record(
        &alpha,
        "alpha-00000b",
        "Due recurrence older than 7d",
        "done",
        2,
        "2026-10-01T00:00:00Z",
        &older_10d,
        &format!(
            "every: 7d\ncompleted: {older_10d}\nclosed: {older_10d}\nlast_done: {older_10d}\n"
        ),
    );
    write_record(
        &alpha,
        "alpha-00000c",
        "Due recurrence completed 3d ago",
        "done",
        2,
        "2026-10-01T00:00:00Z",
        &recent_3d,
        &format!(
            "every: 1d\norigin: agent\ncompleted: {recent_3d}\nclosed: {recent_3d}\nlast_done: {recent_3d}\n"
        ),
    );
    write_record(
        &alpha,
        "alpha-00000d",
        "Undue recurrence older than 7d",
        "done",
        2,
        "2026-10-01T00:00:00Z",
        &older_10d,
        &format!(
            "every: 30d\ncompleted: {older_10d}\nclosed: {older_10d}\nlast_done: {older_10d}\n"
        ),
    );
    write_record(
        &alpha,
        "alpha-00000e",
        "Blocked due recurrence older than 7d",
        "done",
        2,
        "2026-10-01T00:00:00Z",
        &older_10d,
        &format!(
            "every: 7d\ndepends: [alpha-000004]\ncompleted: {older_10d}\nclosed: {older_10d}\nlast_done: {older_10d}\n"
        ),
    );
    write_record(
        &alpha,
        "alpha-00000f",
        "Recent user completion",
        "done",
        2,
        "2026-12-02T00:00:00Z",
        &recent_3d,
        &format!("origin: user\ncompleted: {recent_3d}\nclosed: {recent_3d}\n"),
    );
    write_record(
        &alpha,
        "alpha-000010",
        "Closed at Dec 1 midnight",
        "done",
        2,
        "2026-10-15T00:00:00Z",
        "2026-12-01T00:00:00Z",
        "completed: 2026-12-01T00:00:00Z\nclosed: 2026-12-01T00:00:00Z\n",
    );
    write_record(
        &alpha,
        "alpha-000011",
        "Old user completion updated recently",
        "done",
        2,
        "2026-10-15T00:00:00Z",
        &recent_1h,
        &format!("origin: user\ncompleted: {older_10d}\nclosed: {older_10d}\n"),
    );

    // Project beta: cross-project Nov creation/closure, recent user legacy completion, reopened task.
    write_record(
        &beta,
        "beta-000001",
        "Beta Nov idea",
        "idea",
        3,
        "2026-11-25T15:30:00Z",
        &older_10d,
        "",
    );
    write_record(
        &beta,
        "beta-000002",
        "Beta recent user completion without closed",
        "done",
        1,
        "2026-12-02T00:00:00Z",
        &recent_1h,
        &format!("origin: user\ncompleted: {recent_24h}\n"),
    );
    write_record(
        &beta,
        "beta-000003",
        "Beta recent user drop",
        "dropped",
        2,
        "2026-12-02T00:00:00Z",
        &recent_24h,
        &format!("origin: user\nclosed: {recent_24h}\n"),
    );
    write_record(
        &beta,
        "beta-000004",
        "Beta legacy user done missing stamps",
        "done",
        2,
        "2026-10-15T00:00:00Z",
        &recent_1h,
        "origin: user\n",
    );
    write_record(
        &beta,
        "beta-000005",
        "Beta reopened Nov task",
        "done",
        2,
        "2026-10-20T00:00:00Z",
        "2026-11-15T12:00:00Z",
        "origin: user\ncompleted: 2026-11-15T12:00:00Z\nclosed: 2026-11-15T12:00:00Z\n",
    );
    env.json(&beta, &["edit", "beta-000005", "--status", "todo"]);
    let reopened = env.json(&beta, &["show", "beta-000005"]);
    assert!(reopened["task"]["completed"].is_null());
    assert!(reopened["task"]["closed"].is_null());

    write_record(
        &beta,
        "beta-000006",
        "Beta Nov done task",
        "done",
        2,
        "2026-10-25T00:00:00Z",
        "2026-11-12T00:00:00Z",
        "completed: 2026-11-12T00:00:00Z\nclosed: 2026-11-12T00:00:00Z\n",
    );

    // 1. Tasks created in November 2026 across all projects (explicit statuses include closed).
    assert_eq!(
        search_ids(&env.json(
            &alpha,
            &[
                "list",
                "--all-projects",
                "--date-field",
                "created",
                "--since",
                "2026-11-01",
                "--until",
                "2026-11-30",
                "--status",
                "idea",
                "--status",
                "todo",
                "--status",
                "doing",
                "--status",
                "blocked",
                "--status",
                "shelved",
                "--status",
                "done",
                "--status",
                "dropped",
            ]
        )),
        [
            "alpha-000001",
            "alpha-000005",
            "alpha-000006",
            "beta-000001"
        ]
    );
    // Without --status, --date-field created keeps list's open-only default pool.
    assert_eq!(
        search_ids(&env.json(
            &alpha,
            &[
                "list",
                "--all-projects",
                "--date-field",
                "created",
                "--since",
                "2026-11-01",
                "--until",
                "2026-11-30",
            ]
        )),
        ["alpha-000001", "beta-000001"]
    );

    // 2. Tasks closed (done + dropped) in November 2026 (auto-widens; recovers legacy done via completed).
    assert_eq!(
        search_ids(&env.json(
            &alpha,
            &[
                "list",
                "--all-projects",
                "--date-field",
                "closed",
                "--since",
                "2026-11-01",
                "--until",
                "2026-11-30",
            ]
        )),
        [
            "alpha-000005",
            "alpha-000006",
            "alpha-000007",
            "beta-000006"
        ]
    );

    // 3. Successful completions in the last 7d sliced by origin=user.
    assert_eq!(
        search_ids(&env.json(
            &alpha,
            &[
                "list",
                "--all-projects",
                "--date-field",
                "completed",
                "--since",
                "7d",
                "--origin",
                "user",
            ]
        )),
        ["alpha-00000f", "beta-000002"]
    );

    // 4. Due recurring tasks whose previous completion is older than 7 days.
    assert_eq!(
        list_ids(&env.json(
            &alpha,
            &["ready", "--date-field", "completed", "--until", "7d"]
        )),
        ["alpha-00000b"]
    );

    // 5. Unparented (root) open tasks updated in the last 48 hours.
    assert_eq!(
        search_ids(&env.json(&alpha, &["list", "--parent", "none", "--since", "48h"])),
        ["alpha-000001", "alpha-000002"]
    );

    // 6. What changed in the last 2 hours across the hierarchy (hoists recent child whose parent missed).
    let tree = env.json(&alpha, &["tree", "--since", "2h"]);
    let mut tree_matched = tree_ids(&tree["nodes"]);
    tree_matched.sort();
    assert_eq!(tree_matched, ["alpha-000001", "alpha-000003"]);
    let hoisted = tree["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| node["id"] == "alpha-000003")
        .expect("recent child should be hoisted to root in filtered tree");
    assert_eq!(hoisted["parent"], "alpha-000002");

    // Verify docs/user-guide.md carries every documented retrospective recipe command verbatim.
    let guide = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/user-guide.md"),
    )
    .unwrap();
    for snippet in [
        "tasks list --all-projects --date-field created --since 2026-11-01 --until 2026-11-30 \\\n  --status idea --status todo --status doing --status blocked --status shelved --status done --status dropped",
        "tasks list --all-projects --date-field closed --since 2026-11-01 --until 2026-11-30",
        "tasks list --all-projects --date-field completed --since 7d --origin user",
        "tasks ready --date-field completed --until 7d",
        "tasks list --parent none --since 48h",
        "tasks tree --since 2h",
    ] {
        assert!(
            guide.contains(snippet),
            "docs/user-guide.md missing retrospective recipe command:\n{snippet}"
        );
    }
}
