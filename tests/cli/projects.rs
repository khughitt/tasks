//! End-to-end CLI tests for `init`, `unregister`, `projects`, `groups`, `where`, `resolve`, and routing.

use crate::cli_env::write_project_color;
use crate::common;
use crate::common::{
    REAP, TestEnv, accept_feedback, alias_registry, as_agent, error_detail, error_of, git,
    grouped_projects, id_of, reap, repo_with_worktree, wait_bounded, warnings_of, write_doc,
};
use std::fs::File;
use std::time::Duration;

#[test]
fn init_creates_layout_and_registers() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    assert!(dir.join("tasks/.config.toml").is_file());
    assert!(dir.join("docs/specs").is_dir());
    assert!(dir.join("docs/plans").is_dir());
    let reg = std::fs::read_to_string(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    assert!(reg.contains("sci = "), "{reg}");
    env.json(&dir, &["init", "--prefix", "sci"]);
    assert_eq!(env.fail(&dir, &["init", "--prefix", "fam"]), "config");
}

#[test]
fn init_refuses_prefix_registered_elsewhere() {
    let mut env = TestEnv::new();
    env.init("sci");
    let other = tempfile::tempdir().unwrap();
    assert_eq!(
        env.fail(other.path(), &["init", "--prefix", "sci"]),
        "config"
    );
}

#[test]
fn init_warns_when_no_skill_installed_and_pretty_prints_prefix() {
    let env = TestEnv::new();
    let fresh = tempfile::tempdir().unwrap();
    let v = env.json(fresh.path(), &["init", "--prefix", "fam"]);
    assert_eq!(v["prefix"], "fam");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("skill"))
    );
    let fresh2 = tempfile::tempdir().unwrap();
    let out = env
        .cmd(fresh2.path())
        .args(["--pretty", "init", "--prefix", "niri"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "niri");
}

/// The kind and detail of a failing command's JSON error.
fn kind_and_detail(env: &TestEnv, dir: &std::path::Path, args: &[&str]) -> (String, String) {
    let out = env.raw(dir).args(args).output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).expect("json error");
    (
        v["error"]["kind"].as_str().unwrap().to_string(),
        v["error"]["detail"].as_str().unwrap().to_string(),
    )
}

#[test]
fn a_start_path_that_does_not_exist_is_checkout_missing_and_names_it() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let absent = base.join("gone");
    let deeper = base.join("gone/deeper");
    let dangling = base.join("link");
    std::os::unix::fs::symlink(base.join("storage/wt"), &dangling).unwrap();
    for start in [&absent, &deeper, &dangling] {
        let c = start.to_str().unwrap();
        for args in [
            vec!["-C", c, "list"],
            vec!["-C", c, "show", "zz-000000"],
            vec!["-C", c, "show", "000000"],
            vec!["-C", c, "add", "x"],
            vec!["-C", c, "where"],
            vec!["-C", c, "list", "--all-projects"],
            vec!["-C", c, "init", "--prefix", "qq"],
            vec!["-C", c, "attachments", "tasks/files/zz-000000/a"],
            vec!["where", c],
        ] {
            let (kind, detail) = kind_and_detail(&env, &root, &args);
            assert_eq!(kind, "checkout_missing", "{args:?}: {detail}");
            assert!(detail.contains(c), "{args:?}: {detail}");
        }
    }
    // `where PATH` resolves PATH against an existing -C: the joined path is named.
    let (kind, detail) = kind_and_detail(
        &env,
        &root,
        &["-C", root.to_str().unwrap(), "where", "nope"],
    );
    assert_eq!(kind, "checkout_missing", "{detail}");
    assert!(
        detail.contains(root.join("nope").to_str().unwrap()),
        "{detail}"
    );
    // `--project` skips the local lookup and still reads.
    env.json(
        &root,
        &["-C", absent.to_str().unwrap(), "list", "--project", "zz"],
    );
}

#[test]
fn a_deleted_current_directory_is_checkout_missing_and_names_it() {
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let doomed = root.join("doomed");
    for args in [
        vec!["list"],
        vec!["list", "--project", "zz"],
        vec!["init", "--prefix", "qq"],
        vec!["attachments", "tasks/files/zz-000000/a"],
        vec!["where"],
        // A relative -C resolves against the deleted directory, which is what is missing.
        vec!["-C", "sub", "list"],
    ] {
        std::fs::create_dir(&doomed).unwrap();
        let mut command = std::process::Command::new("sh");
        command.env_clear();
        for (key, value) in common::isolated_env(env.home.path()) {
            command.env(key, value);
        }
        let out = command
            .args(["-c", r#"cd "$1" && rmdir "$1" && shift && exec "$@""#, "sh"])
            .arg(&doomed)
            .arg(assert_cmd::cargo::cargo_bin("tasks"))
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(v["error"]["kind"], "checkout_missing", "{args:?}: {v}");
        let detail = v["error"]["detail"].as_str().unwrap();
        assert!(
            detail.contains(doomed.to_str().unwrap()),
            "{args:?}: {detail}"
        );
    }
}

#[test]
fn a_start_path_that_exists_but_cannot_be_resolved_stays_io() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let root = env.init("zz");
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    // A path through a regular file: ENOTDIR.
    std::fs::write(base.join("file"), "x").unwrap();
    let through_file = base.join("file/sub");
    // A symlink loop: ELOOP.
    std::os::unix::fs::symlink(base.join("loop-b"), base.join("loop-a")).unwrap();
    std::os::unix::fs::symlink(base.join("loop-a"), base.join("loop-b")).unwrap();
    let looped = base.join("loop-a");
    for start in [&through_file, &looped] {
        let c = start.to_str().unwrap();
        for args in [vec!["-C", c, "list"], vec!["where", c]] {
            assert_eq!(kind_and_detail(&env, &root, &args).0, "io", "{args:?}");
        }
    }
    // Below a mode-000 directory: EACCES.
    let locked = base.join("locked");
    std::fs::create_dir_all(locked.join("sub")).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads through any mode; the case cannot be staged there.
    let readable = std::fs::read_dir(&locked).is_ok();
    let c = locked.join("sub");
    let c = c.to_str().unwrap();
    let outcomes: Vec<_> = [vec!["-C", c, "list"], vec!["where", c]]
        .into_iter()
        .map(|args| {
            let out = env.raw(&root).args(&args).output().unwrap();
            (args, out)
        })
        .collect();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        return;
    }
    for (args, out) in outcomes {
        assert_eq!(out.status.code(), Some(1), "{args:?}: {out:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(v["error"]["kind"], "io", "{args:?}: {v}");
    }
}

#[test]
fn local_read_prefers_no_project_to_a_malformed_registry() {
    let env = TestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    let registry = env.home.path().join(".config/tasks/projects.toml");
    std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
    std::fs::write(registry, "not toml = [").unwrap();

    assert_eq!(env.fail(dir.path(), &["list"]), "no_project");
}

#[test]
fn a_checkout_still_using_a_retired_prefix_refuses() {
    let mut env = TestEnv::new();
    let dots = env.init("dots");
    // A second root under the retired name: what a branch predating the rename looks like.
    let stale = env.init_forced("dots");
    std::fs::write(stale.join("tasks/.config.toml"), "prefix = \"dot\"\n").unwrap();
    let path = env.home.path().join(".config/tasks/projects.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text = text.replace(
        &format!("dots = {:?}", stale.to_str().unwrap()),
        &format!("dots = {:?}", dots.to_str().unwrap()),
    );
    std::fs::write(&path, text).unwrap();
    alias_registry(&env, "dot", "dots");

    // Both a read and a write refuse, rather than routing or minting an old-prefix file.
    assert_eq!(env.fail(&stale, &["list"]), "config");
    assert_eq!(env.fail(&stale, &["add", "New", "-p", "2"]), "config");
    // A bare suffix located lazily (under --project) is held to the same rule.
    assert_eq!(
        env.fail(&stale, &["list", "--project", "dots", "--parent", "a00088"]),
        "config"
    );
}

#[test]
fn init_creates_the_first_configured_roots() {
    let env = TestEnv::new();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    std::fs::write(
        dir.join("tasks/.config.toml"),
        "prefix = \"sci\"\nspec_dirs = [\"design\", \"rfcs\"]\nplan_dirs = [\"planning\"]\n",
    )
    .unwrap();
    env.json(&dir, &["init", "--prefix", "sci"]);
    assert!(dir.join("design").is_dir());
    assert!(dir.join("planning").is_dir());
    assert!(!dir.join("rfcs").exists());
    assert!(!dir.join("docs").exists());
}

#[test]
fn trailing_periods_and_commas_are_trimmed_from_cli_id_inputs() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let id = id_of(env.json(&sci, &["add", "Shown", "-p", "2"]));
    let far = id_of(env.json(&fam, &["add", "Far", "-p", "2"]));
    let dotted = format!("{id}.");

    // One and several trailing periods on a positional id, canonical output.
    assert_eq!(env.json(&sci, &["show", &dotted])["task"]["id"], id);
    assert_eq!(
        env.json(&sci, &["show", &format!("{id}..")])["task"]["id"],
        id
    );

    // ID-valued flags trim the same way.
    let child = id_of(env.json(&sci, &["add", "Child", "-p", "2"]));
    env.json(&sci, &["edit", &child, "--parent", &dotted]);
    assert_eq!(env.json(&sci, &["show", &child])["task"]["parent"], id);
    env.json(&sci, &["dep", &child, "--on", &format!("{far}.")]);
    let shown = env.json(&sci, &["show", &child]);
    assert_eq!(shown["depends_on"][0]["id"], far);
    assert_eq!(shown["depends_on"][0]["resolved"], true);

    // The list filter trims too.
    let v = env.json(&sci, &["list", "--parent", &dotted]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);

    // A full id with a trailing period routes outside a project.
    assert_eq!(
        env.json(env.home.path(), &["show", &dotted])["task"]["id"],
        id
    );

    // A retired alias with a trailing period canonicalizes to the live id.
    alias_registry(&env, "old", "sci");
    let retired = format!("old-{}", id.split_once('-').unwrap().1);
    assert_eq!(
        env.json(&sci, &["show", &format!("{retired}.")])["task"]["id"],
        id
    );

    // Trailing commas, alone or mixed with periods, trim the same way: on a full id, a
    // bare suffix, and an id-valued flag.
    assert_eq!(
        env.json(&sci, &["show", &format!("{id},")])["task"]["id"],
        id
    );
    assert_eq!(
        env.json(&sci, &["show", &format!("{id}.,")])["task"]["id"],
        id
    );
    let suffix = id.split_once('-').unwrap().1;
    assert_eq!(
        env.json(&sci, &["show", &format!("{suffix},")])["task"]["id"],
        id
    );
    let v = env.json(&sci, &["list", "--parent", &format!("{id},")]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);

    // Other punctuation and whitespace are left for validation to reject.
    assert_eq!(env.fail(&sci, &["show", &format!("{id}. ")]), "invalid_id");
    assert_eq!(env.fail(&sci, &["show", &format!("{id}, ")]), "invalid_id");
    assert_eq!(env.fail(&sci, &["show", &format!("{id};")]), "invalid_id");
    assert_eq!(env.fail(&sci, &["show", "bogus,"]), "invalid_id");

    // feedback --recur trims as well.
    let feedback_task = id_of(env.json(&sci, &["add", "Fb", "--tag", "feedback"]));
    accept_feedback(&sci, "*");
    let recurred = env.json(
        &sci,
        &[
            "feedback",
            "--project",
            "sci",
            "trailing periods recur",
            "--category",
            "idea",
            "--recur",
            &format!("{feedback_task}."),
        ],
    );
    assert_eq!(recurred["action"], "recurred");
    assert_eq!(recurred["id"], feedback_task);

    // On disk nothing relaxes: a file named with a trailing period is a parse finding.
    let bad = sci.join(format!("tasks/{id}..md"));
    std::fs::write(&bad, "").unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "parse" && e["file"] == format!("tasks/{id}..md")),
        "{v}"
    );
    std::fs::remove_file(&bad).unwrap();
}

#[test]
fn bare_suffixes_name_tasks_in_the_current_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let id = id_of(env.json(&sci, &["add", "Shown", "-p", "2"]));
    let hex = id.split_once('-').unwrap().1.to_string();
    let far = id_of(env.json(&fam, &["add", "Far", "-p", "2"]));
    let far_hex = far.split_once('-').unwrap().1.to_string();

    // Positional ids, from the root, a subdirectory, and -C; output stays canonical.
    assert_eq!(env.json(&sci, &["show", &hex])["task"]["id"], id);
    let sub = sci.join("src/deep");
    std::fs::create_dir_all(&sub).unwrap();
    assert_eq!(env.json(&sub, &["show", &hex])["task"]["id"], id);
    let sci_dir = sci.to_str().unwrap();
    assert_eq!(
        env.json(env.home.path(), &["-C", sci_dir, "show", &hex])["task"]["id"],
        id
    );
    assert_eq!(
        env.json(&sci, &["show", &format!("{hex}.")])["task"]["id"],
        id
    );
    assert_eq!(env.json(&sci, &["root", &hex])["prefix"], "sci");
    env.json(&sci, &["note", &hex, "via shorthand"]);
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["notes"][1]["text"],
        "via shorthand"
    );

    // ID-valued flags: add/edit --parent and --depends, dep --on/--rm, list --parent.
    let child = id_of(env.json(&sci, &["add", "Child", "--parent", &hex, "--depends", &hex]));
    let shown = env.json(&sci, &["show", &child]);
    assert_eq!(shown["task"]["parent"], id);
    assert_eq!(shown["task"]["depends"], serde_json::json!([id]));
    let child_hex = child.split_once('-').unwrap().1.to_string();
    let other = id_of(env.json(&sci, &["add", "Other"]));
    let other_hex = other.split_once('-').unwrap().1.to_string();
    env.json(&sci, &["edit", &child_hex, "--depends", &other_hex]);
    env.json(&sci, &["dep", &child_hex, "--rm", &hex]);
    assert_eq!(
        env.json(&sci, &["show", &child])["task"]["depends"],
        serde_json::json!([other])
    );
    let v = env.json(&sci, &["list", "--parent", &hex]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    // ready filters the same parent (child is blocked on other until it closes).
    env.json(&sci, &["done", &other_hex]);
    let v = env.json(&sci, &["ready", "--parent", &hex]);
    assert_eq!(v["tasks"][0]["id"], child);
    assert_eq!(env.json(&sci, &["tree", &hex])["nodes"][0]["id"], id);

    // Routing to another project never changes what a suffix means: fam's task depends on
    // sci's, not on a fam task with the same suffix.
    env.json(&sci, &["dep", &far, "--on", &hex]);
    assert_eq!(
        env.json(&fam, &["show", &far])["task"]["depends"],
        serde_json::json!([id])
    );
    // --project moves the destination, not the meaning: the parent is still sci's, which
    // fam's parent validation refuses.
    let kind = env.fail(&sci, &["add", "X", "--project", "fam", "--parent", &hex]);
    assert_ne!(kind, "invalid_id");
    assert!(
        env.json(&fam, &["list"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["title"] != "X")
    );

    // A suffix that exists only in another project is not found here; nothing is searched.
    assert_eq!(env.fail(&sci, &["show", &far_hex]), "task_not_found");

    // feedback --recur expands against the reporter, not the target.
    let feedback_task = id_of(env.json(&sci, &["add", "Fb", "--tag", "feedback"]));
    accept_feedback(&sci, "*");
    let recurred = env.json(
        &sci,
        &[
            "feedback",
            "--project",
            "sci",
            "shorthand recurs",
            "--category",
            "idea",
            "--recur",
            feedback_task.split_once('-').unwrap().1,
        ],
    );
    assert_eq!(recurred["id"], feedback_task);

    // Malformed suffixes are still invalid ids.
    for bad in ["abcde", "ABCDEF", "abcdefa", "abcdeg"] {
        assert_eq!(env.fail(&sci, &["show", bad]), "invalid_id", "{bad}");
    }

    // Lifecycle commands load through the same path.
    let lifecycle = id_of(env.json(&sci, &["add", "Lifecycle"]));
    let lifecycle_hex = lifecycle.split_once('-').unwrap().1;
    env.json(&sci, &["start", lifecycle_hex]);
    env.json(&sci, &["done", &format!("{lifecycle_hex}.")]);
    assert_eq!(
        env.json(&sci, &["show", &lifecycle])["task"]["status"],
        "done"
    );

    // On disk every reference stays fully qualified.
    let raw = env.read(&sci, &format!("tasks/{child}.md"));
    assert!(raw.contains(&format!("parent: {id}")), "{raw}");

    // A second checkout of the prefix (a worktree) expands against itself.
    let tree = env.init_forced("sci");
    let there = id_of(env.json(&tree, &["add", "There"]));
    assert_eq!(
        env.json(&tree, &["show", there.split_once('-').unwrap().1])["task"]["title"],
        "There"
    );
}

#[test]
fn bare_suffixes_need_a_current_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Shown"]));
    let hex = id.split_once('-').unwrap().1;
    let outside = env.home.path();
    for args in [
        vec!["show", hex],
        vec!["root", hex],
        vec!["note", hex, "x"],
        vec!["list", "--project", "sci", "--parent", hex],
        vec!["list", "--all-projects", "--parent", hex],
    ] {
        let out = env.cmd(outside).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(v["error"]["kind"], "invalid_id", "{args:?}");
        assert!(
            v["error"]["detail"].as_str().unwrap().contains("full id"),
            "{v}"
        );
    }
    // A full id still routes from outside every project.
    assert_eq!(env.json(outside, &["show", &id])["task"]["id"], id);
}

#[test]
fn list_all_projects_walks_registry() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "S"]);
    env.json(&fam, &["add", "F"]);
    let v = env.json(&sci, &["list", "--all-projects"]);
    let mut titles: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["title"].as_str().unwrap())
        .collect();
    titles.sort();
    assert_eq!(titles, ["F", "S"]);
    // The limit applies after the cross-project scan and its order.
    let v = env.json(&sci, &["list", "--all-projects", "-n", "1"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
}

#[test]
fn list_all_projects_warns_for_missing_registered_config() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();

    let v = env.json(&sci, &["list", "--all-projects"]);

    assert_eq!(v["tasks"].as_array().unwrap().len(), 0);
    assert_eq!(v["warnings"].as_array().unwrap().len(), 1);
}

#[test]
fn list_all_projects_errors_for_malformed_registered_config() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    std::fs::write(fam.join("tasks/.config.toml"), "not toml = [").unwrap();

    assert_eq!(env.fail(&sci, &["list", "--all-projects"]), "config");
}

#[test]
fn all_projects_needs_no_local_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "S"]);
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["list", "--all-projects"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(v["tasks"][0]["title"], "S");
    assert_eq!(v["warnings"], serde_json::json!([]));
}

#[test]
fn all_projects_warns_on_empty_registry_and_unregistered_current_project() {
    let env = TestEnv::new();
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["list", "--all-projects"]);
    assert_eq!(v["tasks"], serde_json::json!([]));
    assert_eq!(v["warnings"], serde_json::json!(["registry is empty"]));

    // a project that was initialised under another home is not in this registry
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let lone = tempfile::tempdir().unwrap();
    let other = TestEnv::new();
    other.json(lone.path(), &["init", "--prefix", "lon"]);
    env.json(&sci, &["add", "S"]);
    let v = env.json(lone.path(), &["list", "--all-projects"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(
        v["warnings"],
        serde_json::json!(["current project lon is not registered"])
    );
}

#[test]
fn all_projects_rejects_a_prefix_mismatch() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    std::fs::write(fam.join("tasks/.config.toml"), "prefix = \"zzz\"\n").unwrap();
    assert_eq!(env.fail(&sci, &["list", "--all-projects"]), "config");
}

#[test]
fn project_reads_one_named_registered_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "S"]);
    env.json(&fam, &["add", "F"]);

    // from inside another project, and from no project at all
    for dir in [sci.as_path(), tempfile::tempdir().unwrap().path()] {
        let v = env.json(dir, &["list", "--project", "fam"]);
        let tasks = v["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 1, "{v}");
        assert_eq!(tasks[0]["title"], "F");
        assert_eq!(v["warnings"], serde_json::json!([]));
    }
}

#[test]
fn project_scope_covers_every_read_command() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "S", "--tag", "sci-only"]);
    let goal = id_of(env.json(&fam, &["add", "F goal"]));
    let child = id_of(env.json(
        &fam,
        &["add", "F child", "--parent", &goal, "--tag", "fam-only"],
    ));

    let v = env.json(&sci, &["ready", "--project", "fam"]);
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["tasks"][0]["id"], child, "the goal has a child");

    let v = env.json(&sci, &["next", "--project", "fam"]);
    assert_eq!(v["next"]["task"]["id"], child, "{v}");

    let v = env.json(&sci, &["prime", "--project", "fam"]);
    assert_eq!(v["prefix"], "fam", "a named project is a local scope");
    assert_eq!(v["projects"], serde_json::json!(["fam"]));
    assert_eq!(v["counts"]["todo"], 2, "{v}");

    let v = env.json(&sci, &["tree", "--project", "fam"]);
    let nodes = v["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 1, "{v}");
    assert_eq!(nodes[0]["id"], goal);
    assert_eq!(nodes[0]["children"][0]["id"], child);

    // an id the local project has never heard of, read from the project that owns it --
    // named explicitly, or left to the id's own prefix to route
    let v = env.json(&sci, &["tree", "--project", "fam", &goal]);
    assert_eq!(v["nodes"][0]["id"], goal, "{v}");
    let v = env.json(&sci, &["tree", &goal]);
    assert_eq!(v["nodes"][0]["id"], goal, "{v}");

    let v = env.json(&sci, &["tags", "--project", "fam"]);
    assert_eq!(
        v["tags"],
        serde_json::json!([{ "tag": "fam-only", "meaning": null, "count": 1, "projects": { "fam": 1 } }])
    );
}

#[test]
fn project_and_all_projects_conflict_on_every_read_command() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.init("fam");
    for command in [
        "list", "ready", "next", "prime", "lanes", "tree", "tags", "quiet",
    ] {
        let out = env
            .cmd(&sci)
            .args([command, "--project", "fam", "--all-projects"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{command}: --project and --all-projects conflict"
        );
    }
}

#[test]
fn project_scope_reports_an_unusable_prefix_as_config() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    assert_eq!(env.fail(&sci, &["list", "--project", "zzz"]), "config");

    std::fs::write(fam.join("tasks/.config.toml"), "prefix = \"nope\"\n").unwrap();
    assert_eq!(env.fail(&sci, &["list", "--project", "fam"]), "config");

    // An existing root with no config and no records pairing (records-detached).
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    assert_eq!(
        env.fail(&sci, &["list", "--project", "fam"]),
        "records_unpaired",
        "unreachable is a warning registry-wide, but an error when named"
    );
}

#[test]
fn project_scope_takes_the_registered_root_over_a_worktree_of_the_same_prefix() {
    let mut env = TestEnv::new();
    let fam = env.init("fam");
    env.json(&fam, &["add", "Registered"]);
    // a second checkout of fam that the registry does not point at
    let worktree = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(worktree.path().join("tasks")).unwrap();
    std::fs::write(
        worktree.path().join("tasks/.config.toml"),
        "prefix = \"fam\"\n",
    )
    .unwrap();
    env.json(worktree.path(), &["add", "Worktree"]);

    let v = env.json(worktree.path(), &["list"]);
    assert_eq!(v["tasks"][0]["title"], "Worktree", "the default is local");
    let v = env.json(worktree.path(), &["list", "--project", "fam"]);
    let tasks = v["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "{v}");
    assert_eq!(tasks[0]["title"], "Registered", "--project names a root");
}

#[test]
fn project_scope_never_looks_at_the_current_directory() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&fam, &["add", "F"]);
    std::fs::write(sci.join("tasks/.config.toml"), "not toml = [").unwrap();

    let v = env.json(&sci, &["list", "--project", "fam"]);
    assert_eq!(v["tasks"][0]["title"], "F", "{v}");
}

#[test]
fn where_uses_the_live_policy_in_a_pre_rename_worktree() {
    let mut env = TestEnv::new();
    let main = env.init("old");
    let path = main.join("tasks/.config.toml");
    std::fs::write(&path, "prefix = \"old\"\nstage = \"supported\"\n").unwrap();
    git(&main, &["init", "-qb", "main"]);
    git(&main, &["add", "tasks"]);
    git(&main, &["commit", "-qm", "Before rename"]);
    git(&main, &["tag", "before-rename"]);
    env.json(&main, &["rename", "old", "new"]);
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("supported", "experimental")).unwrap();

    let side = main.join("side");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            side.to_str().unwrap(),
            "before-rename",
        ],
    );
    let current = env.json(&main, &["where"]);
    assert_eq!(current["project"]["stage"], "experimental");
    let historical = env.json(&side, &["where"]);
    assert_eq!(historical["project"]["prefix"], "old");
    assert_eq!(historical["project"]["registered"], true, "{historical}");
    assert_eq!(
        historical["project"]["stage"], "experimental",
        "{historical}"
    );
}

#[test]
fn where_recognizes_project_repository_before_worktree_has_config() {
    let env = TestEnv::new();
    let holder = tempfile::tempdir().unwrap();
    let main = holder.path().join("main");
    std::fs::create_dir(&main).unwrap();
    git(&main, &["init", "-qb", "main"]);
    git(&main, &["commit", "--allow-empty", "-qm", "seed"]);
    let worktree = holder.path().join("worktree");
    git(
        &main,
        &["worktree", "add", "-qb", "old", worktree.to_str().unwrap()],
    );
    env.json(&main, &["init", "--prefix", "sci"]);
    let out = env.json(&worktree, &["where"]);
    assert!(!worktree.join("tasks/.config.toml").exists());
    assert_eq!(out["project"]["root"], main.to_str().unwrap(), "{out}");
    assert_eq!(out["project"]["registered"], true, "{out}");
    assert_eq!(out["project"]["stage"], "experimental", "{out}");
    assert_eq!(env.fail(&worktree, &["list"]), "no_project");
}

#[test]
fn where_and_resolve_report_stage() {
    let mut env = TestEnv::new();
    let (checkout, worktree, _) = repo_with_worktree(&mut env);
    let config = checkout.join("tasks/.config.toml");
    let from_init = env.json(&checkout, &["where"]);
    assert_eq!(from_init["project"]["stage"], "experimental");
    for (declaration, stage, invalid) in [
        ("stage = \"pre-release\"\n", Some("pre-release"), false),
        ("", None, false),
        ("stage = 4\n", None, true),
        ("stage = \"preview\"\n", None, true),
    ] {
        std::fs::write(&config, format!("prefix = \"sci\"\n{declaration}")).unwrap();
        for dir in [&checkout, &worktree] {
            let out = env.json(dir, &["where"]);
            let row = &out["project"];
            assert_eq!(row["stage"], serde_json::json!(stage), "{out}");
            assert_eq!(row["registered"], true);
            assert_eq!(row["retired"], false);
            assert_eq!(row.get("stage_error").is_some(), invalid);
        }
        let out = env.json(&worktree, &["resolve", "sci"]);
        let row = &out["results"][0];
        assert_eq!(row["status"], "resolved", "{out}");
        let entry = &row["entry"];
        assert_eq!(entry["stage"], serde_json::json!(stage), "{out}");
        assert_eq!(entry.get("stage_error").is_some(), invalid);
    }

    let layout = tempfile::tempdir().unwrap();
    let root = layout.path();
    let code = root.join("code");
    let records = root.join("records");
    let overlay = root.join("overlay");
    for directory in [&code, &records, &overlay] {
        std::fs::create_dir(directory).unwrap();
        git(directory, &["init", "-q", "-b", "main"]);
        git(directory, &["commit", "--allow-empty", "-qm", "seed"]);
    }
    let side = root.join("side");
    git(
        &code,
        &["worktree", "add", "-qb", "side", side.to_str().unwrap()],
    );
    env.json(
        &overlay,
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            code.to_str().unwrap(),
        ],
    );
    for directory in [&code, &side] {
        let row = env.json(directory, &["where"]);
        assert_eq!(row["project"]["kind"], "linked", "{row}");
        assert_eq!(row["project"]["stage"], "experimental");
        assert_eq!(row["project"]["registered"], true);
    }

    env.json(&overlay, &["unregister", "lnk"]);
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
    for directory in [&code, &side] {
        let row = env.json(directory, &["where"]);
        assert_eq!(row["project"]["kind"], "detached", "{row}");
        assert_eq!(row["project"]["stage"], "experimental");
        assert_eq!(row["project"]["registered"], true);
    }
    let resolved = env.json(&side, &["resolve", "det"]);
    assert_eq!(resolved["results"][0]["entry"]["stage"], "experimental");

    let outside = tempfile::tempdir().unwrap();
    let root = outside.path();
    git(root, &["init", "-q", "-b", "main"]);
    std::fs::create_dir(root.join("tasks")).unwrap();
    std::fs::write(
        root.join("tasks/.config.toml"),
        "prefix = \"sci\"\nstage = \"supported\"\n",
    )
    .unwrap();
    let local = env.json(root, &["where"]);
    assert_eq!(local["project"]["stage"], "supported");
    assert_eq!(local["project"]["registered"], false);
    std::fs::write(
        root.join("tasks/.config.toml"),
        "prefix = \"det\"\nstage = \"supported\"\n",
    )
    .unwrap();
    let unrelated = env.json(root, &["where"]);
    assert_eq!(unrelated["project"]["registered"], false, "{unrelated}");

    std::fs::create_dir(side.join("tasks")).unwrap();
    std::fs::write(side.join("tasks/.config.toml"), "prefix = \"det\"\n").unwrap();
    assert_eq!(env.fail(&side, &["where"]), "records_moved");
}

#[test]
fn where_and_resolve_report_the_project_color() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let plain = env.init("plain");
    let id = id_of(env.json(&sci, &["add", "Science"]));
    write_project_color(&sci, "sci", "#aBCdEf");

    assert_eq!(env.json(&sci, &["where"])["project"]["color"], "#abcdef");
    let unset = env.json(&plain, &["where"]);
    assert!(unset["project"].get("color").is_none(), "{unset}");

    let file = sci.join("tasks").join(format!("{id}.md"));
    let out = env.json(
        &plain,
        &[
            "resolve",
            &id,
            "sci",
            file.to_str().unwrap(),
            "plain",
            plain.to_str().unwrap(),
        ],
    );
    let colors: Vec<_> = out["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            assert_eq!(row["status"], "resolved", "{row}");
            row.get("color").cloned()
        })
        .collect();
    let abcdef = Some(serde_json::json!("#abcdef"));
    assert_eq!(
        colors,
        [abcdef.clone(), abcdef.clone(), abcdef, None, None],
        "{out}"
    );
    assert_eq!(out["warnings"], serde_json::json!([]));
}

#[test]
fn resolve_reports_the_live_projects_color_for_a_retired_prefix() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Science"]));
    write_project_color(&sci, "sci", "#123456");
    env.json(&sci, &["rename", "sci", "science"]);

    let out = env.json(&sci, &["resolve", &id, "sci"]);
    for row in out["results"].as_array().unwrap() {
        assert_eq!(row["alias"], "sci", "{row}");
        assert_eq!(row["color"], "#123456", "{row}");
    }
}

#[test]
fn resolve_omits_the_color_it_cannot_read_and_still_resolves() {
    let mut env = TestEnv::new();
    let plain = env.init("plain");
    let gone = env.init("gone");
    let bad = env.init("bad");
    write_project_color(&gone, "gone", "#123456");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    write_project_color(&bad, "bad", "red");

    let out = env.json(&plain, &["resolve", "gone", "bad"]);
    for row in out["results"].as_array().unwrap() {
        assert_eq!(row["status"], "resolved", "{row}");
        assert!(row.get("color").is_none(), "{row}");
    }
    let warnings = out["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 3, "{out}");
    let warning = warnings[0].as_str().unwrap();
    assert!(
        warning.starts_with("bad: ") && warning.contains("its color is not reported"),
        "{warning}"
    );
    for (index, prefix) in [(1, "bad"), (2, "gone")] {
        let row = out["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["prefix"] == prefix)
            .unwrap();
        let error = row["entry_error"].as_str().unwrap();
        assert!(
            error.contains(if prefix == "bad" {
                "must be #RRGGBB"
            } else {
                "paired with no records directory"
            }),
            "{error}"
        );
        assert_eq!(warnings[index], format!("{prefix}: {error}"));
    }
}

#[test]
fn init_force_repoints_a_prefix_and_unregister_frees_it() {
    let mut env = TestEnv::new();
    let first = env.init("sci");
    let second = tempfile::tempdir().unwrap();
    let second = second.path().canonicalize().unwrap();

    // the conflict is an error that names both remedies
    let out = env
        .cmd(&second)
        .args(["init", "--prefix", "sci"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "config");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(detail.contains(first.to_str().unwrap()), "{detail}");
    assert!(detail.contains("--force"), "{detail}");
    assert!(detail.contains("tasks unregister sci"), "{detail}");
    assert!(
        !second.join("tasks").exists(),
        "a refused init writes nothing"
    );

    // --force re-points and warns with the displaced root
    let forced = env.json(&second, &["init", "--prefix", "sci", "--force"]);
    assert_eq!(forced["prefix"], "sci");
    assert_eq!(forced["root"], second.to_str().unwrap());
    let warnings = forced["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains(first.to_str().unwrap())),
        "{forced}"
    );

    // the re-point took effect: a foreign id now resolves through the new root
    let moved = id_of(env.json(&second, &["add", "Moved"]));
    let other = env.init("fam");
    let shown = env.json(&other, &["show", &moved]);
    assert_eq!(shown["task"]["title"], "Moved");

    // re-pointing at the same root displaces nothing, so there is nothing to warn about
    let again = env.json(&second, &["init", "--prefix", "sci", "--force"]);
    assert!(
        !again["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("registered")),
        "{again}"
    );

    // unregister works from outside any project and frees the prefix
    let nowhere = tempfile::tempdir().unwrap();
    let dropped = env.json(nowhere.path(), &["unregister", "sci"]);
    assert_eq!(dropped["prefix"], "sci");
    assert_eq!(dropped["root"], second.to_str().unwrap());
    assert_eq!(
        env.fail(nowhere.path(), &["unregister", "sci"]),
        "config",
        "removing an absent prefix is an error, not a silent no-op"
    );
    assert_eq!(env.fail(&other, &["show", &moved]), "unresolvable_id");
    assert!(
        second.join("tasks/.config.toml").is_file(),
        "unregister edits the registry only; project files are untouched"
    );

    // and the prefix is claimable again without --force
    env.json(&second, &["init", "--prefix", "sci"]);
    assert_eq!(
        env.json(&other, &["show", &moved])["task"]["title"],
        "Moved"
    );

    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "unregister", "sci"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "sci");
}

#[test]
fn unregister_takes_the_aliases_with_it_and_init_respects_them() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.init("fam");
    alias_registry(&env, "old", "fam");

    // A retired name is taken: init cannot claim it.
    let fresh = tempfile::tempdir().unwrap();
    assert_eq!(
        env.fail(fresh.path(), &["init", "--prefix", "old"]),
        "config"
    );
    assert_eq!(
        env.fail(fresh.path(), &["init", "--prefix", "old", "--force"]),
        "config"
    );

    // Unregistering the alias itself is refused, pointing at the live name.
    assert_eq!(env.fail(&sci, &["unregister", "old"]), "config");

    // Unregistering the project drops its aliases and says so.
    let value = env.json(&sci, &["unregister", "fam"]);
    assert_eq!(value["aliases"], serde_json::json!(["old"]));
    // The registry is loadable afterwards: no dangling alias.
    assert_eq!(env.json(&sci, &["list"])["tasks"], serde_json::json!([]));
}

#[test]
fn root_prints_the_registered_root_of_an_id() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["root", "sci-000000"]);
    assert_eq!(v["prefix"], "sci");
    assert_eq!(v["root"], sci.to_str().unwrap());
    assert_eq!(v["warnings"], serde_json::json!([]));
    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "root", "sci-000000"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        sci.to_str().unwrap()
    );
    assert_eq!(
        env.fail(nowhere.path(), &["root", "zzz-000000"]),
        "unresolvable_id"
    );
    assert_eq!(env.fail(nowhere.path(), &["root", "bogus"]), "invalid_id");

    let mut other_env = TestEnv::new();
    let unregistered = other_env.init("lon");
    let v = env.json(&unregistered, &["root", "sci-000000"]);
    assert_eq!(
        v["warnings"],
        serde_json::json!(["current project lon is not registered"])
    );
}

#[test]
fn a_retired_prefix_resolves_to_its_live_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let id = id_of(env.json(&fam, &["add", "Far", "-p", "2"]));
    alias_registry(&env, "old", "fam");

    let retired = format!("old-{}", id.split_once('-').unwrap().1);
    // `root` resolves the *project* from the prefix, which is all this task delivers.
    assert_eq!(env.json(&sci, &["root", &retired])["prefix"], "fam");

    // --project takes a retired name too: it is a name of the project.
    let v = env.json(&sci, &["list", "--project", "old"]);
    assert_eq!(v["tasks"][0]["id"], id, "{v}");
}

#[test]
fn a_retired_id_is_one_task_for_routing_dedup_and_removal() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A", "-p", "2"]));
    let b = id_of(env.json(&sci, &["add", "B", "-p", "2"]));
    alias_registry(&env, "old", "sci");
    let retired_a = format!("old-{}", a.split_once('-').unwrap().1);
    let retired_b = format!("old-{}", b.split_once('-').unwrap().1);

    assert_eq!(env.json(&sci, &["show", &retired_a])["task"]["id"], a);
    assert_eq!(
        env.json(&sci, &["list", "--parent", &retired_a])["tasks"],
        serde_json::json!([])
    );

    env.json(
        &sci,
        &["note", &retired_a, "written through the retired name"],
    );
    let shown = env.json(&sci, &["show", &a]);
    assert_eq!(
        shown["task"]["notes"][1]["text"],
        "written through the retired name"
    );

    env.json(&sci, &["dep", &a, "--on", &retired_b]);
    assert_eq!(env.json(&sci, &["show", &a])["task"]["depends"][0], b);

    env.json(&sci, &["dep", &a, "--on", &b]);
    assert_eq!(
        env.json(&sci, &["show", &a])["task"]["depends"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    assert_eq!(env.fail(&sci, &["dep", &a, "--on", &retired_a]), "cycle");

    env.json(&sci, &["dep", &a, "--rm", &retired_b]);
    assert!(
        env.json(&sci, &["show", &a])["task"]
            .get("depends")
            .is_none()
    );
}

#[test]
fn projects_lists_the_registry_with_reachability_and_counts() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let a = id_of(env.json(&sci, &["add", "A"]));
    env.json(&sci, &["add", "B", "--status", "idea"]);
    env.json(&sci, &["done", &a]);
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    let nowhere = tempfile::tempdir().unwrap();
    let v = env.json(nowhere.path(), &["projects"]);
    let rows = v["projects"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["prefix"], "fam");
    assert_eq!(rows[0]["reachable"], false);
    assert_eq!(rows[0]["counts"], serde_json::Value::Null);
    assert_eq!(rows[1]["prefix"], "sci");
    assert_eq!(rows[1]["root"], sci.to_str().unwrap());
    assert_eq!(rows[1]["reachable"], true);
    assert_eq!(rows[1]["counts"]["idea"], 1);
    assert_eq!(rows[1]["counts"]["done"], 1);
    assert_eq!(v["warnings"], serde_json::json!([]));
    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "projects"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("fam") && text.contains("unreachable"),
        "{text}"
    );
    assert!(
        text.lines().next().unwrap().starts_with("project"),
        "{text}"
    );
    assert_eq!(
        text.matches("idea").count(),
        1,
        "one header, not one per row: {text}"
    );

    std::fs::write(fam.join("tasks/.config.toml"), "not toml = [").unwrap();
    assert_eq!(env.fail(nowhere.path(), &["projects"]), "config");

    // the shared registry warnings apply here too
    let fresh = TestEnv::new();
    let v = fresh.json(nowhere.path(), &["projects"]);
    assert_eq!(v["projects"], serde_json::json!([]));
    assert_eq!(v["warnings"], serde_json::json!(["registry is empty"]));
}

#[test]
fn projects_total_and_activity_count_closed_tasks() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A"]));
    env.json(&sci, &["done", &a]);
    let closed = env.json(&sci, &["show", &a]);
    let nowhere = tempfile::tempdir().unwrap();

    // the project's only task is done: a total or an activity date that skipped closed
    // tasks would report 0 and null here.
    let v = env.json(nowhere.path(), &["projects"]);
    let row = &v["projects"][0];
    assert_eq!(row["total"], 1, "{v}");
    assert_eq!(row["last_activity"], closed["task"]["updated"], "{v}");
}

#[test]
fn projects_total_and_activity_report_absence_apart_from_emptiness() {
    let mut env = TestEnv::new();
    let empty = env.init("fam");
    let gone = env.init("sci");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    let nowhere = tempfile::tempdir().unwrap();

    let v = env.json(nowhere.path(), &["projects"]);
    let rows = v["projects"].as_array().unwrap();
    assert_eq!(rows[0]["prefix"], "fam");
    assert_eq!(rows[0]["root"], empty.to_str().unwrap());
    // registered and scanned, holding nothing: a real zero and no activity yet
    assert_eq!(rows[0]["total"], 0, "{v}");
    assert_eq!(rows[0]["last_activity"], serde_json::Value::Null, "{v}");
    // never scanned: absent data, reported the way `counts` already reports it
    assert_eq!(rows[1]["prefix"], "sci");
    assert_eq!(rows[1]["reachable"], false);
    assert_eq!(rows[1]["total"], serde_json::Value::Null, "{v}");
    assert_eq!(rows[1]["last_activity"], serde_json::Value::Null, "{v}");
}

#[test]
fn projects_pretty_prints_one_header_and_aligned_columns() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "B", "--status", "idea"]);
    let a = id_of(env.json(&sci, &["add", "A"]));
    env.json(&sci, &["done", &a]);
    let day = env.json(&sci, &["show", &a])["task"]["updated"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    let nowhere = tempfile::tempdir().unwrap();

    let text = env.pretty(nowhere.path(), &["projects"]);
    let mut lines = text.lines();
    assert_eq!(
        lines.next().unwrap(),
        "project  idea  todo  doing  blocked  shelved  total  activity"
    );
    // header-width columns, two-space gutters, counts right-aligned under their labels
    assert_eq!(
        lines.next().unwrap(),
        format!(
            "{:<7}  {:>4}  {:>4}  {:>5}  {:>7}  {:>7}  {:>5}  {day}",
            "sci", 1, 0, 0, 0, 0, 2
        )
    );
}

#[test]
fn projects_pretty_marks_an_unreachable_row_without_breaking_the_grid() {
    let mut env = TestEnv::new();
    env.init("sci");
    let gone = env.init("fam");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    let nowhere = tempfile::tempdir().unwrap();

    let text = env.pretty(nowhere.path(), &["projects"]);
    let row = text.lines().find(|l| l.starts_with("fam")).unwrap();
    assert_eq!(
        row,
        format!(
            "{:<7}  {:>4}  {:>4}  {:>5}  {:>7}  {:>7}  {:>5}  unreachable",
            "fam", "-", "-", "-", "-", "-", "-"
        ),
        "{text}"
    );
}

#[test]
fn projects_pretty_reveals_closed_columns_on_request() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A"]));
    env.json(&sci, &["done", &a]);
    let nowhere = tempfile::tempdir().unwrap();

    let plain = env.pretty(nowhere.path(), &["projects"]);
    assert!(
        !plain.contains("done"),
        "closed columns are hidden: {plain}"
    );
    assert!(!plain.contains("dropped"), "{plain}");
    // the one done task is still accounted for, in total
    assert!(plain.lines().nth(1).unwrap().contains(" 1"), "{plain}");

    let opened = env.pretty(nowhere.path(), &["projects", "--closed"]);
    assert_eq!(
        opened.lines().next().unwrap(),
        "project  idea  todo  doing  blocked  shelved  done  dropped  moved  total  activity"
    );
}

#[test]
fn projects_pretty_reveals_roots_on_request() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let nowhere = tempfile::tempdir().unwrap();

    let plain = env.pretty(nowhere.path(), &["projects"]);
    assert!(!plain.contains(sci.to_str().unwrap()), "{plain}");

    let with_paths = env.pretty(nowhere.path(), &["projects", "--paths"]);
    assert!(
        with_paths.lines().next().unwrap().ends_with("root"),
        "{with_paths}"
    );
    assert!(
        with_paths
            .lines()
            .nth(1)
            .unwrap()
            .ends_with(sci.to_str().unwrap()),
        "{with_paths}"
    );
}

#[test]
fn projects_pretty_paints_counts_by_status_and_dims_zeros() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "B", "--status", "idea"]);
    let nowhere = tempfile::tempdir().unwrap();

    let out = env
        .cmd(nowhere.path())
        .args(["--pretty", "--color", "always", "projects"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let row = text.lines().nth(1).unwrap();
    // idea is 1: painted in the idea role, the same blue `list` and `show` use
    assert!(row.contains("\u{1b}[34m1\u{1b}[0m"), "{row:?}");
    // blocked is 0: dimmed whatever the column, so a red 0 does not read as an alarm
    assert!(row.contains("\u{1b}[2m0\u{1b}[0m"), "{row:?}");
    // total carries no status; activity is a date and takes the recency role
    assert!(row.contains("      1  \x1b[38;2;0;215;255m"), "{row:?}");
    assert!(row.ends_with("\x1b[0m"), "{row:?}");
}

#[test]
fn projects_sort_is_command_level_and_reorders_the_json() {
    let mut env = TestEnv::new();
    let small = env.init("aaa");
    let big = env.init("zzz");
    env.json(&small, &["add", "one"]);
    for title in ["one", "two", "three"] {
        env.json(&big, &["add", title]);
    }
    let nowhere = tempfile::tempdir().unwrap();
    let prefixes = |v: &serde_json::Value| -> Vec<String> {
        v["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["prefix"].as_str().unwrap().to_string())
            .collect()
    };

    let v = env.json(nowhere.path(), &["projects"]);
    assert_eq!(prefixes(&v), ["aaa", "zzz"], "prefix is the default order");
    // the reorder reaches JSON, not just the table: this is a command-level option
    let v = env.json(nowhere.path(), &["projects", "--sort", "size"]);
    assert_eq!(prefixes(&v), ["zzz", "aaa"]);
    let v = env.json(nowhere.path(), &["projects", "--sort", "size", "--reverse"]);
    assert_eq!(prefixes(&v), ["aaa", "zzz"]);

    // the task-shaped keys are not project keys
    let err = env.usage(nowhere.path(), &["projects", "--sort", "updated"]);
    assert!(err.contains("--sort") && err.contains("updated"), "{err}");
}

#[test]
fn write_commands_follow_the_id_prefix_across_projects() {
    let mut env = TestEnv::new();
    let ops = env.init("ops");
    let fam = env.init("fam");
    let groundwork = id_of(env.json(&ops, &["add", "Groundwork"]));
    let piece = id_of(env.json(&ops, &["add", "Fam piece", "--project", "fam"]));

    // every id-taking write runs from the hub, against the project the prefix names
    env.json(&ops, &["note", &piece, "from the hub"]);
    env.json(&ops, &["dep", &piece, "--on", &groundwork]);
    env.json(&ops, &["edit", &piece, "--tag", "audit"]);
    env.json(&ops, &["start", &piece]);
    env.json(&ops, &["block", &piece, "waiting"]);
    env.json(&ops, &["unblock", &piece]);

    let shown = env.json(&fam, &["show", &piece]);
    assert_eq!(shown["task"]["tags"][0], "audit");
    assert_eq!(shown["task"]["depends"][0], groundwork);
    assert_eq!(shown["task"]["notes"][1]["text"], "from the hub");
    assert_eq!(shown["task"]["status"], "todo");

    // the claim landed in the target project's store, not the caller's
    env.json(&ops, &["start", &piece]);
    let claims = std::fs::read_to_string(env.claim_store("fam")).unwrap();
    assert!(claims.contains(&piece), "{claims}");
    assert!(!env.claim_store("ops").exists());
    env.json(&ops, &["done", &groundwork]);
    env.json(&ops, &["done", &piece, "landed"]);
    assert_eq!(env.json(&fam, &["show", &piece])["task"]["status"], "done");

    // a matching prefix uses the local checkout, not the registry root
    let displaced = env.init_forced("ops");
    let local = id_of(env.json(&displaced, &["add", "Local"]));
    env.json(&displaced, &["note", &local, "stays put"]);
    assert!(displaced.join(format!("tasks/{local}.md")).is_file());
    assert!(!ops.join(format!("tasks/{local}.md")).exists());

    // an id whose prefix no project claims is unresolvable, not task_not_found
    assert_eq!(
        env.fail(&ops, &["note", "zzz-000001", "x"]),
        "unresolvable_id"
    );
    // a foreign id is still resolved through the registry, so a missing file is that
    assert_eq!(
        env.fail(&ops, &["note", "fam-000001", "x"]),
        "task_not_found"
    );
    // with no local project, the prefix still names the target
    let nowhere = tempfile::tempdir().unwrap();
    env.json(nowhere.path(), &["note", &piece, "from outside"]);
    assert_eq!(
        env.json(&fam, &["show", &piece])["task"]["notes"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["text"],
        "from outside"
    );
}

#[test]
fn id_commands_route_from_outside_every_project() {
    let mut env = TestEnv::new();
    let fam = env.init("fam");
    let nowhere = tempfile::tempdir().unwrap();
    let id = id_of(env.json(&fam, &["add", "Available everywhere"]));

    for command in ["show", "note", "start"] {
        assert_eq!(
            env.complete(nowhere.path(), "bash", 2, &["tasks", command, "fam-"]),
            [id.as_str()]
        );
    }
    assert_eq!(env.json(nowhere.path(), &["show", &id])["task"]["id"], id);
    assert_eq!(
        env.json(nowhere.path(), &["tree", &id])["nodes"][0]["id"],
        id
    );
    env.json(nowhere.path(), &["start", &id]);
    let shown = env.json(&fam, &["show", &id]);
    assert_eq!(shown["task"]["status"], "doing");
    assert!(shown["claim"].is_object(), "{shown}");
    assert!(
        env.read(&fam, &format!("tasks/{id}.md"))
            .contains("status: doing")
    );
    assert!(!nowhere.path().join("tasks").exists());

    alias_registry(&env, "old", "fam");
    let retired = id.replacen("fam-", "old-", 1);
    env.json(nowhere.path(), &["note", &retired, "via retired prefix"]);
    assert_eq!(
        env.json(nowhere.path(), &["show", &retired])["task"]["id"],
        id
    );

    for command in ["show", "tree", "start"] {
        assert_eq!(
            env.fail(nowhere.path(), &[command, "zzz-000001"]),
            "unresolvable_id"
        );
        assert_eq!(
            env.fail(nowhere.path(), &[command, "fam-000001"]),
            "task_not_found"
        );
    }
    assert_eq!(env.fail(nowhere.path(), &["tree"]), "no_project");
    // Feedback needs no local project; the target must still be registered.
    assert_eq!(
        env.fail(
            nowhere.path(),
            &[
                "feedback",
                "--project",
                "tasks",
                "Example",
                "--category",
                "gap"
            ]
        ),
        "config"
    );

    // A broken local config is an error, even when the id names a healthy registry root.
    write_doc(nowhere.path(), "tasks/.config.toml", "not valid toml");
    for command in ["show", "tree", "start"] {
        assert_eq!(env.fail(nowhere.path(), &[command, &id]), "config");
    }
}

#[test]
fn concurrent_registry_writes_do_not_lose_each_other() {
    let env = TestEnv::new();
    let dirs: Vec<_> = (0..2).map(|_| tempfile::tempdir().unwrap()).collect();
    let lock_path = env.home.path().join(".config/tasks/projects.lock");
    std::fs::create_dir_all(lock_path.parent().unwrap()).unwrap();
    let held = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .unwrap();
    held.lock().unwrap();
    let mut children: Vec<_> = ["aaa", "bbb"]
        .iter()
        .zip(&dirs)
        .map(|(prefix, dir)| {
            env.raw(dir.path())
                .args(["init", "--prefix", prefix])
                .spawn()
                .unwrap()
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));
    let blocked = children
        .iter_mut()
        .all(|child| child.try_wait().unwrap().is_none());
    drop(held);
    let outputs: Vec<_> = children
        .into_iter()
        .map(|child| reap(child, REAP))
        .collect();
    assert!(blocked, "a registry writer ran without the lock");
    for output in outputs {
        assert!(output.unwrap().status.success());
    }
    let text = env.read(env.home.path(), ".config/tasks/projects.toml");
    assert!(text.contains("aaa = ") && text.contains("bbb = "), "{text}");
}

#[test]
fn unregister_reloads_the_registry_after_waiting_for_its_lock() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let held = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(env.home.path().join(".config/tasks/projects.lock"))
        .unwrap();
    held.lock().unwrap();
    let mut child = env.raw(&sci).args(["unregister", "sci"]).spawn().unwrap();
    let blocked = !wait_bounded(&mut child, Duration::from_millis(300));
    alias_registry(&env, "family", "fam");
    drop(held);
    let out = reap(child, REAP).unwrap();
    assert!(blocked, "unregister ignored the registry lock");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        env.json(&fam, &["root", "family-000001"])["root"],
        fam.to_str().unwrap()
    );
}

#[test]
fn a_registry_naming_an_unregistered_group_member_fails_to_load() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let path = env.home.path().join(".config/tasks/projects.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("\n[groups]\nmix = [\"sci\", \"gone\"]\n");
    std::fs::write(&path, text).unwrap();
    let error = error_of(&env, &sci, &["list"]);
    assert_eq!(error["error"]["kind"], "config");
    let detail = error["error"]["detail"].as_str().unwrap();
    assert!(
        detail.contains("\"mix\"") && detail.contains("\"gone\""),
        "{detail}"
    );
}

#[test]
fn group_set_rm_and_groups_manage_named_project_sets() {
    let mut env = TestEnv::new();
    env.init("sci");
    let fam = env.init("fam");
    alias_registry(&env, "old", "fam");
    let nowhere = tempfile::tempdir().unwrap();
    assert_eq!(
        env.json(nowhere.path(), &["groups"]),
        serde_json::json!({"groups": [], "warnings": []})
    );

    // A retired prefix resolves to its live one, and a repeated prefix is stored once.
    assert_eq!(
        env.json(nowhere.path(), &["group", "set", "vf", "sci", "old", "sci"]),
        serde_json::json!({"name": "vf", "members": ["fam", "sci"], "warnings": []})
    );
    let registry: toml::Value = toml::from_str(
        &std::fs::read_to_string(env.home.path().join(".config/tasks/projects.toml")).unwrap(),
    )
    .unwrap();
    let stored: Vec<&str> = registry["groups"]["vf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| member.as_str().unwrap())
        .collect();
    assert_eq!(stored, ["fam", "sci"]);

    // set replaces; groups lists every group with each member's reachability.
    env.json(nowhere.path(), &["group", "set", "vf", "sci"]);
    env.json(nowhere.path(), &["group", "set", "pair", "fam", "sci"]);
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    assert_eq!(
        env.json(nowhere.path(), &["groups"])["groups"],
        serde_json::json!([
            {"name": "pair", "members": [
                {"prefix": "fam", "reachable": false},
                {"prefix": "sci", "reachable": true},
            ]},
            {"name": "vf", "members": [{"prefix": "sci", "reachable": true}]},
        ])
    );
    assert_eq!(
        env.pretty(nowhere.path(), &["groups"]).trim_end(),
        "pair  fam (unreachable), sci\nvf  sci"
    );

    let removed = env.json(nowhere.path(), &["group", "rm", "pair"]);
    assert_eq!(removed["members"], serde_json::json!(["fam", "sci"]));
    assert_eq!(
        env.fail(nowhere.path(), &["group", "rm", "pair"]),
        "unknown_group"
    );
    assert_eq!(
        env.pretty(nowhere.path(), &["group", "rm", "vf"]).trim(),
        "vf"
    );
    assert_eq!(
        env.json(nowhere.path(), &["groups"])["groups"],
        serde_json::json!([])
    );
}

#[test]
fn group_set_refuses_bad_or_colliding_names_and_unknown_members() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.init("fam");
    alias_registry(&env, "old", "fam");
    for name in ["", "Bad", "under_score", "sp ace"] {
        assert_eq!(
            env.fail(&sci, &["group", "set", name, "sci"]),
            "validation",
            "{name:?}"
        );
    }
    assert_eq!(
        env.fail(&sci, &["group", "set", "fam", "sci"]),
        "validation",
        "a live prefix"
    );
    assert_eq!(
        env.fail(&sci, &["group", "set", "old", "sci"]),
        "validation",
        "a retired prefix"
    );
    assert_eq!(
        env.fail(&sci, &["group", "set", "vf", "sci", "nope"]),
        "config"
    );
    env.usage(&sci, &["group", "set", "vf"]);
    assert_eq!(env.json(&sci, &["groups"])["groups"], serde_json::json!([]));
    env.json(&sci, &["group", "set", "data-2", "sci"]);
}

#[test]
fn init_refuses_a_prefix_that_names_a_group() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["group", "set", "vf", "sci"]);
    let fresh = tempfile::tempdir().unwrap();
    assert_eq!(
        env.fail(fresh.path(), &["init", "--prefix", "vf"]),
        "config"
    );
    assert_eq!(
        env.fail(fresh.path(), &["init", "--prefix", "vf", "--force"]),
        "config"
    );
    assert!(
        !fresh.path().join("tasks").exists(),
        "a refused init writes nothing"
    );
}

#[test]
fn unregister_removes_the_prefix_from_groups_and_deletes_emptied_ones() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.init("fam");
    env.json(&sci, &["group", "set", "pair", "sci", "fam"]);
    env.json(&sci, &["group", "set", "solo", "fam"]);
    let out = env.json(&sci, &["unregister", "fam"]);
    assert_eq!(
        out["warnings"],
        serde_json::json!(["group solo lost its last member fam and was deleted"])
    );
    assert_eq!(
        env.json(&sci, &["groups"])["groups"],
        serde_json::json!([{"name": "pair", "members": [{"prefix": "sci", "reachable": true}]}])
    );
    // The saved registry loads: no dangling member.
    assert_eq!(env.json(&sci, &["list"])["tasks"], serde_json::json!([]));
}

#[test]
fn group_scopes_the_read_views_to_its_members() {
    let mut env = TestEnv::new();
    let (sci, fam, ops) = grouped_projects(&mut env);
    let s = id_of(env.json(&sci, &["add", "S", "-p", "1"]));
    let f = id_of(env.json(&fam, &["add", "F", "-p", "2"]));
    let o = id_of(env.json(&ops, &["add", "O", "-p", "0", "--tag", "only-ops"]));
    let nowhere = tempfile::tempdir().unwrap();

    let ready = env.json(nowhere.path(), &["ready", "--group", "vf"]);
    let ids: Vec<&str> = ready["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [s.as_str(), f.as_str()]);
    assert_eq!(
        env.json(nowhere.path(), &["next", "--group", "vf"])["next"]["task"]["id"],
        s,
        "ops's P0 is outside the group"
    );

    let prime = env.json(nowhere.path(), &["prime", "--group", "vf"]);
    assert_eq!(prime["group"], "vf");
    assert_eq!(prime["prefix"], serde_json::Value::Null);
    assert_eq!(prime["projects"], serde_json::json!(["fam", "sci"]));
    assert!(!prime["ready"].to_string().contains(&o), "{prime}");
    assert!(
        env.json(nowhere.path(), &["prime", "--all-projects"])
            .get("group")
            .is_none()
    );
    assert!(env.json(&sci, &["prime"]).get("group").is_none());
    let text = env.pretty(nowhere.path(), &["prime", "--group", "vf"]);
    assert!(text.starts_with("group vf: projects fam, sci\n"), "{text}");

    let tree = env.json(nowhere.path(), &["tree", "--group", "vf"]);
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 2, "{tree}");
    for command in ["list", "sample", "tree"] {
        let out = env.json(nowhere.path(), &[command, "--group", "vf"]);
        assert!(!out.to_string().contains(&o), "{command}: {out}");
    }
    let tags = env.json(nowhere.path(), &["tags", "--group", "vf"]);
    assert!(!tags.to_string().contains("only-ops"), "{tags}");

    // `lanes` flattens the same scope arguments.
    let lane = id_of(env.json(&ops, &["add", "Ops effort", "--lane"]));
    assert_eq!(
        env.json(nowhere.path(), &["lanes", "--group", "vf"])["lanes"],
        serde_json::json!([])
    );
    assert!(
        env.json(nowhere.path(), &["lanes", "--all-projects"])["lanes"]
            .to_string()
            .contains(&lane)
    );
}

#[test]
fn group_conflicts_with_the_other_scopes_and_an_unknown_name_is_unknown_group() {
    let mut env = TestEnv::new();
    let (sci, _, _) = grouped_projects(&mut env);
    for command in [
        "list", "ready", "next", "prime", "tree", "tags", "sample", "lanes",
    ] {
        env.usage(&sci, &[command, "--group", "vf", "--project", "sci"]);
        env.usage(&sci, &[command, "--group", "vf", "--all-projects"]);
        assert_eq!(
            env.fail(&sci, &[command, "--group", "nope"]),
            "unknown_group",
            "{command}"
        );
    }
    let id = id_of(env.json(&sci, &["add", "Goal"]));
    env.usage(&sci, &["tree", id.as_str(), "--group", "vf"]);
}

#[test]
fn a_group_whose_members_are_all_unreachable_warns_and_reads_empty() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["add", "S"]);
    env.json(&sci, &["group", "set", "away", "fam"]);
    std::fs::remove_file(fam.join("tasks/.config.toml")).unwrap();
    let nowhere = tempfile::tempdir().unwrap();
    for command in [
        "list", "ready", "next", "prime", "tree", "tags", "sample", "lanes",
    ] {
        let out = env.json(nowhere.path(), &[command, "--group", "away"]);
        let warnings = warnings_of(&out);
        assert!(
            warnings
                .iter()
                .any(|w| w.starts_with("project fam at ") && w.ends_with(" is unreachable")),
            "{command}: {warnings:?}"
        );
        assert!(
            !warnings
                .iter()
                .any(|w| w.starts_with("sci") || w.contains("project sci ")),
            "{command}: {warnings:?}"
        );
    }
    assert_eq!(
        env.json(nowhere.path(), &["ready", "--group", "away"])["tasks"],
        serde_json::json!([])
    );
    assert!(env.json(nowhere.path(), &["next", "--group", "away"])["next"].is_null());
    let prime = env.json(nowhere.path(), &["prime", "--group", "away"]);
    assert_eq!(prime["projects"], serde_json::json!([]));
    assert!(
        warnings_of(&prime)
            .iter()
            .any(|w| w == "fam: halt state unknown (registered checkout unreachable)"),
        "{prime}"
    );
}

#[test]
fn quiet_group_lists_only_member_parks_and_claims_keeps_its_single_scope() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    env.json(&sci, &["group", "set", "solo", "sci"]);
    let mine = id_of(env.json(&sci, &["add", "Capture here", "-p", "2"]));
    let theirs = id_of(env.json(&fam, &["add", "Capture there", "-p", "1"]));
    for (dir, id) in [(&sci, &mine), (&fam, &theirs)] {
        as_agent(&env, dir, "agent-a")
            .args([
                "park",
                id.as_str(),
                "run it",
                "--waiting-on",
                "user",
                "--reason",
                "quiet",
                "--minutes",
                "30",
            ])
            .assert()
            .success();
    }
    let nowhere = tempfile::tempdir().unwrap();
    let ids = |value: serde_json::Value| -> Vec<String> {
        value["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(
        ids(env.json(nowhere.path(), &["quiet"])),
        [theirs.clone(), mine.clone()]
    );
    assert_eq!(
        ids(env.json(nowhere.path(), &["quiet", "--group", "solo"])),
        std::slice::from_ref(&mine)
    );
    env.usage(
        nowhere.path(),
        &["quiet", "--group", "solo", "--project", "sci"],
    );
    env.usage(
        nowhere.path(),
        &["quiet", "--group", "solo", "--all-projects"],
    );
    assert_eq!(
        env.fail(nowhere.path(), &["quiet", "--group", "nope"]),
        "unknown_group"
    );
    // By contract claims fails rather than answering for part of the registry.
    env.usage(nowhere.path(), &["claims", "--group", "solo"]);
}

#[test]
fn init_force_repoints_away_from_a_registered_root_that_is_a_plain_file() {
    let mut env = TestEnv::new();
    env.init("aa");
    let file = env.home.path().join("plainfile");
    std::fs::write(&file, "").unwrap();
    let path = env.home.path().join(".config/tasks/projects.toml");
    let mut registry: toml::Value =
        toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    registry["projects"]["aa"] = toml::Value::String(file.display().to_string());
    std::fs::write(&path, toml::to_string(&registry).unwrap()).unwrap();
    let fresh = env.home.path().join("fresh");
    std::fs::create_dir(&fresh).unwrap();
    env.json(&fresh, &["init", "--prefix", "aa", "--force"]);
    let registry: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        std::path::Path::new(registry["projects"]["aa"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        fresh.canonicalize().unwrap()
    );
}

#[test]
fn a_registered_root_that_is_missing_or_a_file_is_named_as_such() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let file = env.home.path().join("plainfile");
    std::fs::write(&file, "").unwrap();
    let path = env.home.path().join(".config/tasks/projects.toml");
    let mut registry: toml::Value =
        toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let projects = registry["projects"].as_table_mut().unwrap();
    projects.insert("fl".into(), file.display().to_string().into());
    projects.insert(
        "gone".into(),
        env.home.path().join("moved").display().to_string().into(),
    );
    std::fs::write(&path, toml::to_string(&registry).unwrap()).unwrap();
    for (prefix, says) in [("fl", "not a directory"), ("gone", "not on this machine")] {
        let out = env
            .cmd(&sci)
            .args(["list", "--project", prefix])
            .output()
            .unwrap();
        let detail = error_detail(&out);
        assert!(detail.contains(says), "{prefix}: {detail}");
        assert!(
            !detail.contains("run `tasks init` there"),
            "{prefix}: {detail}"
        );
    }
}
