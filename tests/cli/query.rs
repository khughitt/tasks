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

#[test]
fn focus_global_cut_preserves_exact_forests_and_defaults() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    let day = "2026-01-01";
    let parent = "aa-000001";
    let child = "aa-000002";
    let other = "bb-000001";
    for (dir, id, p, fields) in [
        (&aa, parent, 3, ""),
        (&aa, child, 1, "parent: aa-000001\n"),
        (&bb, other, 1, ""),
        (&bb, "bb-000002", 0, "tags: [hide]\n"),
    ] {
        query_record(dir, id, "Widget", "todo", p, (day, day), fields);
    }
    let scope = ["--all-projects", "--exclude-tag", "hide"];
    let args = [&scope[..], &["--sort", "focus"]].concat();
    let read = |cmd: &[&str], opts: &[&str]| env.json(&aa, &[cmd, &args, opts].concat());
    for (n, expected) in [
        ("1", vec![child]),
        ("2", vec![child, other]),
        ("3", vec![child, other, parent]),
        ("50", vec![child, other, parent]),
    ] {
        let cut = ["-n", n];
        let listed = read(&["list"], &cut);
        assert_eq!(list_ids(&listed), expected);
        assert_eq!(list_ids(&read(&["search", "widget"], &cut)), expected);
        let forest = read(&["tree"], &cut);
        assert_eq!(forest["focus"]["omitted"], 3 - expected.len());
        assert_eq!(listed["focus"], forest["focus"]);
        assert!(forest["nodes"][0]["score"].is_number());
        let mut seen = tree_ids(&forest["nodes"]);
        seen.sort();
        assert_eq!(seen, search_ids(&listed));
        if expected.len() < 3 {
            assert_eq!(forest["nodes"][0]["parent"], parent);
        } else {
            assert!(
                forest["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["id"] == parent && r["children"][0]["id"] == child)
            );
        }
    }
    for cmd in [&["list"][..], &["search", "widget"], &["tree"]] {
        let v = read(cmd, &["--reverse", "-n", "1"]);
        let field = if cmd[0] == "tree" { "nodes" } else { "tasks" };
        assert_eq!(v[field][0]["id"], parent);
        assert_eq!(read(cmd, &[])["focus"]["omitted"], 0);
        let plain = env.json(&aa, cmd);
        assert!(plain.get("focus").is_none() && plain[field][0].get("score").is_none());
        assert!(v["focus"]["coverage"].is_string());
        // The scores tie here, so both orders select the same child.
        let pretty = env.pretty(&aa, &[cmd, &args, &["-n", "1"]].concat());
        assert_eq!(
            pretty,
            env.pretty(&aa, &[cmd, &scope, &["-n", "1"]].concat())
        );
        let full = env.pretty(&aa, &[cmd, &args].concat());
        assert!(
            !full.contains("score:") && !full.contains("omitted"),
            "{full}"
        );
    }
    assert_eq!(
        tree_ids(&env.json(&aa, &["tree", parent, "-n", "1"])["nodes"]),
        [child]
    );
    assert_eq!(
        tree_ids(&env.json(&aa, &["tree", child, "--sort", "focus"])["nodes"]),
        [child]
    );
    assert_eq!(read(&["tree"], &["-n", "0"])["focus"]["omitted"], 3);
}

fn append_visits(dir: &std::path::Path, id: &str, day: &str, count: usize) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join(format!("tasks/{id}.md")))
        .unwrap();
    writeln!(f, "\n## Notes\n\n- {day}T00:00:00Z (main): started").unwrap();
    for i in 0..count {
        let stamp = serde_json::json!({
            "harness_session": format!("codex:00000000-0000-4000-8000-{i:012x}"),
            "harness_session_source": "CODEX_THREAD_ID",
        });
        writeln!(
            f,
            "- {day}T00:00:00Z (main): resumed\n  provenance: {stamp}"
        )
        .unwrap();
    }
}

#[test]
fn focus_tree_orders_siblings_at_every_level() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let day = "2026-01-01";
    let ids = [
        "aa-000001",
        "aa-000002",
        "aa-000003",
        "aa-000004",
        "aa-000005",
        "aa-000006",
    ];
    let [quiet, root, idle, branch, cold, hot] = ids;
    for (pair, parent) in [
        ([quiet, root], None),
        ([idle, branch], Some(root)),
        ([cold, hot], Some(branch)),
    ] {
        let fields = parent.map_or_else(String::new, |p| format!("parent: {p}\n"));
        for (id, priority) in [(pair[0], 0), (pair[1], 4)] {
            query_record(&dir, id, "Widget", "todo", priority, (day, day), &fields);
        }
    }
    // Only a grandchild has visits. Its branch and root must both outrank P0 siblings.
    append_visits(&dir, hot, day, 2);
    for (options, expected) in [
        (&[][..], [root, branch, hot, cold, idle, quiet]),
        (&["--reverse"][..], [quiet, root, idle, branch, cold, hot]),
    ] {
        let args = [&["tree", "--sort", "focus"][..], options].concat();
        let tree = env.json(&dir, &args);
        assert_eq!(tree_ids(&tree["nodes"]), expected);
        let pretty = env.pretty(&dir, &args);
        let shown: Vec<_> = pretty
            .split_whitespace()
            .filter(|s| ids.contains(s))
            .collect();
        assert_eq!(shown, expected, "{pretty}");
    }
    append_visits(&dir, quiet, day, 3);
    let pretty = env.pretty(&dir, &["tree", "--sort", "focus"]);
    assert!(
        pretty.find(quiet).unwrap() < pretty.find(root).unwrap(),
        "{pretty}"
    );
}

#[test]
fn focus_stamped_sessions_beat_priority_after_literal_filtering() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let day = "2026-01-01";
    for (id, title, p, count) in [
        ("aa-000001", "Widget", 0, 0),
        ("aa-000002", "Widget", 4, 1),
        ("aa-000003", "Other", 0, 2),
    ] {
        query_record(&dir, id, title, "todo", p, (day, day), "");
        append_visits(&dir, id, day, count);
    }
    let result = env.json(&dir, &["search", "widget", "--sort", "focus", "-n", "1"]);
    assert_eq!(list_ids(&result), ["aa-000002"]);
    assert_eq!(result["focus"]["omitted"], 1);
    let row = &result["tasks"][0];
    assert_eq!(row["sessions"], 1);
    assert_eq!(row["unstamped"], 1);
    assert!(row["score"].as_f64().unwrap() > 0.0);
    let grouped = env.pretty(
        &dir,
        &["list", "--sort", "focus", "--by-project", "-n", "1"],
    );
    assert!(
        grouped.contains("aa-000003") && !grouped.contains("aa-000002"),
        "{grouped}"
    );
    assert!(
        !grouped.contains("score:") && !grouped.contains("omitted"),
        "{grouped}"
    );
}

#[test]
fn focus_conflicts_with_fixed_orders() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    for cmd in [
        &["list", "--periodic"][..],
        &["list", "--parked"],
        &["list", "--deferred"],
        &["list", "--pending"],
        &["search", "hello", "--ranked"],
        &["tree", "aa-000001", "--deps"],
        &["tree", "aa-000001", "--deps", "--frontier"],
        &["ready"],
        &["prime"],
        &["next"],
    ] {
        let err = env.usage(&dir, &[cmd, &["--sort", "focus"]].concat());
        assert!(err.contains("--sort"), "{err}");
        if cmd.len() > 1 {
            assert!(err.contains("cannot be used"), "{err}");
        }
    }
}

#[test]
fn focus_frontier_cannot_skip_deps() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    let id = id_of(env.json(&dir, &["add", "One"]));
    for option in [&["--sort", "focus"][..], &["--reverse"], &["-n", "0"]] {
        env.usage(&dir, &[&["tree", &id, "--frontier"][..], option].concat());
    }
}

#[test]
fn focus_waiting_on_cannot_skip_parked() {
    let mut env = TestEnv::new();
    let dir = env.init("aa");
    for cmd in [&["list"][..], &["search", "one"]] {
        for option in [&["--sort", "focus"][..], &["--reverse"]] {
            env.usage(&dir, &[cmd, &["--waiting-on", "user"], option].concat());
        }
        env.json(&dir, &[cmd, &["--parked", "--waiting-on", "user"]].concat());
    }
}

fn append_project_notes(dir: &std::path::Path, id: &str, entries: &[(&str, &str, Option<&str>)]) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.join(format!("tasks/{id}.md")))
        .unwrap();
    writeln!(f, "\n## Notes\n").unwrap();
    for (day, text, session) in entries {
        writeln!(f, "- {day}T00:00:00Z (main): {text}").unwrap();
        if let Some(session) = session {
            let stamp = serde_json::json!({
                "harness_session": session,
                "harness_session_source": "CODEX_THREAD_ID",
            });
            writeln!(f, "  provenance: {stamp}").unwrap();
        }
    }
}

#[test]
fn focus_projects_ranking_excludes_retired_unreachable_and_deduplicates_splitting() {
    let mut env = TestEnv::new();
    let indep = env.init("indep");
    let split = env.init("split");
    let unstamp = env.init("unstamp");
    let zero_b = env.init("zerob");
    let zero_a = env.init("zeroa");
    let ret = env.init("ret");
    let gone = env.init("gone");
    let day = "2026-12-20";

    // Two independent sessions on one task each in `indep`.
    query_record(&indep, "indep-000001", "Work 1", "todo", 2, (day, day), "");
    query_record(&indep, "indep-000002", "Work 2", "done", 2, (day, day), "");
    append_project_notes(
        &indep,
        "indep-000001",
        &[(
            day,
            "started",
            Some("codex:00000000-0000-4000-8000-000000000001"),
        )],
    );
    append_project_notes(
        &indep,
        "indep-000002",
        &[(
            day,
            "started",
            Some("codex:00000000-0000-4000-8000-000000000002"),
        )],
    );

    // One session split across five tasks in `split` still counts once.
    let shared_session = Some("codex:00000000-0000-4000-8000-000000000010");
    for i in 1..=5 {
        let id = format!("split-00000{i}");
        query_record(&split, &id, "Split work", "todo", 1, (day, day), "");
        append_project_notes(
            &split,
            &id,
            &[
                (day, "started", shared_session),
                (day, "resumed", shared_session),
            ],
        );
    }

    // Unstamped start contributes no visits or sessions, only unstamped count.
    query_record(
        &unstamp,
        "unstamp-000001",
        "Plain",
        "todo",
        2,
        (day, day),
        "",
    );
    append_project_notes(&unstamp, "unstamp-000001", &[(day, "started", None)]);

    // Zero-visit projects break ties deterministically by canonical prefix.
    query_record(
        &zero_b,
        "zerob-000001",
        "Quiet B",
        "todo",
        0,
        (day, day),
        "",
    );
    query_record(
        &zero_a,
        "zeroa-000001",
        "Quiet A",
        "todo",
        4,
        (day, day),
        "",
    );

    // Retired project with three sessions must be excluded from focus ranking.
    query_record(&ret, "ret-000001", "Archived", "done", 0, (day, day), "");
    append_project_notes(
        &ret,
        "ret-000001",
        &[
            (
                day,
                "started",
                Some("codex:00000000-0000-4000-8000-000000000021"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000022"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000023"),
            ),
        ],
    );
    env.json(&ret, &["retire", "--reason", "done"]);

    // Unreachable project must be excluded with a reachability warning.
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();

    let focused = env.json(&indep, &["projects", "--sort", "focus"]);
    fn prefixes(v: &serde_json::Value) -> Vec<&str> {
        v["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["prefix"].as_str().unwrap())
            .collect()
    }
    assert_eq!(
        prefixes(&focused),
        ["indep", "split", "unstamp", "zeroa", "zerob"],
        "{focused}"
    );
    assert_eq!(focused["focus"]["omitted"], 0);
    assert!(focused["focus"]["coverage"].is_string());
    assert!(
        warnings_of(&focused)
            .iter()
            .any(|w| w.starts_with("project gone at ") && w.ends_with(" is unreachable")),
        "{focused}"
    );
    assert!(
        !warnings_of(&focused).iter().any(|w| w.contains("ret")),
        "{focused}"
    );
    assert_eq!(focused["projects"][0]["sessions"], 2);
    assert_eq!(focused["projects"][1]["sessions"], 1);
    assert_eq!(focused["projects"][2]["sessions"], 0);
    assert_eq!(focused["projects"][2]["unstamped"], 1);
    assert_eq!(focused["projects"][2]["score"].as_f64().unwrap(), 0.0);
    assert!(
        focused["projects"][2]["score"]
            .as_f64()
            .unwrap()
            .is_sign_positive()
    );
    assert!(
        focused["projects"][0]["score"].as_f64().unwrap()
            > focused["projects"][1]["score"].as_f64().unwrap()
    );
    assert_eq!(
        focused["projects"][0]["score"],
        focused["projects"][0]["visits"]
    );

    // Limit cuts eligible projects and reports omitted count.
    let top2 = env.json(&indep, &["projects", "--sort", "focus", "-n", "2"]);
    assert_eq!(prefixes(&top2), ["indep", "split"]);
    assert_eq!(top2["focus"]["omitted"], 3);

    // Reverse flips score and prefix tie-break before limit.
    let rev2 = env.json(
        &indep,
        &["projects", "--sort", "focus", "--reverse", "-n", "2"],
    );
    assert_eq!(prefixes(&rev2), ["zerob", "zeroa"]);
    assert_eq!(rev2["focus"]["omitted"], 3);

    // Zero limit keeps warnings and counts all eligible as omitted.
    let zero = env.json(&indep, &["projects", "--sort", "focus", "-n", "0"]);
    assert!(prefixes(&zero).is_empty());
    assert_eq!(zero["focus"]["omitted"], 5);
    assert!(
        warnings_of(&zero)
            .iter()
            .any(|w| w.starts_with("project gone at "))
    );

    // Limit works independently of sort without adding focus fields.
    let limited_default = env.json(&indep, &["projects", "-n", "2"]);
    assert_eq!(prefixes(&limited_default), ["gone", "indep"]);
    assert!(limited_default.get("focus").is_none());
    assert!(limited_default["projects"][1].get("score").is_none());

    // Default `projects` remains unchanged (includes retired and unreachable, no focus keys).
    let plain = env.json(&indep, &["projects"]);
    assert_eq!(
        prefixes(&plain),
        ["gone", "indep", "ret", "split", "unstamp", "zeroa", "zerob"]
    );
    assert!(plain.get("focus").is_none());
    assert!(plain["projects"][1].get("score").is_none());

    // Pretty output stays compact.
    let pretty = env.pretty(&indep, &["projects", "--sort", "focus", "-n", "2"]);
    assert!(
        pretty.contains("indep") && pretty.contains("split"),
        "{pretty}"
    );
    assert!(
        !pretty.contains("zeroa") && !pretty.contains("score:") && !pretty.contains("omitted"),
        "{pretty}"
    );
}

#[test]
fn top_projects_narrows_list_and_search_before_filtering_and_composes_with_limits() {
    let mut env = TestEnv::new();
    let hot1 = env.init("hota");
    let hot2 = env.init("hotb");
    let cold = env.init("cold");
    let tie_b = env.init("tieb");
    let tie_a = env.init("tiea");
    let ret = env.init("ret");
    let gone = env.init("gone");
    let day = "2026-12-20";

    // hota: 3 independent sessions; 2 parser matches (P2, P3) + 1 non-match.
    query_record(
        &hot1,
        "hota-000001",
        "Parser one",
        "todo",
        2,
        (day, day),
        "",
    );
    query_record(
        &hot1,
        "hota-000002",
        "Parser two",
        "todo",
        3,
        (day, day),
        "",
    );
    query_record(&hot1, "hota-000003", "Unrelated", "todo", 0, (day, day), "");
    append_project_notes(
        &hot1,
        "hota-000001",
        &[
            (
                day,
                "started",
                Some("codex:00000000-0000-4000-8000-000000000101"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000102"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000103"),
            ),
        ],
    );

    // hotb: 2 independent sessions; 2 parser matches (P1, P4).
    query_record(
        &hot2,
        "hotb-000001",
        "Parser alpha",
        "todo",
        1,
        (day, day),
        "",
    );
    query_record(
        &hot2,
        "hotb-000002",
        "Parser beta",
        "todo",
        4,
        (day, day),
        "",
    );
    append_project_notes(
        &hot2,
        "hotb-000001",
        &[
            (
                day,
                "started",
                Some("codex:00000000-0000-4000-8000-000000000201"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000202"),
            ),
        ],
    );

    // cold: 1 session; highest-priority P0 parser match AND unique `onlycold` match.
    query_record(
        &cold,
        "cold-000001",
        "Parser urgent",
        "todo",
        0,
        (day, day),
        "",
    );
    query_record(
        &cold,
        "cold-000002",
        "Onlycold item",
        "todo",
        0,
        (day, day),
        "",
    );
    append_project_notes(
        &cold,
        "cold-000001",
        &[(
            day,
            "started",
            Some("codex:00000000-0000-4000-8000-000000000301"),
        )],
    );

    // tiea / tieb: 0 sessions.
    query_record(&tie_b, "tieb-000001", "Tie B", "todo", 1, (day, day), "");
    query_record(&tie_a, "tiea-000001", "Tie A", "todo", 2, (day, day), "");

    // ret: retired project with 4 sessions; excluded from multi-project scope.
    query_record(
        &ret,
        "ret-000001",
        "Parser retired",
        "done",
        0,
        (day, day),
        "",
    );
    append_project_notes(
        &ret,
        "ret-000001",
        &[
            (
                day,
                "started",
                Some("codex:00000000-0000-4000-8000-000000000401"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000402"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000403"),
            ),
            (
                day,
                "resumed",
                Some("codex:00000000-0000-4000-8000-000000000404"),
            ),
        ],
    );
    env.json(&ret, &["retire", "--reason", "done"]);

    // gone: unreachable.
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();

    // 1. Search with --top-projects 2 -n 3 uses ordinary priority order within top 2 projects.
    let searched = env.json(
        &hot1,
        &[
            "search",
            "parser",
            "--all-projects",
            "--top-projects",
            "2",
            "-n",
            "3",
        ],
    );
    assert_eq!(
        list_ids(&searched),
        ["hotb-000001", "hota-000001", "hota-000002"],
        "{searched}"
    );
    assert_eq!(searched["top_projects"]["limit"], 2);
    assert_eq!(
        searched["top_projects"]["selected"],
        serde_json::json!(["hota", "hotb"])
    );
    assert_eq!(searched["top_projects"]["excluded"], 3);
    assert!(searched["top_projects"]["coverage"].is_string());
    assert!(searched.get("focus").is_none());
    assert!(searched["tasks"][0].get("score").is_none());
    assert!(
        warnings_of(&searched)
            .iter()
            .any(|w| w.starts_with("project gone at ") && w.ends_with(" is unreachable")),
        "{searched}"
    );

    // 2. Adding --sort focus ranks matching tasks by focus and reports omitted tasks separately.
    let both = env.json(
        &hot1,
        &[
            "search",
            "parser",
            "--all-projects",
            "--top-projects",
            "2",
            "--sort",
            "focus",
            "-n",
            "2",
        ],
    );
    assert_eq!(list_ids(&both), ["hota-000001", "hotb-000001"], "{both}");
    assert_eq!(both["top_projects"]["excluded"], 3);
    assert_eq!(both["focus"]["omitted"], 2);
    assert!(both["tasks"][0]["score"].is_number());

    // 3. Do not widen scope when top projects have zero matches.
    let empty = env.json(
        &hot1,
        &[
            "search",
            "onlycold",
            "--all-projects",
            "--top-projects",
            "2",
        ],
    );
    assert!(list_ids(&empty).is_empty(), "{empty}");
    assert_eq!(
        empty["top_projects"]["selected"],
        serde_json::json!(["hota", "hotb"])
    );
    assert_eq!(empty["top_projects"]["excluded"], 3);

    // 4. --by-project groups the same selection without changing membership.
    let grouped = env.pretty(
        &hot1,
        &[
            "search",
            "parser",
            "--all-projects",
            "--top-projects",
            "2",
            "-n",
            "3",
            "--by-project",
        ],
    );
    for id in ["hotb-000001", "hota-000001", "hota-000002"] {
        assert!(grouped.contains(id), "{grouped}");
    }
    assert!(
        !grouped.contains("cold-000001") && !grouped.contains("hotb-000002"),
        "{grouped}"
    );

    // 5. Group boundaries stay respected, with deterministic tie-breaking on prefix.
    env.json(
        &hot1,
        &["group", "set", "sub", "cold", "tieb", "tiea", "gone"],
    );
    let grouped_scope = env.json(&hot1, &["list", "--group", "sub", "--top-projects", "2"]);
    assert_eq!(
        grouped_scope["top_projects"]["selected"],
        serde_json::json!(["cold", "tiea"])
    );
    assert_eq!(grouped_scope["top_projects"]["excluded"], 1);
    assert_eq!(
        list_ids(&grouped_scope),
        ["cold-000001", "cold-000002", "tiea-000001"]
    );
    assert!(
        warnings_of(&grouped_scope)
            .iter()
            .any(|w| w.starts_with("project gone at "))
    );

    // 6. --top-projects 0 selects no projects and reports all eligible as excluded.
    let zero = env.json(&hot1, &["list", "--all-projects", "--top-projects", "0"]);
    assert!(list_ids(&zero).is_empty());
    assert_eq!(zero["top_projects"]["selected"], serde_json::json!([]));
    assert_eq!(zero["top_projects"]["excluded"], 5);

    // 7. Special modes (--parked, --pending, --ranked) honour the narrowed scope and coverage.
    write_park(
        &env,
        "hota",
        "hota-000001",
        "agent-a",
        "agent",
        hot1.to_str().unwrap(),
    );
    write_park(
        &env,
        "cold",
        "cold-000001",
        "agent-a",
        "agent",
        cold.to_str().unwrap(),
    );
    let parked = env.json(
        &hot1,
        &["list", "--all-projects", "--parked", "--top-projects", "1"],
    );
    assert_eq!(list_ids(&parked), ["hota-000001"]);
    assert_eq!(parked["top_projects"]["excluded"], 4);

    env.json(
        &hot1,
        &[
            "decision",
            "open",
            "hota-000001",
            "--kind",
            "question",
            "--origin",
            "workflow",
            "--text",
            "Hot question?",
        ],
    );
    env.json(
        &cold,
        &[
            "decision",
            "open",
            "cold-000001",
            "--kind",
            "question",
            "--origin",
            "workflow",
            "--text",
            "Cold question?",
        ],
    );
    let pending = env.json(
        &hot1,
        &["list", "--all-projects", "--pending", "--top-projects", "1"],
    );
    assert_eq!(pending["items"].as_array().unwrap().len(), 1);
    assert_eq!(pending["items"][0]["task"]["id"], "hota-000001");
    assert_eq!(pending["coverage"]["complete"], false);
    assert_eq!(
        pending["coverage"]["unavailable_projects"],
        serde_json::json!(["gone"]),
        "excluded reachable projects must not be reported as unavailable: {pending}"
    );
    assert_eq!(pending["top_projects"]["excluded"], 4);

    let ranked = env.json(
        &hot1,
        &[
            "search",
            "parser",
            "--ranked",
            "--all-projects",
            "--top-projects",
            "2",
        ],
    );
    let ranked_ids = list_ids(&ranked);
    assert!(!ranked_ids.is_empty());
    assert!(
        ranked_ids.iter().all(|id| !id.starts_with("cold-")),
        "{ranked}"
    );
    assert_eq!(ranked["top_projects"]["excluded"], 3);

    // 8. Defaults stay unchanged without --top-projects.
    let plain = env.json(&hot1, &["list", "--all-projects"]);
    assert!(plain.get("top_projects").is_none());
    assert!(list_ids(&plain).contains(&"cold-000001".to_string()));
}

#[test]
fn top_projects_refuses_single_project_and_explicit_project_list_scopes() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    env.init("bb");
    for args in [
        &["list", "--top-projects", "2"][..],
        &["list", "--project", "aa", "--top-projects", "2"],
        &["search", "hello", "--top-projects", "2"],
        &["search", "hello", "--project", "aa", "--top-projects", "2"],
        &[
            "search",
            "hello",
            "--projects",
            "aa,bb",
            "--top-projects",
            "1",
        ],
    ] {
        let err = env.usage(&aa, args);
        assert!(
            !err.contains("unexpected argument"),
            "option must be recognized and refused for scope, not unknown: {args:?}: {err}"
        );
        assert!(
            err.contains("required arguments") || err.contains("cannot be used"),
            "{args:?}: {err}"
        );
    }
}

/// `--plan` and `--ref` intersect with the text and field filters in each pool, and a
/// pending limit counts decisions rather than the tasks that own them.
#[test]
fn query_filters_combine_links_text_and_fields_in_every_list_pool() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let (tag, plan) = ("tags: [cli]\n", "plan: docs/plans/a.md\n");
    let brief = "\n## References\n\n- brief (input): docs/notes/a.md — brief\n";
    for (id, title, priority, fields, refs) in [
        ("sci-000001", "Widget one", 1, [tag, plan].concat(), brief),
        ("sci-000002", "Widget two", 2, [tag, plan].concat(), brief),
        ("sci-000003", "Widget no plan", 0, tag.into(), brief),
        ("sci-000004", "Widget no ref", 0, [tag, plan].concat(), ""),
        ("sci-000005", "Widget no tag", 0, plan.into(), brief),
        ("sci-000006", "Other", 0, [tag, plan].concat(), brief),
    ] {
        let day = ("2026-12-08", "2026-12-08");
        query_record(&dir, id, title, "todo", priority, day, &fields);
        let path = dir.join(format!("tasks/{id}.md"));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, text + refs).unwrap();
        env.json(
            &dir,
            &[
                "decision", "open", id, "--kind", "question", "--origin", "workflow", "--text",
                "Which?",
            ],
        );
        write_park(&env, "sci", id, "agent-a", "agent", dir.to_str().unwrap());
    }
    env.json(
        &dir,
        &[
            "decision",
            "open",
            "sci-000001",
            "--kind",
            "question",
            "--origin",
            "workflow",
            "--text",
            "And then?",
        ],
    );
    write_park(
        &env,
        "sci",
        "sci-ffffff",
        "agent-a",
        "agent",
        dir.to_str().unwrap(),
    );

    let links = ["--plan", "docs/plans/a.md", "--ref", "docs/notes/a.md"];
    let combined = [&["search", "widget", "--tag", "cli"][..], &links].concat();
    let matching = ["sci-000001", "sci-000002"];
    assert_eq!(list_ids(&env.json(&dir, &combined)), matching);
    let mut parked = list_ids(&env.json(&dir, &[&combined[..], &["--parked"]].concat()));
    parked.sort();
    assert_eq!(parked, matching);
    let owners = |extra: &[&str]| -> Vec<String> {
        env.json(&dir, &[&combined[..], &["--pending"], extra].concat())["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["task"]["id"].as_str().unwrap().to_string())
            .collect()
    };
    let mut all = owners(&[]);
    assert_eq!(owners(&["-n", "2"]), all[..2]);
    all.sort();
    assert_eq!(all, ["sci-000001", "sci-000001", "sci-000002"]);

    // A park without a record survives only where nothing asks about the record.
    let unresolved = |args: &[&str]| {
        list_ids(&env.json(&dir, &[&["list", "--parked"], args].concat()))
            .contains(&"sci-ffffff".to_string())
    };
    assert!(unresolved(&[]));
    assert!(!unresolved(&links[..2]));
    assert!(!unresolved(&links[2..]));
    assert!(!unresolved(&["--tag", "cli"]));
}

/// The pickers apply the field filter before they look at dependencies or parks, so a
/// filtered-out task neither appears nor explains why it would not.
#[test]
fn query_filters_reach_pickers_before_their_omission_warnings() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let day = ("2026-12-08", "2026-12-08");
    for (id, fields) in [
        ("sci-000001", "tags: [cli]\n"),
        ("sci-000002", "tags: [cli]\n"),
        ("sci-000003", "tags: [cli]\ndepends: [gone-000001]\n"),
        ("sci-000004", "depends: [gone-000002]\n"),
        ("sci-000005", "parent: sci-000007\n"),
        ("sci-000006", "tags: [cli]\n"),
        ("sci-000007", ""),
    ] {
        query_record(&dir, id, id, "todo", 2, day, fields);
    }
    let worktree = dir.to_str().unwrap();
    for (id, party) in [
        ("sci-000002", "agent"),
        ("sci-000005", "agent"),
        ("sci-000006", "user"),
    ] {
        write_park(&env, "sci", id, "agent-a", party, worktree);
    }

    let ready = env.json(&dir, &["ready", "--tag", "cli"]);
    assert_eq!(list_ids(&ready), ["sci-000001", "sci-000002"]);
    let warnings = warnings_of(&ready);
    let names = |id: &str| warnings.iter().any(|warning| warning.contains(id));
    assert!(names("gone-000001") && names("sci-000006"), "{warnings:?}");
    assert!(
        !names("gone-000002") && !names("sci-000005"),
        "{warnings:?}"
    );

    let next = env.json(&dir, &["next"]);
    assert_eq!(next["next"]["task"]["id"], "sci-000002", "{next}");
    let under = env.json(&dir, &["next", "--under", "sci-000007"]);
    assert_eq!(under["next"]["task"]["id"], "sci-000005", "{under}");
}
