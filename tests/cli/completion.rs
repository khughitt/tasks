//! End-to-end CLI tests for shell completion candidates and scoped filtering.

use crate::cli_env::unregistered_checkout;
use crate::common::{TestEnv, accept_feedback, id_of, owners_env};

#[test]
fn completion_follows_the_named_project_scope() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));

    assert_eq!(
        env.complete_values(&sci, "bash", 4, &["tasks", "tree", "--project", "fam", ""]),
        [foreign.as_str()],
        "tree's id comes from the named project"
    );
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            5,
            &["tasks", "list", "--project", "fam", "--parent", ""]
        ),
        [foreign.as_str(), "none"],
        "list --parent follows the same scope"
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--parent", ""]),
        [local.as_str(), "none"],
        "and the default is still local"
    );
    assert!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--project", ""])
            .contains(&"fam".to_string()),
        "the prefix itself completes"
    );
}

#[test]
fn completion_offers_local_suffixes_for_a_hex_fragment() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let dep = id_of(env.json(&sci, &["add", "Dep"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));
    let hex = |id: &str| id.split_once('-').unwrap().1.to_string();
    env.json(&sci, &["dep", &local, "--on", &dep]);

    // An empty word still offers canonical full ids.
    assert_eq!(
        env.complete_values(&sci, "bash", 2, &["tasks", "show", ""]),
        {
            let mut ids = [local.clone(), dep.clone()];
            ids.sort();
            ids
        }
    );
    // A hex fragment offers the local suffix it begins, never a foreign one.
    let fragment = &hex(&local)[..4];
    let offered = env.complete_values(&sci, "bash", 2, &["tasks", "show", fragment]);
    assert!(offered.contains(&hex(&local)), "{offered:?}");
    assert!(!offered.contains(&hex(&foreign)), "{offered:?}");
    assert!(
        offered.iter().all(|c| c.starts_with(fragment)),
        "{offered:?}"
    );

    // A bare subject scopes the flags that read it: dep --rm offers its dependencies.
    assert_eq!(
        env.complete_values(
            &sci,
            "bash",
            4,
            &["tasks", "dep", &hex(&local), "--rm", &hex(&dep)[..3]]
        ),
        [hex(&dep)]
    );
    // And --parent excludes the bare subject itself.
    let offered = env.complete_values(
        &sci,
        "bash",
        4,
        &["tasks", "edit", &hex(&local), "--parent", ""],
    );
    assert_eq!(offered, std::slice::from_ref(&dep));
}

#[test]
fn feedback_completion_offers_only_owners_and_their_open_reports() {
    let (env, ai, _ops, sci) = owners_env();
    let owners = env.complete(&sci, "bash", 3, &["tasks", "feedback", "--project", ""]);
    assert_eq!(owners, ["ai", "ops", "sci"]);
    let open = id_of(env.json(&ai, &["add", "Open report", "--tag", "feedback"]));
    env.json(&ai, &["add", "Not feedback"]);
    let ids = env.complete(
        &sci,
        "bash",
        6,
        &["tasks", "feedback", "--project", "ai", "S", "--recur", ""],
    );
    assert_eq!(ids, [open.as_str()]);
    let none = env.complete(&sci, "bash", 4, &["tasks", "feedback", "S", "--recur", ""]);
    assert!(none.is_empty(), "no --project, no candidates: {none:?}");
}

#[test]
fn completion_offers_the_fixed_value_sets_and_registry_prefixes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.init("fam");

    // every status but shelved on edit (`shelve` is the way in), only the two `add` accepts
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            4,
            &["tasks", "edit", "sci-000001", "--status", ""]
        ),
        ["idea", "todo", "doing", "blocked", "done", "dropped"]
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--status", ""]),
        [
            "idea", "todo", "doing", "blocked", "shelved", "done", "dropped", "moved"
        ]
    );
    assert_eq!(
        env.complete(&sci, "bash", 4, &["tasks", "add", "T", "--status", ""]),
        ["idea", "todo"]
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "ready", "--size", ""]),
        ["xs", "s", "m", "l", "xl", "none"]
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--sort", ""]),
        ["priority", "updated", "created", "focus"]
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--color", ""]),
        ["auto", "always", "never"]
    );
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            6,
            &[
                "tasks",
                "feedback",
                "--project",
                "tasks",
                "S",
                "--category",
                ""
            ]
        ),
        ["friction", "gap", "idea", "positive"]
    );

    // registry prefixes, in registry order
    assert_eq!(
        env.complete(&sci, "bash", 4, &["tasks", "add", "T", "--project", ""]),
        ["fam", "sci"]
    );
    // `unregister`'s prefix is a bare positional with nothing preceding it, so
    // clap_complete also offers the still-unused global flags alongside it;
    // `complete_values` drops those to check the prefix candidates specifically.
    assert_eq!(
        env.complete_values(&sci, "bash", 2, &["tasks", "unregister", ""]),
        ["fam", "sci"]
    );

    // subcommands come from the derive, and a prefix narrows them
    let subs = env.complete(&sci, "bash", 1, &["tasks", "re"]);
    assert!(subs.contains(&"ready".to_string()), "{subs:?}");
}

#[test]
fn completion_offers_task_ids_open_first_with_descriptions() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let open = id_of(env.json(&sci, &["add", "Still open"]));
    let closed = id_of(env.json(&sci, &["add", "Finished"]));
    env.json(&sci, &["done", &closed, "landed"]);

    // open before closed, whatever the ids sort to
    let ids = env.complete_values(&sci, "bash", 2, &["tasks", "show", ""]);
    assert_eq!(
        ids,
        [open.clone(), closed.clone()],
        "open task must come first"
    );

    // the prefix filters, tested at the two ends that do not depend on the random hex:
    // a prefix both ids share narrows nothing, and one only the open id has narrows to it.
    // `&open[..5]` used to stand in for the second case, but that is `sci-` plus a single
    // hex digit, which the closed id also matches one run in sixteen.
    assert_eq!(
        env.complete(&sci, "bash", 2, &["tasks", "show", "sci-"]),
        [open.as_str(), closed.as_str()]
    );
    assert_eq!(
        env.complete(&sci, "bash", 2, &["tasks", "show", &open]),
        [open.as_str()]
    );

    // zsh carries `value:description`; bash emits bare values
    let described = env.complete(&sci, "zsh", 2, &["tasks", "show", ""]);
    assert_eq!(described[0], format!("{open}:todo  Still open"));
    assert_eq!(described[1], format!("{closed}:done  Finished"));

    // every id-taking write uses the same source
    for command in [
        "edit", "note", "start", "done", "drop", "block", "unblock", "dep", "root",
    ] {
        let ids = env.complete_values(&sci, "bash", 2, &["tasks", command, ""]);
        assert!(ids.contains(&open), "{command}: {ids:?}");
    }
}

#[test]
fn completion_follows_a_typed_prefix_and_prefers_the_local_checkout() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));

    // a foreign prefix reaches that project
    assert_eq!(
        env.complete(&sci, "bash", 2, &["tasks", "note", "fam-"]),
        [foreign.as_str()]
    );
    // the local one stays local
    assert_eq!(
        env.complete(&sci, "bash", 2, &["tasks", "note", "sci-"]),
        [local.as_str()]
    );

    // a second root under the same prefix holds different tasks; standing in it, the
    // local checkout wins over the registered root
    let displaced = env.init_forced("sci");
    let displaced_id = id_of(env.json(&displaced, &["add", "Displaced"]));
    assert_eq!(
        env.complete(&displaced, "bash", 2, &["tasks", "note", "sci-"]),
        [displaced_id.as_str()]
    );

    // -C selects the project, overriding the process's directory
    let dir = displaced.to_str().unwrap();
    assert_eq!(
        env.complete(&sci, "bash", 4, &["tasks", "-C", dir, "note", "sci-"]),
        [displaced_id.as_str()]
    );
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            3,
            &["tasks", &format!("-C{dir}"), "note", "sci-"]
        ),
        [displaced_id]
    );

    // `root` resolves through the registry and needs no local project
    let nowhere = tempfile::tempdir().unwrap();
    assert_eq!(
        env.complete(nowhere.path(), "bash", 2, &["tasks", "root", "fam-"]),
        [foreign]
    );
}

#[test]
fn completion_is_silent_when_anything_is_wrong() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fine = id_of(env.json(&sci, &["add", "Fine"]));
    let nowhere = tempfile::tempdir().unwrap();

    // outside every project
    assert!(
        env.complete_values(nowhere.path(), "bash", 2, &["tasks", "show", ""])
            .is_empty()
    );
    // an unregistered prefix
    assert!(
        env.complete(&sci, "bash", 2, &["tasks", "show", "zzz-"])
            .is_empty()
    );
    // a malformed task file does not wipe the rest of the menu: the good id is still
    // offered, the bad file is silently skipped
    std::fs::write(sci.join("tasks/sci-bad001.md"), "not a task").unwrap();
    assert_eq!(
        env.complete_values(&sci, "bash", 2, &["tasks", "show", ""]),
        [fine.as_str()],
        "a malformed sibling file must not hide a valid id"
    );
    // an unreadable tasks directory (registered before the registry below is corrupted,
    // since `init` itself needs a readable registry)
    let locked = env.init("lck");
    let mut perms = std::fs::metadata(locked.join("tasks"))
        .unwrap()
        .permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o000);
    std::fs::set_permissions(locked.join("tasks"), perms.clone()).unwrap();
    let out = env.complete_values(&locked, "bash", 2, &["tasks", "show", ""]);
    std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
    std::fs::set_permissions(locked.join("tasks"), perms).unwrap();
    assert!(out.is_empty(), "{out:?}");
    // a malformed registry: `locate` reads the registry on every walk hit (an in-tree
    // config may be a pre-detach branch, docs/project-operations.md), so the local
    // project does not open and completion stays silent rather than failing
    std::fs::write(
        env.home.path().join(".config/tasks/projects.toml"),
        "not toml = [",
    )
    .unwrap();
    assert!(
        env.complete_values(&sci, "bash", 2, &["tasks", "show", ""])
            .is_empty(),
        "a malformed registry leaves the menu empty"
    );
}

#[test]
fn completion_stub_is_emitted_and_the_hook_is_otherwise_inert() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    // no words after `--`: the registration stub, naming the binary
    let out = env
        .cmd(&sci)
        .env("TASKS_COMPLETE", "bash")
        .arg("--")
        .output()
        .unwrap();
    assert!(out.status.success());
    let stub = String::from_utf8_lossy(&out.stdout);
    assert!(stub.contains("complete "), "{stub}");
    assert!(stub.contains("TASKS_COMPLETE"), "{stub}");

    // an unsupported shell name is an error, not a silent stub
    let bad = env
        .cmd(&sci)
        .env("TASKS_COMPLETE", "notashell")
        .arg("--")
        .output()
        .unwrap();
    assert!(!bad.status.success());

    // with the variable unset, an ordinary argv runs the ordinary command
    let v = env.json(&sci, &["list"]);
    assert_eq!(v["tasks"], serde_json::json!([]));
}

#[test]
fn filtered_completion_routes_filters_and_tree() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "Local"]);
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));
    for cwd in [env.home.path(), sci.as_path()] {
        for words in [
            vec!["tasks", "list", "--parent", "fam-"],
            vec!["tasks", "list", "--under", "fam-"],
            vec!["tasks", "search", "x", "--parent", "fam-"],
            vec!["tasks", "search", "x", "--under", "fam-"],
            vec!["tasks", "ready", "--parent", "fam-"],
            vec!["tasks", "ready", "--under", "fam-"],
            vec!["tasks", "next", "--under", "fam-"],
            vec!["tasks", "tree", "fam-"],
        ] {
            assert_eq!(
                env.complete_values(cwd, "bash", words.len() - 1, &words),
                [foreign.as_str()]
            );
        }
    }
    for fragment in [foreign.split_once('-').unwrap().1, "zzz-"] {
        assert!(
            env.complete_values(
                env.home.path(),
                "bash",
                3,
                &["tasks", "list", "--parent", fragment]
            )
            .is_empty()
        );
        assert!(
            env.complete_values(env.home.path(), "bash", 2, &["tasks", "tree", fragment])
                .is_empty()
        );
    }
}

#[test]
fn parent_none_completion_is_filter_only() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let nowhere = env.home.path();
    for command in [vec!["list"], vec!["search", "root"], vec!["ready"]] {
        for fragment in ["", "n"] {
            let mut words = vec!["tasks"];
            words.extend(command.iter().copied());
            words.extend(["--parent", fragment]);
            assert_eq!(
                env.complete_values(nowhere, "bash", words.len() - 1, &words),
                ["none"]
            );
        }
    }
    for words in [
        vec!["tasks", "list", "--under", ""],
        vec!["tasks", "tree", ""],
    ] {
        assert!(
            !env.complete_values(&sci, "bash", words.len() - 1, &words)
                .iter()
                .any(|value| value == "none")
        );
    }
}

#[test]
fn filtered_completion_keeps_local_and_explicit_scopes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));
    env.json(&sci, &["group", "set", "both", "sci", "fam"]);
    env.json(&sci, &["group", "set", "one", "sci"]);
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--under", ""]),
        [local.as_str()]
    );
    let suffix = local.split_once('-').unwrap().1;
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "next", "--under", suffix]),
        [suffix]
    );
    let (_keep, wt) = unregistered_checkout("sci");
    let only_here = id_of(env.json(&wt, &["add", "Worktree"]));
    assert_eq!(
        env.complete(&wt, "bash", 3, &["tasks", "list", "--under", "sci-"]),
        [only_here.as_str()]
    );
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            5,
            &[
                "tasks",
                "-C",
                wt.to_str().unwrap(),
                "list",
                "--under",
                "sci-"
            ]
        ),
        [only_here.as_str()]
    );
    assert_eq!(
        env.complete(
            &wt,
            "bash",
            5,
            &["tasks", "list", "--project", "sci", "--under", "sci-"]
        ),
        [local.as_str()]
    );
    for scope in [
        vec!["--project", "fam"],
        vec!["--group", "both"],
        vec!["--all-projects"],
    ] {
        let mut words = vec!["tasks", "list"];
        words.extend(scope);
        words.extend(["--under", "fam-"]);
        assert_eq!(
            env.complete(&sci, "bash", words.len() - 1, &words),
            [foreign.as_str()]
        );
    }
    for scope in [vec!["--project", "sci"], vec!["--group", "one"]] {
        let mut words = vec!["tasks", "list"];
        words.extend(scope);
        words.extend(["--parent", "fam-"]);
        assert!(
            env.complete(&sci, "bash", words.len() - 1, &words)
                .is_empty()
        );
    }
    assert!(
        env.complete(&sci, "bash", 3, &["tasks", "ready", "--parent", "zzz-"])
            .is_empty()
    );
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    assert!(
        env.complete(&sci, "bash", 3, &["tasks", "next", "--under", "fam-"])
            .is_empty()
    );
    std::fs::write(
        env.home.path().join(".config/tasks/projects.toml"),
        "broken = [",
    )
    .unwrap();
    assert!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--parent", "sci-"])
            .is_empty()
    );
}

#[test]
fn completion_scopes_ids_to_what_each_argument_accepts() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let local = id_of(env.json(&sci, &["add", "Local"]));
    let foreign = id_of(env.json(&fam, &["add", "Foreign"]));

    // Typed IDs route; an empty word stays local unless an explicit scope widens it.
    assert_eq!(
        env.complete_values(&sci, "bash", 2, &["tasks", "tree", "fam-"]),
        [foreign.as_str()]
    );
    assert_eq!(
        env.complete(&sci, "bash", 3, &["tasks", "list", "--parent", ""]),
        [local.as_str(), "none"]
    );
    let mut wide = env.complete(
        &sci,
        "bash",
        4,
        &["tasks", "list", "--all-projects", "--parent", ""],
    );
    wide.sort();
    let mut both = [foreign.clone(), local.clone(), "none".to_string()];
    both.sort();
    assert_eq!(
        wide, both,
        "--all-projects widens the scope to the registry"
    );

    // a second task in each project — enough to prove a scope excludes the subject's
    // own id while still offering everything else
    let sci_peer = id_of(env.json(&sci, &["add", "Sci peer"]));
    let fam_peer = id_of(env.json(&fam, &["add", "Fam peer"]));
    let mut fam_ids = [foreign.clone(), fam_peer.clone()];
    fam_ids.sort();
    let mut sci_ids = [local.clone(), sci_peer.clone()];
    sci_ids.sort();

    // Destination: --parent follows --project, and the subject id on edit — but never
    // the subject's own id, which `apply_fields` rejects as a task's own parent
    let mut via_project = env.complete(
        &sci,
        "bash",
        6,
        &["tasks", "add", "T", "--project", "fam", "--parent", ""],
    );
    via_project.sort();
    assert_eq!(via_project, fam_ids);
    assert_eq!(
        env.complete(
            &sci,
            "bash",
            4,
            &["tasks", "edit", &foreign, "--parent", ""]
        ),
        [fam_peer.as_str()],
        "a task must not be offered as its own parent"
    );
    // add's title is not a subject: --parent stays local
    let mut via_add_title =
        env.complete(&sci, "bash", 4, &["tasks", "add", &foreign, "--parent", ""]);
    via_add_title.sort();
    assert_eq!(via_add_title, sci_ids);

    // Resolvable: --depends and dep --on reach any registered project — but never offer
    // the subject as its own dependency, which `dep`/`apply_fields` reject as a cycle
    let mut via_depends =
        env.complete(&sci, "bash", 4, &["tasks", "add", "T", "--depends", "fam-"]);
    via_depends.sort();
    assert_eq!(via_depends, fam_ids);
    let mut via_dep_on = env.complete(&sci, "bash", 4, &["tasks", "dep", &local, "--on", "fam-"]);
    via_dep_on.sort();
    assert_eq!(via_dep_on, fam_ids);
    assert_eq!(
        env.complete(&sci, "bash", 4, &["tasks", "dep", &local, "--on", ""]),
        [sci_peer.as_str()],
        "a task must not be offered as its own dependency"
    );
}

#[test]
fn resolvable_starts_from_the_destination_project() {
    let mut env = TestEnv::new();
    let fam = env.init("fam");
    let registered = id_of(env.json(&fam, &["add", "In the registered root"]));

    // a second `fam` root with different tasks: `add --project fam` validates against the
    // registered root, so completion must offer that one's ids, not this checkout's
    let worktree = env.init_forced("fam");
    env.json(&worktree, &["add", "Only in the worktree"]);
    // `init --force` repointed the registry; put it back so `fam` names the first root
    env.json(&fam, &["init", "--prefix", "fam", "--force"]);

    assert_eq!(
        env.complete(
            &worktree,
            "bash",
            6,
            &["tasks", "add", "T", "--project", "fam", "--depends", "fam-"]
        ),
        [registered.as_str()]
    );

    // and it works with no local project at all
    let nowhere = tempfile::tempdir().unwrap();
    assert_eq!(
        env.complete(
            nowhere.path(),
            "bash",
            6,
            &["tasks", "add", "T", "--project", "fam", "--depends", "fam-"]
        ),
        [registered]
    );
}

#[test]
fn dep_rm_offers_only_current_dependencies_including_unreachable_ones() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let subject = id_of(env.json(&sci, &["add", "Subject"]));
    let other = id_of(env.json(&sci, &["add", "Not a dependency"]));
    let reachable = id_of(env.json(&fam, &["add", "Reachable dep"]));
    env.json(&sci, &["dep", &subject, "--on", &reachable]);

    let ids = env.complete(&sci, "bash", 4, &["tasks", "dep", &subject, "--rm", ""]);
    assert_eq!(ids, [reachable.as_str()]);
    assert!(!ids.contains(&other), "{ids:?}");

    // unregister fam: the dependency is now unreachable but still removable, so it stays
    // a candidate — described in zsh only while its task can be read
    let zsh = env.complete(&sci, "zsh", 4, &["tasks", "dep", &subject, "--rm", ""]);
    assert_eq!(zsh, [format!("{reachable}:todo  Reachable dep")]);
    env.json(&sci, &["unregister", "fam"]);
    assert_eq!(
        env.complete(&sci, "zsh", 4, &["tasks", "dep", &subject, "--rm", ""]),
        [reachable],
        "an unreachable dependency is offered bare, not dropped"
    );
}

#[test]
fn dependencies_are_ordered_open_before_closed_or_unresolvable_each_by_id() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let unr = env.init("unr");
    let subject = id_of(env.json(&sci, &["add", "Subject"]));
    let open = id_of(env.json(&sci, &["add", "Open dep"]));
    let closed = id_of(env.json(&fam, &["add", "Closed dep"]));
    env.json(&fam, &["done", &closed, "fixed"]);
    let unreachable = id_of(env.json(&unr, &["add", "Unreachable dep"]));
    // insertion order is deliberately the reverse of the expected output order, so a
    // completer that merely echoes `depends` back cannot pass by accident
    env.json(
        &sci,
        &["dep", &subject, "--on", &unreachable, &closed, &open],
    );
    // unregister last: the dependency is still offered, just unresolvable and sorted
    // with the closed ones — "fam" < "unr" so this also proves the id-ascending
    // tiebreak within that group, not just the open/closed split
    env.json(&sci, &["unregister", "unr"]);

    let ids = env.complete(&sci, "bash", 4, &["tasks", "dep", &subject, "--rm", ""]);
    assert_eq!(ids, [open.as_str(), closed.as_str(), unreachable.as_str()]);
}

#[test]
fn feedback_recur_offers_open_feedback_from_the_registered_tasks_root() {
    let mut env = TestEnv::new();
    let upstream = env.init("tasks");
    accept_feedback(&upstream, "The tasks CLI.");
    let sci = env.init("sci");
    let open = id_of(env.json(&upstream, &["add", "Open report", "--tag", "feedback"]));
    let closed = id_of(env.json(&upstream, &["add", "Closed report", "--tag", "feedback"]));
    env.json(&upstream, &["done", &closed, "fixed"]);
    let untagged = id_of(env.json(&upstream, &["add", "Not feedback"]));

    let ids = env.complete(
        &sci,
        "bash",
        6,
        &[
            "tasks",
            "feedback",
            "--project",
            "tasks",
            "S",
            "--recur",
            "",
        ],
    );
    assert_eq!(ids, [open.as_str()]);
    assert!(
        !ids.contains(&closed) && !ids.contains(&untagged),
        "{ids:?}"
    );

    // a worktree of the upstream does not leak its own records
    let worktree = env.init_forced("tasks");
    let only_here = id_of(env.json(&worktree, &["add", "Local only", "--tag", "feedback"]));
    env.json(&upstream, &["init", "--prefix", "tasks", "--force"]);
    let ids = env.complete(
        &worktree,
        "bash",
        6,
        &[
            "tasks",
            "feedback",
            "--project",
            "tasks",
            "S",
            "--recur",
            "",
        ],
    );
    assert_eq!(ids, [open]);
    assert!(!ids.contains(&only_here), "{ids:?}");
}

#[test]
fn list_filter_flags_complete_with_none() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    assert_eq!(
        env.complete_values(&sci, "bash", 3, &["tasks", "list", "--size", ""]),
        vec!["xs", "s", "m", "l", "xl", "none"]
    );
    assert_eq!(
        env.complete_values(&sci, "bash", 3, &["tasks", "list", "--complexity", ""]),
        vec!["low", "mid", "high", "none"]
    );
    assert_eq!(
        env.complete_values(&sci, "bash", 3, &["tasks", "list", "--process", ""]),
        vec!["direct", "planned", "none"]
    );
    assert_eq!(
        env.complete_values(&sci, "bash", 3, &["tasks", "list", "-p", ""]),
        vec!["0", "1", "2", "3", "4"]
    );
}

#[test]
fn search_projects_completion_respects_the_comma_separated_scope() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let id = id_of(env.json(&fam, &["add", "A task"]));
    env.json(&sci, &["add", "Another task"]);

    assert_eq!(
        env.complete_values(
            &sci,
            "bash",
            4,
            &["tasks", "search", "phrase", "--projects", "sci,f"]
        ),
        ["sci,fam"]
    );
    let words = [
        "tasks",
        "search",
        "phrase",
        "--projects",
        "fam",
        "--under",
        "",
    ];
    assert_eq!(env.complete_values(&sci, "bash", 6, &words), [id]);
}

#[test]
fn goals_sort_completion() {
    let mut env = TestEnv::new();
    let aa = env.init("aa");
    let mut offered = env.complete_values(&aa, "bash", 3, &["tasks", "goals", "--sort", ""]);
    offered.sort();
    assert_eq!(offered, ["activity", "priority", "project"]);
}
