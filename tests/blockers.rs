//! `tasks blockers`: the ranked downstream-impact read
//! (docs/task-model.md). Every fixture runs under TestEnv's
//! isolated environment; git runs only through `common::git_fixture`.

mod common;
use common::{TestEnv, id_of, isolated_worktree, write_claim, write_claim_in_view};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn add(env: &TestEnv, dir: &Path, title: &str, extra: &[&str]) -> String {
    let mut args = vec!["add", title];
    args.extend_from_slice(extra);
    id_of(env.json(dir, &args))
}

fn blockers(env: &TestEnv, dir: &Path, extra: &[&str]) -> Value {
    let mut args = vec!["blockers"];
    args.extend_from_slice(extra);
    env.json(dir, &args)
}

fn row<'a>(out: &'a Value, id: &str) -> &'a Value {
    out["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("no row for {id}: {out}"))
}

fn has_row(out: &Value, id: &str) -> bool {
    out["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["id"] == id)
}

fn pretty_row(text: &str, id: &str) -> String {
    let mut lines = text
        .lines()
        .skip_while(|line| line.split_whitespace().nth(1) != Some(id));
    let heading = lines
        .next()
        .unwrap_or_else(|| panic!("no row for {id}: {text}"));
    std::iter::once(heading)
        .chain(lines.take_while(|line| {
            !line.is_empty()
                && !line
                    .split_whitespace()
                    .next()
                    .is_some_and(|rank| rank.parse::<usize>().is_ok())
        }))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `--pretty blockers` stdout and stderr, at `COLUMNS` when given.
fn pretty_run(env: &TestEnv, dir: &Path, args: &[&str], columns: Option<&str>) -> (String, String) {
    let mut all = vec!["--pretty", "blockers"];
    all.extend_from_slice(args);
    let mut cmd = env.cmd(dir);
    if let Some(columns) = columns {
        cmd.env("COLUMNS", columns);
    }
    let out = cmd.args(&all).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not an array: {value}"))
        .iter()
        .map(|item| item.as_str().unwrap().to_string())
        .collect()
}

fn sorted(ids: &[&str]) -> Vec<String> {
    let mut ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    ids.sort();
    ids
}

fn warns(out: &Value, needle: &str) -> bool {
    out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains(needle))
}

/// direct work, transitive work, direct goals, transitive goals, cleared, own open, own ?
fn counts(row: &Value) -> [u64; 7] {
    [
        "direct_work_count",
        "transitive_work_count",
        "direct_goal_count",
        "transitive_goal_count",
        "dependencies_cleared_direct_count",
        "unmet_dependency_count",
        "unresolved_dependency_count",
    ]
    .map(|key| {
        row[key]
            .as_u64()
            .unwrap_or_else(|| panic!("{key} missing: {row}"))
    })
}

/// Every file under each root, by path, with its bytes.
fn snapshot(roots: &[&Path]) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut pending: Vec<PathBuf> = roots.iter().map(|root| root.to_path_buf()).collect();
    while let Some(path) = pending.pop() {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            for entry in std::fs::read_dir(&path).unwrap() {
                pending.push(entry.unwrap().path());
            }
        } else {
            files.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    files
}

#[test]
fn blockers_cli_surface_and_limits() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let help = env.cmd(&sci).args(["blockers", "--help"]).output().unwrap();
    assert!(help.status.success(), "{help:?}");
    let help = String::from_utf8(help.stdout).unwrap();
    for limit in ["blocking since", "confirmed scope passes", "unavailable"] {
        assert!(help.contains(limit), "{limit}: {help}");
    }

    // An empty graph keeps every collection and an explicit zero.
    let out = blockers(&env, &sci, &[]);
    for (key, want) in [("total", 0), ("shown", 0), ("omitted", 0), ("limit", 20)] {
        assert_eq!(out[key], want, "{key}: {out}");
    }
    for key in ["blockers", "unresolved", "cycles"] {
        assert_eq!(out[key], serde_json::json!([]), "{key}: {out}");
    }
    assert_eq!(out["coverage"]["mode"], "local");
    assert_eq!(strings(&out["coverage"]["requested_projects"]), ["sci"]);
    assert_eq!(strings(&out["coverage"]["scanned_projects"]), ["sci"]);
    assert_eq!(out["coverage"]["complete"], true);

    for n in 0..22 {
        let blocker = add(&env, &sci, &format!("Blocker {n}"), &["-p", "2"]);
        add(
            &env,
            &sci,
            &format!("Consumer {n}"),
            &["--depends", &blocker],
        );
    }
    let out = blockers(&env, &sci, &[]);
    assert_eq!(
        (&out["total"], &out["shown"], &out["omitted"], &out["limit"]),
        (&22.into(), &20.into(), &2.into(), &20.into()),
        "{out}"
    );
    let ranks: Vec<u64> = out["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["rank"].as_u64().unwrap())
        .collect();
    assert_eq!(ranks, (1..=20).collect::<Vec<u64>>());

    // -n 0 keeps the totals, coverage and diagnostics; a limit past the total shows all.
    let none = blockers(&env, &sci, &["-n", "0"]);
    assert_eq!(none["blockers"], serde_json::json!([]));
    assert_eq!((&none["total"], &none["omitted"]), (&22.into(), &22.into()));
    assert!(none["coverage"]["complete"].as_bool().unwrap());
    let all = blockers(&env, &sci, &["--limit", "50"]);
    assert_eq!((&all["shown"], &all["omitted"]), (&22.into(), &0.into()));
    assert_eq!(all["limit"], 50);

    // No undocumented filters or sorts; negative and non-integer limits are usage errors;
    // the scope flags keep their existing conflicts and errors.
    for args in [
        &["blockers", "-n", "-1"][..],
        &["blockers", "--limit", "x"],
        &["blockers", "--status", "todo"],
        &["blockers", "--sort", "impact"],
        &["blockers", "--project", "sci", "--all-projects"],
        &["blockers", "--group", "g", "--project", "sci"],
    ] {
        env.usage(&sci, args);
    }
    assert_eq!(
        env.fail(&sci, &["blockers", "--group", "nope"]),
        "unknown_group"
    );
}

#[test]
fn blockers_scopes_and_read_only() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let bb = env.init("bb");
    // The spec's verification table, plus a lane the bb side depends on.
    let b = add(&env, &aa, "B", &["-p", "2"]);
    let x = add(&env, &aa, "X", &["-p", "2"]);
    let l = add(&env, &aa, "L", &["-p", "3", "--depends", &b]);
    let g = add(&env, &aa, "G", &["-p", "0", "--depends", &b]);
    let child = add(&env, &aa, "G child", &["--parent", &g]);
    env.json(&aa, &["done", &child, "closed child"]);
    let lane = add(&env, &aa, "Lane", &["--lane", "-p", "2"]);
    let r = add(&env, &bb, "R", &["-p", "1", "--depends", &b]);
    add(
        &env,
        &bb,
        "D",
        &["-p", "1", "--depends", &l, "--depends", &r],
    );
    add(
        &env,
        &bb,
        "M",
        &["-p", "2", "--depends", &b, "--depends", &x],
    );
    add(&env, &bb, "H", &["-p", "0", "--depends", &b]);
    add(&env, &bb, "Q", &["--depends", &lane]);
    env.json(&bb, &["group", "set", "both", "aa", "bb"]);

    let owned = [
        aa.join("tasks"),
        bb.join("tasks"),
        env.home.path().to_path_buf(),
    ];
    let owned: Vec<&Path> = owned.iter().map(PathBuf::as_path).collect();
    let before = snapshot(&owned);

    // Local bb: B, L, X and the lane are foreign boundary rows; only L has dependencies.
    let local = blockers(&env, &bb, &[]);
    let coverage = &local["coverage"];
    assert_eq!(coverage["mode"], "local");
    assert_eq!(strings(&coverage["requested_projects"]), ["bb"]);
    assert_eq!(
        strings(&coverage["boundary_targets"]),
        sorted(&[&b, &l, &x, &lane])
    );
    assert_eq!(
        strings(&coverage["unfollowed_targets"]),
        std::slice::from_ref(&l)
    );
    assert_eq!(coverage["complete"], false);
    assert_eq!(counts(row(&local, &b)), [3, 4, 0, 0, 2, 0, 0]);
    assert_eq!(row(&local, &b)["goal"], Value::Null);
    assert_eq!(row(&local, &lane)["goal"], true);
    assert!(warns(&local, "partial") && warns(&local, &l), "{local}");
    let none = blockers(&env, &bb, &["-n", "0"]);
    assert_eq!(none["coverage"], local["coverage"]);
    assert_eq!(none["unresolved"], local["unresolved"]);
    assert!(warns(&none, "partial"), "{none}");

    // --project reads the registered root of another project; groups and all-projects
    // restore the whole diamond.
    let project = blockers(&env, &bb, &["--project", "aa"]);
    assert_eq!(project["coverage"]["mode"], "project");
    assert_eq!(strings(&project["coverage"]["requested_projects"]), ["aa"]);
    assert_eq!(counts(row(&project, &b)), [1, 1, 1, 1, 1, 0, 0]);
    assert_eq!(project["coverage"]["complete"], true);
    for (args, mode) in [
        (&["--group", "both"][..], "group"),
        (&["--all-projects"], "all_projects"),
    ] {
        let wide = blockers(&env, &bb, args);
        assert_eq!(wide["coverage"]["mode"], mode);
        assert_eq!(strings(&wide["coverage"]["scanned_projects"]), ["aa", "bb"]);
        assert_eq!(wide["coverage"]["complete"], true, "{wide}");
        assert_eq!(counts(row(&wide, &b)), [4, 5, 1, 1, 3, 0, 0]);
        assert_eq!(row(&wide, &b)["rank"], 1);
        assert_eq!(row(&wide, &b)["goal"], false);
    }
    assert_eq!(snapshot(&owned), before, "blockers must write nothing");

    // A local worktree read keeps the worktree's copy; --project reads the registered one.
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("aa-tree");
    isolated_worktree(&env, &aa, &tree);
    env.json(&tree, &["done", &b, "closed in the worktree"]);
    assert!(!has_row(&blockers(&env, &tree, &[]), &b));
    assert!(has_row(&blockers(&env, &tree, &["--project", "aa"]), &b));

    // An unregistered target is a diagnostic, an unreachable project a partial scan.
    let cc = env.init("cc");
    let gone = add(&env, &cc, "Gone", &[]);
    let waits = add(&env, &bb, "Waits on gone", &["--depends", &gone]);
    env.json(&bb, &["unregister", "cc"]);
    let dd = env.init("dd");
    std::fs::remove_dir_all(&dd).unwrap();
    let wide = blockers(&env, &bb, &["--all-projects"]);
    assert_eq!(strings(&wide["coverage"]["unreachable_projects"]), ["dd"]);
    assert!(strings(&wide["coverage"]["requested_projects"]).contains(&"dd".to_string()));
    assert_eq!(wide["coverage"]["complete"], false);
    assert!(!has_row(&wide, &gone));
    let diagnostic = wide["unresolved"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["dependent"] == waits)
        .unwrap_or_else(|| panic!("{wide}"));
    assert_eq!(diagnostic["reference"], gone);
    assert_eq!(diagnostic["reason"], "unresolved");
    assert!(warns(&wide, "unreachable"), "{wide}");

    // Malformed stores, records and configs are typed failures, never a partial report.
    let store = env.claim_store("bb");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "not toml = [").unwrap();
    assert_eq!(env.fail(&bb, &["blockers"]), "config");
    std::fs::remove_file(&store).unwrap();
    std::fs::write(bb.join(format!("tasks/{r}.md")), "not a task\n").unwrap();
    assert_eq!(env.fail(&bb, &["blockers"]), "parse");
    std::fs::write(aa.join("tasks/.config.toml"), "not toml = [").unwrap();
    assert_eq!(env.fail(&aa, &["blockers"]), "config");
}

#[test]
fn blockers_attention_claims_and_resources() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let config = sci.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[needs.paid-calls]\nmeaning = \"spends money on a provider\"\n");
    std::fs::write(&config, text).unwrap();
    let blocker_of = |title: &str, extra: &[&str]| {
        let id = add(&env, &sci, title, extra);
        add(
            &env,
            &sci,
            &format!("Consumer of {title}"),
            &["--depends", &id],
        );
        id
    };

    // A prose-only approval gate is unknown; an explicit user park says so, rank unchanged.
    let gate = blocker_of(
        "Prepare bounded calls",
        &[
            "-p",
            "2",
            "-b",
            "Needs approval before any paid call is made.",
        ],
    );
    let before = blockers(&env, &sci, &[]);
    let unparked = row(&before, &gate);
    assert_eq!(unparked["attention"], "unknown");
    assert!(unparked.get("park").is_none() && unparked.get("claim").is_none());
    assert_eq!(unparked["awaiting_user"], false);
    assert_eq!(unparked["task_needs"], serde_json::json!([]));
    let step = "Obtain authorization for the prepared bounded calls";
    env.json(
        &sci,
        &[
            "park",
            &gate,
            step,
            "--waiting-on",
            "user",
            "--reason",
            "approval",
            "--decision-kind",
            "approval",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Authorize prepared bounded calls?",
            "--artifact-path",
            "docs/plans/calls.md",
            "--artifact-sha256",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ],
    );
    let after = blockers(&env, &sci, &[]);
    let parked = row(&after, &gate);
    assert_eq!(parked["attention"], "user");
    assert_eq!(parked["awaiting_user"], true);
    assert_eq!(parked["park"]["waiting_on"], "user");
    assert_eq!(parked["park"]["reason"], "approval");
    assert_eq!(parked["park"]["next_step"], step);
    assert_eq!(parked["rank"], unparked["rank"]);
    assert_eq!(counts(parked), counts(unparked));
    assert!(
        after["park_evidence"]["host"]
            .as_str()
            .is_some_and(|h| !h.is_empty())
    );
    assert_eq!(after["park_evidence"]["scope"], "host_local");

    // Another host's store has no park, while the linked durable approval keeps attention = user.
    let elsewhere = tempfile::tempdir().unwrap();
    let out = env
        .cmd(&sci)
        .env("XDG_STATE_HOME", elsewhere.path())
        .args(["blockers"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let other: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(row(&other, &gate)["attention"], "user");
    assert_eq!(row(&other, &gate)["awaiting_user"], true);
    assert!(row(&other, &gate).get("park").is_none());

    // A declared need names a resource, not an approval; a park's host requirement is a
    // separate field beside it.
    let needy = blocker_of("Needs money", &["--need", "paid-calls"]);
    let out = blockers(&env, &sci, &[]);
    assert_eq!(row(&out, &needy)["attention"], "unknown");
    assert_eq!(strings(&row(&out, &needy)["task_needs"]), ["paid-calls"]);
    env.json(
        &sci,
        &[
            "park",
            &needy,
            "run it overnight",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
            "--require",
            "idle",
            "--require",
            "tty",
        ],
    );
    let out = blockers(&env, &sci, &[]);
    assert_eq!(strings(&row(&out, &needy)["task_needs"]), ["paid-calls"]);
    assert_eq!(row(&out, &needy)["park"]["conditions"]["display"], "tty");
    assert_eq!(row(&out, &needy)["attention"], "user");

    // A reviewed idea waiting on the user is user attention without a park; an ordinary
    // todo cannot carry that marker through a valid write.
    let idea = blocker_of("Idea waiting on the user", &["--status", "idea"]);
    env.json(
        &sci,
        &[
            "note",
            &idea,
            "asked the user",
            "--reviewed",
            "--awaiting-user",
        ],
    );
    let out = blockers(&env, &sci, &[]);
    assert_eq!(row(&out, &idea)["attention"], "user");
    assert_eq!(row(&out, &idea)["awaiting_user"], true);
    assert!(row(&out, &idea).get("park").is_none());
    assert_eq!(
        env.fail(&sci, &["note", &gate, "x", "--reviewed", "--awaiting-user"]),
        "validation"
    );

    // A park waiting on an agent is evidence, not authorization.
    let handed = blocker_of("Handed to an agent", &[]);
    env.json(&sci, &["park", &handed, "pick it up"]);
    let out = blockers(&env, &sci, &[]);
    assert_eq!(row(&out, &handed)["attention"], "unknown");
    assert_eq!(row(&out, &handed)["park"]["waiting_on"], "agent");

    // Held claims are shown, with uncertainty; stale ones are omitted.
    let live = blocker_of("Held live", &[]);
    let unsure = blocker_of("Held unverifiable", &[]);
    let stale = blocker_of("Held stale", &[]);
    write_claim(&env, "sci", &live, "live-session", true);
    write_claim_in_view(&env, "sci", &unsure, "far-session", "0:1");
    write_claim(&env, "sci", &stale, "dead-session", false);
    let out = blockers(&env, &sci, &[]);
    assert_eq!(row(&out, &live)["claim"]["session"], "live-session");
    assert!(row(&out, &live)["claim"].get("unverified").is_none());
    assert_eq!(row(&out, &unsure)["claim"]["live"], true);
    assert!(row(&out, &unsure)["claim"]["unverified"].is_string());
    assert!(row(&out, &stale).get("claim").is_none());
    for id in [&live, &unsure, &stale] {
        assert_eq!(row(&out, id)["attention"], "unknown");
        assert_eq!(counts(row(&out, id))[0], 1);
    }
}

#[test]
fn blockers_pretty_contract_and_existing_reads() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let config = sci.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("color = \"#00d7ff\"\n{text}")).unwrap();
    let title = "Ünïcode blocker — 長いタイトル with a deliberately long title that has to wrap \
                 across several lines in a narrow terminal";
    // add refuses titles over 48 cells; a record written before that limit keeps one.
    let blocker = add(&env, &sci, "Legacy title fixture", &["-p", "1"]);
    let path = sci.join(format!("tasks/{blocker}.md"));
    let record = std::fs::read_to_string(&path)
        .unwrap()
        .replace("title: Legacy title fixture", &format!("title: {title}"));
    std::fs::write(&path, record).unwrap();
    let mut consumers = Vec::new();
    for name in ["shelved", "user-held", "claimed", "deferred"] {
        let mut extra = vec!["--depends", blocker.as_str()];
        if name == "deferred" {
            extra.extend(["--defer", "30d"]);
        }
        consumers.push(add(&env, &sci, &format!("Consumer {name}"), &extra));
    }
    env.json(&sci, &["shelve", &consumers[0], "--defer", "30d", "later"]);
    env.json(
        &sci,
        &["park", &consumers[1], "ask", "--waiting-on", "user"],
    );
    write_claim(&env, "sci", &consumers[2], "holder", true);

    let ready = env.json(&sci, &["ready"]);
    let next = env.json(&sci, &["next"]);
    let out = blockers(&env, &sci, &[]);
    assert_eq!(env.json(&sci, &["ready"]), ready);
    assert_eq!(env.json(&sci, &["next"]), next);

    // Relief counts all four, though none of them is ready; the committed counts leave
    // the shelf out.
    let top = row(&out, &blocker);
    assert_eq!(counts(top), [4, 4, 0, 0, 4, 0, 0]);
    assert_eq!(top["transitive_committed_count"], 3);
    assert_eq!(top["committed_cleared_count"], 3);
    assert_eq!(top["top_waiting_priority"], 2);
    assert!(top.get("counted_through").is_none());
    let ready_ids: Vec<&str> = ready["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(consumers.iter().all(|id| !ready_ids.contains(&id.as_str())));
    let map = serde_json::json!({"idea": 0, "todo": 3, "doing": 0, "blocked": 0, "shelved": 1});
    assert_eq!(top["direct_work_by_status"], map);
    assert_eq!(top["transitive_work_by_status"], map);

    // The JSON contract: exact top-level keys, every row key, optional ones omitted.
    let mut keys: Vec<&str> = out
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "blockers",
            "coverage",
            "cycles",
            "folded",
            "goal_detection",
            "limit",
            "observed_at",
            "omitted",
            "park_evidence",
            "ranking",
            "roots",
            "shown",
            "total",
            "unresolved",
            "warnings"
        ]
    );
    assert_eq!(out["goal_detection"], "structural_only");
    assert_eq!(
        out["ranking"],
        "root,transitive_committed,committed_cleared,top_waiting_priority,priority,created,id"
    );
    assert_eq!((&out["roots"], &out["folded"]), (&1.into(), &0.into()));
    let mut row_keys: Vec<&str> = top
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    row_keys.sort();
    assert_eq!(
        row_keys,
        [
            "activity",
            "attention",
            "awaiting_user",
            "committed_cleared_count",
            "cycle",
            "dependencies_cleared_direct_count",
            "direct_examples",
            "direct_goal_count",
            "direct_work_by_status",
            "direct_work_count",
            "goal",
            "id",
            "priority",
            "rank",
            "status",
            "task_needs",
            "title",
            "top_waiting_priority",
            "transitive_committed_count",
            "transitive_goal_count",
            "transitive_work_by_status",
            "transitive_work_count",
            "unmet_dependency_count",
            "unresolved_dependency_count"
        ]
    );
    let mut examples = consumers.clone();
    examples.sort();
    assert_eq!(strings(&top["direct_examples"]), examples[..3]);
    assert!(warns(&out, "history"), "{out}");

    // Pretty: one line per root with complete IDs and counts at every width, titles
    // clipped to the terminal, labelled columns whatever --headers says, and a footer that
    // counts, explains and scopes the table.
    let run = |args: &[&str], columns: Option<&str>| pretty_run(&env, &sci, args, columns);
    let pretty = |args: &[&str], columns: &str| pretty_run(&env, &sci, args, Some(columns)).0;
    for columns in ["120", "60"] {
        for headers in [&["--headers"][..], &["--no-headers"], &[]] {
            let mut args = headers.to_vec();
            args.extend(["--color", "never"]);
            let text = pretty(&args, columns);
            let line = pretty_row(&text, &blocker);
            assert_eq!(line.lines().count(), 1, "{text}");
            let cells: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(
                cells[..8],
                ["1", blocker.as_str(), "P1", "todo", "3", "3", "-", "P2"],
                "{text}"
            );
            assert!(line.contains("Ünïcode"), "{text}");
            if columns == "60" {
                assert!(line.ends_with('…'), "{text}");
            }
            let header = text
                .lines()
                .next()
                .unwrap()
                .split_whitespace()
                .collect::<Vec<_>>();
            assert_eq!(
                header,
                [
                    "#", "id", "P", "state", "work", "clears", "ideas", "top", "title"
                ],
                "{text}"
            );
            for footer in [
                "1 of 1 root blocker, ranked by work",
                "clears: those it alone still holds",
                "dependents in sci; coverage complete",
                "parks and claims from",
                "time blocked not measured yet",
            ] {
                assert!(text.contains(footer), "{footer}: {text}");
            }
            let width: usize = columns.parse().unwrap();
            assert!(
                text.lines().all(|line| line.chars().count() <= width),
                "{text}"
            );
        }
    }
    assert!(pretty(&["--color", "always"], "120").contains("\u{1b}["));
    assert!(!pretty(&["--color", "never"], "120").contains("\u{1b}["));
    // Piped without a width, a title stays whole for line-oriented tools.
    let (piped, stderr) = run(&["--color", "never"], None);
    assert!(piped.contains(title), "{piped}");
    // The footer restates the history gap; pretty warnings do not repeat it, JSON keeps it.
    assert!(!stderr.contains("history"), "{stderr}");

    // One state word per row, most pressing first: a user park, an agent park, a reviewed
    // idea awaiting the user, a hand-seeded cycle (the CLI refuses one), a future deferral,
    // a held claim; a chained blocker folds into the root it waits on.
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[needs.paid-calls]\nmeaning = \"spends money on a provider\"\n");
    std::fs::write(&config, text).unwrap();
    let blocker_of = |title: &str, extra: &[&str]| {
        let id = add(&env, &sci, title, extra);
        add(
            &env,
            &sci,
            &format!("Consumer of {title}"),
            &["--depends", &id],
        );
        id
    };
    let quiet = blocker_of("Quiet run", &["--need", "paid-calls"]);
    env.json(
        &sci,
        &[
            "park",
            &quiet,
            "run it overnight",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "5",
            "--require",
            "idle",
            "--require",
            "tty",
        ],
    );
    let handed = blocker_of("Handed over", &[]);
    env.json(&sci, &["park", &handed, "pick it up"]);
    let idea = blocker_of("Waiting idea", &["--status", "idea"]);
    env.json(
        &sci,
        &[
            "note",
            &idea,
            "asked the user",
            "--reviewed",
            "--awaiting-user",
        ],
    );
    let later = blocker_of("Later", &["--defer", "30d"]);
    let first = add(&env, &sci, "Cycle first", &[]);
    let second = add(&env, &sci, "Cycle second", &["--depends", &first]);
    let record = sci.join(format!("tasks/{first}.md"));
    let seeded = std::fs::read_to_string(&record)
        .unwrap()
        .replace("depends: []", &format!("depends: [{second}]"));
    std::fs::write(&record, seeded).unwrap();
    let claimed = add(&env, &sci, "Held blocker", &[]);
    add(&env, &sci, "Waits on held", &["--depends", &claimed]);
    write_claim_in_view(&env, "sci", &claimed, "far-session", "0:1");
    let chained = blocker_of("Chained", &["--depends", &handed]);
    let text = pretty(&["--color", "never"], "120");
    for (id, state) in [
        (&quiet, "user"),
        (&handed, "parked"),
        (&idea, "user"),
        (&first, "cycle"),
        (&second, "cycle"),
        (&later, "deferred"),
        (&claimed, "claimed"),
    ] {
        let line = pretty_row(&text, id);
        assert_eq!(line.split_whitespace().nth(3), Some(state), "{text}");
    }
    let out = blockers(&env, &sci, &[]);
    assert_eq!(
        strings(&row(&out, &chained)["counted_through"]),
        std::slice::from_ref(&handed)
    );
    assert!(!text.contains(&chained), "{text}");
    assert_eq!(out["folded"], 1);
    assert!(
        text.contains("root blockers, ranked by work; 1 more waits on a root blocker"),
        "{text}"
    );
    assert!(text.contains("cycles (1):"), "{text}");
    assert!(
        text.lines().all(|line| line.chars().count() <= 120),
        "{text}"
    );

    // A cut path is partial even at -n 0: the footer says why, and the long list of cut
    // paths stays in JSON warnings, out of the pretty warnings section.
    let other = env.init("fam");
    let run = |args: &[&str], columns: Option<&str>| pretty_run(&env, &sci, args, columns);
    let pretty = |args: &[&str], columns: &str| pretty_run(&env, &sci, args, Some(columns)).0;
    let foreign_dep = add(&env, &other, "Foreign dependency", &[]);
    let foreign = add(&env, &other, "Foreign", &["--depends", &foreign_dep]);
    add(&env, &sci, "Waits on foreign", &["--depends", &foreign]);
    let (text, stderr) = run(&["--color", "never", "-n", "0"], Some("120"));
    assert!(
        text.contains("partial, so counts are lower bounds: 1 path leaves it"),
        "{text}"
    );
    assert!(!stderr.contains("not followed"), "{stderr}");
    let out = blockers(&env, &sci, &["-n", "0"]);
    assert_eq!(out["coverage"]["complete"], false);
    assert!(
        warns(&out, "not followed") && warns(&out, "history"),
        "{out}"
    );
    // Shown with its own unfollowed dependency, the foreign row reads `waits`.
    let text = pretty(&["--color", "never", "-n", "50"], "120");
    assert_eq!(
        pretty_row(&text, &foreign).split_whitespace().nth(3),
        Some("waits"),
        "{text}"
    );
}
