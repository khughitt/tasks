mod common;
use common::TestEnv;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// Git with an environment built key by key: nothing a hook exports reaches the fixture,
/// and `-C` is the only thing that chooses the repository.
fn git(home: &Path, dir: &Path, args: &[&str]) -> String {
    let mut command = std::process::Command::new("git");
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", home)
        .env("USER", "tester")
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t");
    for key in ["GIT_CEILING_DIRECTORIES", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let out = command.arg("-C").arg(dir).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// `git init -b main`, then, before the first write, the assertion that this repository is
/// the fixture: top level == dir and the git directory inside it. One README commit.
fn repo(home: &Path, base: &Path, name: &str) -> PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    git(home, &dir, &["init", "-q", "-b", "main"]);
    let top = git(home, &dir, &["rev-parse", "--show-toplevel"]);
    assert_eq!(Path::new(top.trim()), dir);
    let git_dir = git(home, &dir, &["rev-parse", "--absolute-git-dir"]);
    assert!(Path::new(git_dir.trim()).starts_with(&dir));
    std::fs::write(dir.join("README"), "x\n").unwrap();
    git(home, &dir, &["add", "README"]);
    git(home, &dir, &["commit", "-qm", "init"]);
    dir
}

pub struct Layout {
    _base: TempDir,
    pub base: PathBuf,
    /// The test home, as every git call takes it.
    pub home: PathBuf,
    /// The records root, a git repository.
    pub records: PathBuf,
    /// `<records>/<prefix>`, the project's records directory.
    pub project: PathBuf,
    /// The code checkout, a git repository with `.worktrees` linked to `base/storage/code`.
    pub code: PathBuf,
    /// A linked worktree of `code` on branch `wt`.
    pub wt: PathBuf,
}

impl Layout {
    pub fn git(&self, dir: &Path, args: &[&str]) -> String {
        git(&self.home, dir, args)
    }

    pub fn porcelain(&self, dir: &Path) -> String {
        self.git(dir, &["status", "--porcelain", "--ignored"])
    }
}

fn hook_cmd(env: &TestEnv, dir: &Path, code: &Path) -> assert_cmd::Command {
    let mut cmd = env.cmd(dir);
    cmd.env("GIT_DIR", code.join(".git"))
        .env("GIT_COMMON_DIR", code.join(".git"))
        .env("GIT_WORK_TREE", code)
        .env("GIT_INDEX_FILE", code.join(".git/index"));
    cmd
}

#[test]
fn hook_git_selectors_do_not_redirect_detached_record_commits() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::write(l.code.join("README"), "staged code\n").unwrap();
    l.git(&l.code, &["add", "README"]);
    let code_head = l.git(&l.code, &["rev-parse", "HEAD"]);
    let code_index = std::fs::read(l.code.join(".git/index")).unwrap();
    let out = hook_cmd(&env, &l.code, &l.code)
        .args(["add", "from a code hook"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let added: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = added["id"].as_str().unwrap();
    assert_eq!(
        l.git(&l.records, &["show", "--name-only", "--format=", "HEAD"])
            .trim(),
        format!("det/tasks/{id}.md"),
        "the record commits despite staged code: {added}"
    );
    assert_eq!(l.git(&l.records, &["status", "--porcelain"]), "");
    assert_eq!(l.git(&l.code, &["rev-parse", "HEAD"]), code_head);
    assert_eq!(
        std::fs::read(l.code.join(".git/index")).unwrap(),
        code_index
    );
}

#[test]
fn hook_git_selectors_do_not_hide_uncommitted_detached_records() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("commit = true", "commit = false")).unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "manual record commits"]);
    let added = env.json(&l.code, &["add", "uncommitted"]);
    let id = added["id"].as_str().unwrap();
    let out = hook_cmd(&env, &l.code, &l.code)
        .arg("prime")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let prime: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        prime["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| { w.as_str() == Some(&format!("uncommitted task files: tasks/{id}.md")) }),
        "{prime}"
    );
}

#[test]
fn hook_git_selectors_do_not_redirect_explicit_project_paths() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let foreign = repo(&l.home, &l.base, "foreign");
    for (dir, holds_records) in [(&l.code, false), (&l.project, true)] {
        let out = hook_cmd(&env, dir, &foreign).arg("where").output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let found: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(found["project"]["prefix"], "det", "{found}");
        assert_eq!(found["holds_records"], holds_records, "{found}");
    }
}

#[test]
fn hook_alternate_index_still_guards_the_detached_migration() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &["init", "--prefix", "det"]);
    l.git(&l.code, &["add", "tasks"]);
    l.git(&l.code, &["commit", "-qm", "in-tree records"]);
    register_by_hand(&env, &l, "det");
    let index = l.base.join("hook-index");
    let index_output = format!("--index-output={}", index.display());
    l.git(&l.code, &["read-tree", &index_output, "HEAD"]);
    l.git(&l.code, &["rm", "-r", "-q", "tasks"]);

    let run = || {
        hook_cmd(&env, &l.code, &l.code)
            .env("GIT_INDEX_FILE", &index)
            .arg("check")
            .output()
            .unwrap()
    };
    let out = run();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "records_moved", "{error}");

    l.git(&l.code, &["read-tree", &index_output, "--empty"]);
    let out = run();
    assert!(out.status.success(), "{out:?}");
}

#[test]
fn migration_guard_uses_the_code_repository_without_an_explicit_hook_index() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let foreign = repo(&l.home, &l.base, "foreign");
    env.json(&foreign, &["init", "--prefix", "other"]);
    l.git(&foreign, &["add", "tasks"]);
    l.git(&foreign, &["commit", "-qm", "foreign records"]);
    let out = hook_cmd(&env, &l.code, &foreign)
        .env_remove("GIT_INDEX_FILE")
        .arg("check")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

/// The repositories of a detached project named `prefix`: the records root and the code
/// checkout with a worktree. Nothing is written under `<records>/<prefix>` and nothing is
/// registered: `register` (or `register_by_hand`) does that.
pub fn layout(env: &mut TestEnv, prefix: &str) -> Layout {
    let home = env.home.path().to_path_buf();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let records = repo(&home, &base, "records");
    let code = repo(&home, &base, "code");
    std::fs::create_dir_all(base.join("storage/code")).unwrap();
    std::os::unix::fs::symlink("../storage/code", code.join(".worktrees")).unwrap();
    let project = records.join(prefix);
    git(
        &home,
        &code,
        &["worktree", "add", "-q", "-b", "wt", ".worktrees/wt"],
    );
    let wt = code.join(".worktrees/wt").canonicalize().unwrap();
    Layout {
        _base: tmp,
        base,
        home,
        records,
        project,
        code,
        wt,
    }
}

#[test]
fn opened_from_its_records_directory_a_detached_project_writes_and_commits_there() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let before = l.porcelain(&l.code);
    let added = env.json(&l.project, &["add", "first"]);
    let id = added["id"].as_str().unwrap().to_string();
    assert!(l.project.join(format!("tasks/{id}.md")).is_file());
    assert!(!l.code.join("tasks").exists());
    env.json(&l.project, &["note", &id, "n1"]);
    let doc = l.project.join("docs/specs/x-design.md");
    std::fs::create_dir_all(doc.parent().unwrap()).unwrap();
    std::fs::write(&doc, "# x\n").unwrap();
    // A record commit commits only what the command wrote.
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "spec"]);
    env.json(
        &l.project,
        &["edit", &id, "--spec", "docs/specs/x-design.md"],
    );
    let shown = env.json(&l.project, &["show", &id]);
    assert_eq!(shown["spec_path"], doc.display().to_string());
    assert_eq!(
        l.git(&l.records, &["log", "--format=%s", "-n", "1"]).trim(),
        format!("chore(tasks): edit {id}")
    );
    assert_eq!(
        l.git(&l.records, &["show", "--stat", "--format=", "HEAD"])
            .trim()
            .lines()
            .count(),
        2,
        "the record alone, and the summary line"
    );
    assert_eq!(l.porcelain(&l.records), "");
    assert_eq!(l.porcelain(&l.code), before);
}

#[test]
fn start_and_park_record_the_code_checkout_as_the_resume_root() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let id = env.json(&l.project, &["add", "first"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&l.project, &["start", &id]);
    env.json(&l.project, &["park", &id, "next", "--waiting-on", "agent"]);
    let store = std::fs::read_to_string(env.claim_store("det")).unwrap();
    assert!(
        store.contains(&l.code.display().to_string()),
        "the claim names the code checkout:\n{store}"
    );
    assert!(!store.contains(&l.project.display().to_string()), "{store}");
}

#[test]
fn commit_from_a_detached_project_commits_in_the_records_repository() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("commit = true", "commit = false")).unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "no auto commit"]);
    let before = l.porcelain(&l.code);
    let commits = l.git(&l.records, &["rev-list", "--count", "HEAD"]);
    let id = env.json(&l.project, &["add", "first"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        l.git(&l.records, &["rev-list", "--count", "HEAD"]),
        commits,
        "commit = false commits nothing on its own"
    );
    env.json(&l.project, &["commit"]);
    let after: u32 = l
        .git(&l.records, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(after, commits.trim().parse::<u32>().unwrap() + 1);
    assert!(
        l.git(&l.records, &["show", "--name-only", "--format=", "HEAD"])
            .contains(&format!("tasks/{id}.md"))
    );
    assert_eq!(l.porcelain(&l.code), before);
}

/// Registers `prefix` the way a person does: `init --records`, then the records commit.
pub fn register(env: &TestEnv, l: &Layout, prefix: &str) {
    env.json(
        &l.code,
        &[
            "init",
            "--prefix",
            prefix,
            "--records",
            l.records.to_str().unwrap(),
        ],
    );
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "init"]);
}

/// Registers `prefix` as a detached project without `init --records`, for a state that
/// command refuses: the config written by hand and committed in the records repository,
/// then the registry file written directly: [projects] prefix = code, [records] prefix =
/// project.
pub fn register_by_hand(env: &TestEnv, l: &Layout, prefix: &str) {
    let project = l.records.join(prefix);
    std::fs::create_dir_all(project.join("tasks")).unwrap();
    std::fs::write(
        project.join("tasks/.config.toml"),
        format!(
            "prefix = \"{prefix}\"\nstage = \"experimental\"\n\n[git]\ncommit = true\n\n[checkout]\npath = \"../../code\"\nkind = \"detached\"\n"
        ),
    )
    .unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "project"]);
    let path = env.home.path().join(".config/tasks/projects.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        format!(
            "[projects]\n{prefix} = {:?}\n\n[records]\n{prefix} = {:?}\n",
            l.code.display().to_string(),
            project.display().to_string()
        ),
    )
    .unwrap();
}

/// The registry file `register_by_hand` writes, with arbitrary text.
fn write_registry(env: &TestEnv, text: &str) {
    let path = env.home.path().join(".config/tasks/projects.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
}

/// The `error.detail` of a failing command, after asserting its kind.
fn fail_detail(env: &TestEnv, dir: &Path, args: &[&str], kind: &str) -> String {
    assert_eq!(env.fail(dir, args), kind, "{args:?}");
    let out = env.raw(dir).args(args).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    v["error"]["detail"].as_str().unwrap().to_string()
}

#[test]
fn a_detached_project_opens_from_its_checkout_its_worktree_and_its_records_directory() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let id = env.json(&l.code, &["add", "from code"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(l.project.join(format!("tasks/{id}.md")).is_file());
    assert!(!l.code.join("tasks").exists());
    let from_wt = env.json(&l.wt, &["show", &id]);
    assert_eq!(from_wt["task"]["title"], "from code");
    std::fs::create_dir_all(l.code.join("src")).unwrap();
    let from_deep = env.json(&l.code.join("src"), &["list"]);
    assert_eq!(from_deep["tasks"].as_array().unwrap().len(), 1);
    env.json(&l.project, &["note", &id, "from records"]);
    // start from the worktree records the worktree as the resume root
    env.json(&l.wt, &["start", &id]);
    let store = std::fs::read_to_string(env.claim_store("det")).unwrap();
    assert!(
        store.contains(&format!("worktree = {:?}", l.wt.display().to_string())),
        "{store}"
    );
}

#[test]
fn a_branch_that_still_tracks_the_config_is_records_moved() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::create_dir_all(l.wt.join("tasks")).unwrap();
    std::fs::write(l.wt.join("tasks/.config.toml"), "prefix = \"det\"\n").unwrap();
    l.git(&l.wt, &["add", "tasks"]);
    l.git(&l.wt, &["commit", "-qm", "old in-tree records"]);
    let detail = fail_detail(&env, &l.wt, &["list"], "records_moved");
    assert!(
        detail.contains(&l.project.display().to_string()),
        "{detail}"
    );
    assert!(detail.contains("rebase or merge"), "{detail}");
    assert_eq!(
        env.fail(&l.wt, &["note", "det-000000", "x"]),
        "records_moved"
    );
    // the main checkout, which holds no config, still opens the detached project
    env.json(&l.code, &["list"]);
}

#[test]
fn a_registered_root_without_config_or_pairing_is_records_unpaired() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    write_registry(
        &env,
        &format!("[projects]\ndet = {:?}\n", l.code.display().to_string()),
    );
    let detail = fail_detail(&env, &l.code, &["list"], "records_unpaired");
    assert!(
        detail.contains("tasks init --prefix det --records"),
        "{detail}"
    );
}

#[test]
fn an_in_tree_project_reached_from_a_worktree_without_its_tasks_dir_stays_no_project() {
    let env = TestEnv::new();
    let home = env.home.path().to_path_buf();
    let tmp = tempfile::tempdir().unwrap();
    let base = tmp.path().canonicalize().unwrap();
    let itr = repo(&home, &base, "itr");
    env.json(&itr, &["init", "--prefix", "itr"]);
    git(&home, &itr, &["add", "-A"]);
    git(&home, &itr, &["commit", "-qm", "records"]);
    let orphan = base.join("orphan");
    git(
        &home,
        &itr,
        &[
            "worktree",
            "add",
            "-q",
            "--orphan",
            "-b",
            "orphan",
            orphan.to_str().unwrap(),
        ],
    );
    assert!(!orphan.join("tasks").exists());
    assert_eq!(env.fail(&orphan, &["list"]), "no_project");
}

#[test]
fn a_retirement_declared_in_the_registered_records_binds_an_older_records_worktree() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let old = l.base.join("records-old");
    l.git(
        &l.records,
        &["worktree", "add", "-q", "-b", "old", old.to_str().unwrap()],
    );
    let old_project = old.join("det");
    assert!(old_project.join("tasks/.config.toml").is_file());
    let code = l.code.to_str().unwrap();
    env.json(&l.base, &["-C", code, "retire", "--reason", "over"]);
    assert!(
        std::fs::read_to_string(l.project.join("tasks/.config.toml"))
            .unwrap()
            .contains("[retired]"),
        "the registered records directory holds the retirement"
    );
    assert_eq!(env.fail(&old_project, &["add", "late"]), "retired_project");
    assert_eq!(env.fail(&l.code, &["add", "late"]), "retired_project");
    let detail = fail_detail(
        &env,
        &l.base,
        &[
            "-C",
            old_project.to_str().unwrap(),
            "retire",
            "--reason",
            "again",
        ],
        "not_registered_checkout",
    );
    assert!(
        detail.contains(&l.project.display().to_string()),
        "{detail}"
    );
}

#[test]
fn a_registry_pairing_a_prefix_the_projects_table_lacks_is_a_config_error() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register_by_hand(&env, &l, "det");
    write_registry(
        &env,
        &format!("[records]\ndet = {:?}\n", l.project.display().to_string()),
    );
    assert_eq!(env.fail(&l.project, &["list"]), "config");
}

#[test]
fn a_config_whose_checkout_disagrees_with_the_registry_is_a_config_error() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register_by_hand(&env, &l, "det");
    let id = env.json(&l.project, &["add", "first"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other = repo(&l.home, &l.base, "other");
    write_registry(
        &env,
        &format!(
            "[projects]\ndet = {:?}\n\n[records]\ndet = {:?}\n",
            other.display().to_string(),
            l.project.display().to_string()
        ),
    );
    let detail = fail_detail(&env, &l.base, &["show", &id], "config");
    assert!(detail.contains("declares checkout"), "{detail}");
    assert!(
        detail.contains(&format!(
            "tasks init --prefix det --records {} --force",
            l.records.display()
        )),
        "{detail}"
    );
    assert!(
        detail.contains(&format!("run in {}", l.code.display())),
        "{detail}"
    );
    // The code checkout is no registered root, so the pairing does not reach it; the
    // linked scan then opens every registered project and the mismatch stays an error.
    assert_eq!(env.fail(&l.code, &["list"]), "config");
    // From the records directory the walk opens it.
    env.json(&l.project, &["show", &id]);
}

#[test]
fn a_move_from_an_older_records_worktree_refuses_and_names_the_registered_records() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    env.init("dest");
    let id = env.json(&l.code, &["add", "movable"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    let old = l.base.join("records-old");
    l.git(
        &l.records,
        &["worktree", "add", "-q", "-b", "old", old.to_str().unwrap()],
    );
    let old_project = old.join("det");
    assert!(old_project.join(format!("tasks/{id}.md")).is_file());
    let detail = fail_detail(
        &env,
        &l.base,
        &[
            "-C",
            old_project.to_str().unwrap(),
            "move",
            &id,
            "--to",
            "dest",
        ],
        "validation",
    );
    assert!(
        detail.contains(&format!("tasks -C {}", l.project.display())),
        "{detail}"
    );
    assert!(!env.home.path().join(".local/state/tasks/move").exists());
    let moved = env.json(
        &l.base,
        &["-C", l.code.to_str().unwrap(), "move", &id, "--to", "dest"],
    );
    assert_eq!(moved["recovery"], "fresh");
}

#[test]
fn the_lifecycle_from_the_code_checkout_and_its_worktree_writes_only_under_records() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let code_before = l.porcelain(&l.code);
    let wt_before = l.porcelain(&l.wt);
    let spec = l.project.join("docs/specs/topic.md");
    std::fs::create_dir_all(spec.parent().unwrap()).unwrap();
    std::fs::write(&spec, "# Topic\n").unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "spec"]);
    let shot = l.base.join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\n").unwrap();
    let elsewhere = l.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();

    let id = env.json(&l.code, &["add", "Lifecycle"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&l.code, &["start", &id]);
    env.json(&l.code, &["note", &id, "a note"]);
    env.json(&l.code, &["edit", &id, "--spec", "topic"]);
    env.json(
        &l.code,
        &["attach", &id, shot.to_str().unwrap(), "--caption", "a shot"],
    );
    env.json(&l.code, &["park", &id, "next", "--waiting-on", "agent"]);
    env.json(&l.wt, &["start", &id]);
    env.json(&l.wt, &["note", &id, "from the worktree"]);
    env.json(&l.wt, &["done", &id, "landed"]);

    env.json(&elsewhere, &["quiet", "--project", "det"]);
    env.json(&elsewhere, &["next", "--all-projects"]);
    env.json(&elsewhere, &["show", &id]);
    env.json(&elsewhere, &["prime", "--project", "det"]);

    let second = env.json(&l.code, &["add", "Second"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&l.code, &["block", &second, "waiting"]);
    env.json(&l.code, &["unblock", &second]);
    env.json(&l.code, &["shelve", &second, "--defer", "30d", "later"]);
    env.json(&l.code, &["unshelve", &second]);
    env.json(&l.code, &["drop", &second, "no longer needed"]);

    assert!(l.project.join(format!("tasks/{id}.md")).is_file());
    assert!(
        l.project.join(format!("tasks/files/{id}")).is_dir(),
        "attachments live under the records directory"
    );
    assert_eq!(
        l.porcelain(&l.code),
        code_before,
        "nothing written into the code checkout"
    );
    assert_eq!(
        l.porcelain(&l.wt),
        wt_before,
        "nothing written into the code worktree"
    );
    assert_eq!(
        l.porcelain(&l.records),
        "",
        "every record write was committed in the records repository"
    );
}

#[test]
fn stale_copy_never_fires_across_code_worktrees_and_fires_across_records_worktrees() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    l.git(
        &l.code,
        &["worktree", "add", "-q", "-b", "wt2", ".worktrees/wt2"],
    );
    let wt2 = l.code.join(".worktrees/wt2").canonicalize().unwrap();
    let id = env.json(&l.code, &["add", "Stale"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    env.json(&l.wt, &["note", &id, "from wt"]);
    env.json(&wt2, &["note", &id, "from wt2"]);
    env.json(&l.wt, &["note", &id, "from wt again"]);

    let side = l.base.join("records-side");
    l.git(
        &l.records,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    env.json(&side.join("det"), &["note", &id, "from the side copy"]);
    assert_eq!(
        env.fail(&l.code, &["note", &id, "stale write"]),
        "stale_copy"
    );
    let out = hook_cmd(&env, &l.code, &l.code)
        .args(["note", &id, "stale write from hook"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "stale_copy", "{error}");
}

/// The registry file as text.
fn registry_text(env: &TestEnv) -> String {
    std::fs::read_to_string(env.home.path().join(".config/tasks/projects.toml")).unwrap()
}

/// `init --prefix <prefix> --records <records>` run in `dir`.
fn init_records<'a>(prefix: &'a str, records: &'a Path) -> [&'a str; 5] {
    [
        "init",
        "--prefix",
        prefix,
        "--records",
        records.to_str().unwrap(),
    ]
}

#[test]
fn init_records_derives_the_directory_writes_the_config_and_pairs_the_registry() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let before = l.porcelain(&l.code);
    let out = env.json(&l.code, &init_records("det", &l.records));
    assert_eq!(out["records"], l.project.display().to_string());
    assert_eq!(out["root"], l.code.display().to_string());
    let config = std::fs::read_to_string(l.project.join("tasks/.config.toml")).unwrap();
    assert!(config.contains("prefix = \"det\""), "{config}");
    assert!(config.contains("kind = \"detached\""), "{config}");
    assert!(config.contains("path = \"../../code\""), "{config}");
    assert!(config.contains("commit = true"), "{config}");
    assert!(l.project.join("docs/specs").is_dir() && l.project.join("docs/plans").is_dir());
    assert!(!l.code.join("tasks").exists());
    assert_eq!(
        l.porcelain(&l.code),
        before,
        "nothing written in the checkout"
    );
    let registry = registry_text(&env);
    assert!(registry.contains("[records]"), "{registry}");
    assert!(
        registry.contains(&format!("det = {:?}", l.project.display().to_string())),
        "{registry}"
    );
    // the pairing opens it from the code checkout
    assert_eq!(env.json(&l.code, &["where"])["project"]["prefix"], "det");
    // A plain init omits the key.
    let plain = env.init("pln");
    let out = env.json(&plain, &["init", "--prefix", "pln"]);
    assert!(out.get("records").is_none(), "{out}");
}

#[test]
fn init_records_refuses_while_the_config_is_in_the_tree_and_allows_a_staged_deletion() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &["init", "--prefix", "det"]);
    l.git(&l.code, &["add", "tasks"]);
    l.git(&l.code, &["commit", "-qm", "in-tree records"]);
    let args = init_records("det", &l.records);
    // (a) in the working tree
    let detail = fail_detail(&env, &l.code, &args, "records_in_tree");
    assert!(detail.contains("git rm -r tasks"), "{detail}");
    assert!(!l.project.exists(), "a refused init writes nothing");
    // (b) gone from the working tree, still in the index
    std::fs::remove_file(l.code.join("tasks/.config.toml")).unwrap();
    assert_eq!(env.fail(&l.code, &args), "records_in_tree");
    // (c) the index deletes it while HEAD still tracks it: allowed, and no --force is
    // needed since the prefix is registered to this same root
    l.git(&l.code, &["rm", "-r", "-q", "tasks"]);
    let out = env.json(&l.code, &args);
    let warnings = out["warnings"].to_string();
    assert!(!warnings.contains("was registered to"), "{warnings}");
    // (d) the removal committed: the detached project opens from the checkout
    l.git(&l.code, &["commit", "-qm", "detach"]);
    let id = env.json(&l.code, &["add", "after"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(l.project.join(format!("tasks/{id}.md")).is_file());
    assert_eq!(
        env.json(&l.code, &["list"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn init_records_force_keeps_aliases_groups_and_location_history() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let old = l.base.join("old");
    std::fs::create_dir_all(&old).unwrap();
    env.json(&old, &["init", "--prefix", "olp"]);
    env.json(&old, &["rename", "olp", "det"]);
    env.json(&old, &["group", "set", "g", "det"]);
    let detail = fail_detail(&env, &l.code, &init_records("det", &l.records), "config");
    assert!(detail.contains("--force"), "{detail}");
    let mut args = init_records("det", &l.records).to_vec();
    args.push("--force");
    let out = env.json(&l.code, &args);
    assert!(
        out["warnings"]
            .to_string()
            .contains(&format!("was registered to {}", old.display())),
        "{out}"
    );
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(registry["projects"]["det"].as_str(), l.code.to_str());
    assert_eq!(registry["records"]["det"].as_str(), l.project.to_str());
    assert_eq!(registry["aliases"]["olp"].as_str(), Some("det"));
    assert_eq!(
        registry["groups"]["g"].as_array().unwrap(),
        &vec![toml::Value::String("det".into())]
    );
    let former = registry["locations"]["det"]["former"].as_array().unwrap();
    assert_eq!(former[0]["root"].as_str(), old.to_str());
    let resolved = env.json(&l.base, &["resolve", "olp"]);
    assert!(resolved.to_string().contains("\"det\""), "{resolved}");
}

#[test]
fn init_records_on_an_existing_records_config_adds_checkout_and_enables_commits() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let config = l.project.join("tasks/.config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let args = init_records("det", &l.records);
    // Each case is a host meeting the config for the first time: no pairing yet.
    let registry = env.home.path().join(".config/tasks/projects.toml");
    let fresh_host = || {
        if registry.exists() {
            std::fs::remove_file(&registry).unwrap();
        }
    };
    // no [checkout], no [git]
    std::fs::write(
        &config,
        "# moved here\nprefix = \"det\"\n\n[tags]\nx = \"y\"\n",
    )
    .unwrap();
    let out = env.json(&l.code, &args);
    assert_eq!(out["records"], l.project.display().to_string());
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(
        text.starts_with("# moved here\nprefix = \"det\"\n"),
        "{text}"
    );
    assert!(text.contains("[tags]\nx = \"y\"\n"), "{text}");
    assert!(text.contains("[checkout]"), "{text}");
    assert!(text.contains("path = \"../../code\""), "{text}");
    assert!(text.contains("kind = \"detached\""), "{text}");
    assert!(text.contains("[git]\ncommit = true"), "{text}");
    assert!(l.project.join("docs/specs").is_dir() && l.project.join("docs/plans").is_dir());
    // [git] commit = false becomes true; the comment survives
    fresh_host();
    std::fs::write(
        &config,
        "# moved here\nprefix = \"det\"\n\n[git]\n# keep\ncommit = false\n",
    )
    .unwrap();
    env.json(&l.code, &args);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.starts_with("# moved here\n"), "{text}");
    assert!(text.contains("# keep\ncommit = true"), "{text}");
    assert!(!text.contains("commit = false"), "{text}");
    // commit = true and the right [checkout] already present: the bytes are unchanged
    fresh_host();
    let settled = "# moved here\nprefix = \"det\"\n\n[git]\ncommit = true # yes\n\n[checkout]\npath = \"../../code\"\nkind = \"detached\"\n";
    std::fs::write(&config, settled).unwrap();
    env.json(&l.code, &args);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), settled);
    // a prefix mismatch is a config error
    fresh_host();
    std::fs::write(&config, "prefix = \"oth\"\n").unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains("\"oth\""), "{detail}");
    // a [checkout] naming another path is a config error, and nothing changes
    fresh_host();
    let other = "prefix = \"det\"\n\n[checkout]\npath = \"../../elsewhere\"\nkind = \"detached\"\n";
    std::fs::write(&config, other).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains("--force"), "{detail}");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), other);
    // with --force the absent checkout is re-pointed to this one
    fresh_host();
    let mut forced = args.to_vec();
    forced.push("--force");
    env.json(&l.code, &forced);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("path = \"../../code\""), "{text}");
    // so is a linked [checkout]
    fresh_host();
    std::fs::write(
        &config,
        "prefix = \"det\"\n\n[checkout]\npath = \"../../code\"\n",
    )
    .unwrap();
    assert_eq!(env.fail(&l.code, &args), "config");
}

#[test]
fn init_records_refuses_a_checkout_that_overlaps_another_registered_project() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    // A repository nested under an in-tree project.
    let outer = repo(&l.home, &l.base, "outer");
    env.json(&outer, &["init", "--prefix", "out"]);
    let inner = repo(&l.home, &outer, "inner");
    let detail = fail_detail(&env, &inner, &init_records("inn", &l.records), "config");
    assert!(
        detail.contains("overlaps registered project out"),
        "{detail}"
    );
    assert!(detail.contains("outer"), "{detail}");
    // A repository containing a registered root.
    let holder = repo(&l.home, &l.base, "holder");
    let nested = holder.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    env.json(&nested, &["init", "--prefix", "nes"]);
    let detail = fail_detail(&env, &holder, &init_records("hol", &l.records), "config");
    assert!(
        detail.contains("overlaps registered project nes"),
        "{detail}"
    );
    // A main checkout whose worktree, stored outside it, holds a registered project.
    env.json(&l.wt, &["init", "--prefix", "wtp"]);
    let detail = fail_detail(&env, &l.code, &init_records("det", &l.records), "config");
    assert!(
        detail.contains("overlaps registered project wtp"),
        "{detail}"
    );
    assert!(!inner.join("tasks").exists() && !holder.join("tasks").exists());
    assert!(!l.code.join("tasks").exists());
    assert!(!l.records.join("inn").exists() && !l.records.join("hol").exists());
    assert!(!l.project.exists(), "a refused init writes nothing");
    assert!(!registry_text(&env).contains("[records]"));
}

#[test]
fn init_records_is_idempotent_on_the_second_host() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let bytes = std::fs::read(&config).unwrap();
    std::fs::remove_file(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    let mut args = init_records("det", &l.records).to_vec();
    args.push("--force");
    env.json(&l.code, &args);
    assert_eq!(std::fs::read(&config).unwrap(), bytes);
    assert_eq!(l.porcelain(&l.records), "");
    let registry = registry_text(&env);
    assert!(
        registry.contains(&format!("det = {:?}", l.project.display().to_string())),
        "{registry}"
    );
    assert_eq!(env.json(&l.code, &["where"])["project"]["prefix"], "det");
}

#[test]
fn init_records_refusals() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let args = init_records("det", &l.records);
    // from a linked worktree: names the main checkout
    let detail = fail_detail(&env, &l.wt, &args, "config");
    assert!(detail.contains(&l.code.display().to_string()), "{detail}");
    assert!(detail.contains("linked worktree"), "{detail}");
    // not the top level of its repository
    std::fs::create_dir_all(l.code.join("src")).unwrap();
    assert_eq!(env.fail(&l.code.join("src"), &args), "config");
    // not a git repository
    let plain = l.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!(env.fail(&plain, &init_records("pla", &l.records)), "config");
    // a records root that does not exist
    let missing = l.base.join("missing");
    let detail = fail_detail(&env, &l.code, &init_records("det", &missing), "config");
    assert!(detail.contains("does not exist"), "{detail}");
    assert!(!missing.exists());
    // a records directory inside the checkout
    let detail = fail_detail(&env, &l.code, &init_records("det", &l.code), "config");
    assert!(
        detail.contains("is in this checkout's repository; records must live outside"),
        "{detail}"
    );
    assert!(
        detail.contains(&l.code.join("det").display().to_string()),
        "{detail}"
    );
    assert!(!l.code.join("det").exists());
    // a records root that is a file, and a derived directory that exists as a file
    let file_root = l.base.join("not-a-dir");
    std::fs::write(&file_root, "x\n").unwrap();
    let detail = fail_detail(&env, &l.code, &init_records("det", &file_root), "config");
    assert!(detail.contains("is not a directory"), "{detail}");
    let det_as_file = l.records.join("det");
    std::fs::write(&det_as_file, "x\n").unwrap();
    let detail = fail_detail(&env, &l.code, &init_records("det", &l.records), "config");
    assert!(detail.contains("exists and is not a directory"), "{detail}");
    assert!(
        detail.contains(&det_as_file.display().to_string()),
        "{detail}"
    );
    std::fs::remove_file(&det_as_file).unwrap();
    // a bad prefix never becomes a path
    assert_eq!(
        env.fail(&l.code, &init_records("../x", &l.records)),
        "config"
    );
    // with --checkout: a usage error
    let mut both = args.to_vec();
    both.extend(["--checkout", l.code.to_str().unwrap()]);
    env.usage(&l.code, &both);
    // another prefix linked to this checkout
    let overlay = l.base.join("overlay/lnk");
    std::fs::create_dir_all(&overlay).unwrap();
    env.json(&overlay, &["init", "--prefix", "lnk"]);
    let linked_config = overlay.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&linked_config).unwrap();
    text.push_str(&format!(
        "\n[checkout]\npath = {:?}\n",
        l.code.display().to_string()
    ));
    std::fs::write(&linked_config, text).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "checkout_conflict");
    assert!(detail.contains("lnk"), "{detail}");
    assert!(!l.project.exists(), "a refused init writes nothing");
    env.json(&l.base, &["unregister", "lnk"]);
    // another prefix already paired with this checkout
    register(&env, &l, "det");
    let detail = fail_detail(
        &env,
        &l.code,
        &init_records("oth", &l.records),
        "checkout_conflict",
    );
    assert!(detail.contains("det"), "{detail}");
    assert!(!l.records.join("oth").exists());
    // plain init in a paired checkout: the records moved
    let detail = fail_detail(&env, &l.code, &["init", "--prefix", "det"], "records_moved");
    assert!(
        detail.contains(&format!(
            "tasks init --prefix det --records {} --force",
            l.records.display()
        )),
        "{detail}"
    );
    assert!(
        detail.contains(&l.project.display().to_string()),
        "{detail}"
    );
    assert_eq!(
        env.fail(&l.wt, &["init", "--prefix", "det", "--force"]),
        "records_moved"
    );
    assert!(!l.code.join("tasks").exists() && !l.wt.join("tasks").exists());
}

#[test]
fn a_plain_init_repoint_drops_a_stale_records_pairing() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let elsewhere = repo(&l.home, &l.base, "elsewhere");
    let out = env.json(&elsewhere, &["init", "--prefix", "det", "--force"]);
    let warnings = out["warnings"].to_string();
    assert!(
        warnings.contains(&format!(
            "prefix \\\"det\\\" was paired with {}; the pairing is removed",
            l.project.display()
        )),
        "{warnings}"
    );
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert!(registry.get("records").is_none(), "{registry}");
    assert_eq!(registry["projects"]["det"].as_str(), elsewhere.to_str());
    env.json(&elsewhere, &["list"]);
    // A plain init that pairs nothing warns about nothing.
    let out = env.json(&elsewhere, &["init", "--prefix", "det"]);
    assert!(!out["warnings"].to_string().contains("paired"), "{out}");
}

#[test]
fn a_plain_init_in_a_paired_checkout_refuses_while_its_records_are_off_this_host() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::rename(&l.records, l.base.join("records-away")).unwrap();
    assert_eq!(
        env.fail(&l.code, &["init", "--prefix", "det", "--force"]),
        "records_moved"
    );
    assert!(!l.code.join("tasks").exists());
    assert!(registry_text(&env).contains("[records]"));
}

#[test]
fn init_records_force_preserves_a_retired_records_config() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    env.json(&l.code, &["retire", "--reason", "over"]);
    let config = l.project.join("tasks/.config.toml");
    let bytes = std::fs::read(&config).unwrap();
    let mut args = init_records("det", &l.records).to_vec();
    args.push("--force");
    // re-pairing on this host
    env.json(&l.code, &args);
    // a second host meeting the retired config for the first time
    std::fs::remove_file(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    env.json(&l.code, &args);
    assert_eq!(std::fs::read(&config).unwrap(), bytes);
    assert!(env.home.path().join(".config/tasks/projects.toml").exists());
}

#[test]
fn where_reports_kind_records_and_checkout_for_every_shape() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::create_dir_all(l.code.join("src")).unwrap();
    for dir in [
        l.code.clone(),
        l.wt.clone(),
        l.code.join("src"),
        l.project.clone(),
    ] {
        let out = env.json(&dir, &["where"]);
        let p = &out["project"];
        assert_eq!(p["prefix"], "det", "{dir:?}: {out}");
        assert_eq!(p["root"], l.code.to_str().unwrap(), "{dir:?}");
        assert_eq!(p["checkout"], l.code.to_str().unwrap(), "{dir:?}");
        assert_eq!(p["records"], l.project.to_str().unwrap(), "{dir:?}");
        assert_eq!(p["kind"], "detached", "{dir:?}");
        assert_eq!(p["linked"], false, "{dir:?}");
        assert_eq!(out["holds_records"], dir == l.project, "{dir:?}");
    }
    let above = env.json(&l.records, &["where"]);
    assert!(above["project"].is_null(), "{above}");
    let pretty = env.pretty(&l.code, &["where"]);
    assert_eq!(
        pretty.trim(),
        format!(
            "det {} (records at {})",
            l.code.display(),
            l.project.display()
        )
    );
}

#[test]
fn projects_rows_carry_the_three_locations_and_the_kind() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let row = |env: &TestEnv| {
        env.json(&l.code, &["projects"])["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["prefix"] == "det")
            .unwrap()
            .clone()
    };
    let r = row(&env);
    assert_eq!(r["root"], l.code.to_str().unwrap());
    assert_eq!(r["checkout"], l.code.to_str().unwrap());
    assert_eq!(r["records"], l.project.to_str().unwrap());
    assert_eq!(r["kind"], "detached");
    let paths = env.pretty(&l.code, &["projects", "--paths"]);
    assert!(
        paths.contains(&format!("{} → {}", l.code.display(), l.project.display())),
        "{paths}"
    );
    std::fs::remove_dir_all(&l.project).unwrap();
    let gone = env.json(&l.base, &["projects"])["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["prefix"] == "det")
        .unwrap()
        .clone();
    assert_eq!(gone["reachable"], false);
    assert_eq!(gone["records"], l.project.to_str().unwrap());
    let object = gone.as_object().unwrap();
    assert!(
        !object.contains_key("checkout") && !object.contains_key("kind"),
        "{gone}"
    );
}

#[test]
fn resolve_matches_a_path_under_records_via_records_and_under_the_checkout_via_root() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let resolve = |input: &Path| {
        env.json(&l.base, &["resolve", input.to_str().unwrap()])["results"][0].clone()
    };
    let r = resolve(&l.project.join("tasks/det-000000.md"));
    assert_eq!(r["prefix"], "det", "{r}");
    assert_eq!(r["via"], "records", "{r}");
    assert_eq!(r["records"], l.project.to_str().unwrap());
    assert_eq!(r["relpath"], "tasks/det-000000.md");
    let r = resolve(&l.code.join("src/main.rs"));
    assert_eq!(r["via"], "root", "{r}");
    assert_eq!(r["records"], l.project.to_str().unwrap());
    let r = resolve(&l.wt.join("x"));
    assert_eq!(r["via"], "storage", "{r}");
    assert_eq!(
        r["worktree"],
        l.base.join("storage/code/wt").to_str().unwrap()
    );
    let r = env.json(&l.base, &["resolve", "det"])["results"][0].clone();
    assert_eq!(r["root"], l.code.to_str().unwrap());
    assert_eq!(r["records"], l.project.to_str().unwrap());
    // The id form carries the records location like the path and prefix forms.
    let id = common::id_of(env.json(&l.project, &["add", "Resolve"]));
    let r = env.json(&l.base, &["resolve", &id])["results"][0].clone();
    assert_eq!(r["kind"], "id", "{r}");
    assert_eq!(r["prefix"], "det", "{r}");
    assert_eq!(r["records"], l.project.to_str().unwrap(), "{r}");
}

#[test]
fn check_in_the_code_checkout_refuses_an_index_held_config_and_passes_a_staged_deletion() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &["init", "--prefix", "det"]);
    l.git(&l.code, &["add", "tasks"]);
    l.git(&l.code, &["commit", "-qm", "in-tree records"]);
    register_by_hand(&env, &l, "det");
    // (a) gone from the working tree, still in the index: the pairing opens the detached
    // project, and check refuses like the walk does for a working-tree config
    std::fs::remove_file(l.code.join("tasks/.config.toml")).unwrap();
    let detail = fail_detail(&env, &l.code, &["check"], "records_moved");
    assert!(detail.contains(l.project.to_str().unwrap()), "{detail}");
    assert!(detail.contains("rebase or merge"), "{detail}");
    // opened by its records directory, the index check never runs
    assert_eq!(env.check(&l.project)["errors"].as_array().unwrap().len(), 0);
    // (b) the index deletes it while HEAD still tracks it: the removal commit's window
    l.git(&l.code, &["rm", "-r", "-q", "tasks"]);
    assert_eq!(env.check(&l.code)["errors"].as_array().unwrap().len(), 0);
    // (c) committed
    l.git(&l.code, &["commit", "-qm", "detach"]);
    assert_eq!(env.check(&l.code)["errors"].as_array().unwrap().len(), 0);
    assert_eq!(env.check(&l.project)["errors"].as_array().unwrap().len(), 0);
}

#[test]
fn check_warns_when_the_code_checkout_is_missing() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    l.git(
        &l.code,
        &["worktree", "remove", "--force", l.wt.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&l.code).unwrap();
    std::fs::remove_dir_all(l.base.join("storage/code")).unwrap();
    env.json(&l.project, &["list"]);
    let out = env.check(&l.project);
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["kind"] == "checkout_missing"),
        "{out}"
    );
}

fn write_file(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_spec_under_records_and_a_retained_spec_in_the_code_tree_both_resolve() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    write_file(&l.project.join("docs/specs/a-design.md"), "# A\n");
    write_file(&l.project.join("docs/plans/p.md"), "# P\n\n## Task 1: x\n");
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "docs"]);
    write_file(&l.code.join("docs/specs/kept-design.md"), "# Kept\n");
    l.git(&l.code, &["add", "-A"]);
    l.git(&l.code, &["commit", "-qm", "kept"]);

    let t1 = env.json(&l.code, &["add", "T1", "--spec", "docs/specs/a-design.md"]);
    let t2 = env.json(
        &l.code,
        &["add", "T2", "--spec", "docs/specs/kept-design.md"],
    );
    let t3 = env.json(
        &l.code,
        &[
            "add",
            "T3",
            "--plan",
            "docs/plans/p.md",
            "--step",
            "Task 1: x",
        ],
    );
    let (t1, t2, t3) = (common::id_of(t1), common::id_of(t2), common::id_of(t3));

    let shown = env.json(&l.code, &["show", &t1]);
    assert_eq!(
        shown["spec_path"],
        l.project.join("docs/specs/a-design.md").to_str().unwrap(),
        "{shown}"
    );
    let shown = env.json(&l.code, &["show", &t2]);
    assert_eq!(
        shown["spec_path"],
        l.code.join("docs/specs/kept-design.md").to_str().unwrap(),
        "{shown}"
    );
    let shown = env.json(&l.code, &["show", &t3]);
    assert_eq!(shown["step_found"], true, "{shown}");

    let check = env.check(&l.code);
    let text = check.to_string();
    assert!(!text.contains("in_main_checkout"), "{text}");
    assert_eq!(check["errors"].as_array().map_or(0, Vec::len), 0, "{text}");

    // The worktree is searched before the main checkout.
    write_file(&l.wt.join("docs/specs/wt-only.md"), "# Wt\n");
    let t4 = common::id_of(env.json(&l.wt, &["add", "T4", "--spec", "docs/specs/wt-only.md"]));
    let shown = env.json(&l.wt, &["show", &t4]);
    assert_eq!(
        shown["spec_path"],
        l.wt.join("docs/specs/wt-only.md").to_str().unwrap(),
        "{shown}"
    );
    // Records shadow the code tree: the same relpath in both resolves from records.
    write_file(
        &l.project.join("docs/specs/shared-design.md"),
        "# Records\n",
    );
    write_file(&l.code.join("docs/specs/shared-design.md"), "# Code\n");
    let t5 = common::id_of(env.json(
        &l.code,
        &["add", "T5", "--spec", "docs/specs/shared-design.md"],
    ));
    let shown = env.json(&l.code, &["show", &t5]);
    assert_eq!(
        shown["spec_path"],
        l.project
            .join("docs/specs/shared-design.md")
            .to_str()
            .unwrap(),
        "{shown}"
    );
    // The code worktree shadows the code root: the same relpath in both resolves from
    // the worktree (the resume root comes before the root).
    write_file(&l.wt.join("docs/specs/overlap.md"), "# Wt\n");
    write_file(&l.code.join("docs/specs/overlap.md"), "# Root\n");
    let t6 = common::id_of(env.json(&l.wt, &["add", "T6", "--spec", "docs/specs/overlap.md"]));
    let shown = env.json(&l.wt, &["show", &t6]);
    assert_eq!(
        shown["spec_path"],
        l.wt.join("docs/specs/overlap.md").to_str().unwrap(),
        "{shown}"
    );
    // A bare name breaks at the first base that matches: records win over the code tree
    // instead of the two bases together being an ambiguity.
    write_file(&l.project.join("docs/specs/bare-records.md"), "# R\n");
    write_file(&l.code.join("docs/specs/bare-code.md"), "# C\n");
    let t7 = common::id_of(env.json(&l.code, &["add", "T7", "--spec", "bare"]));
    let shown = env.json(&l.code, &["show", &t7]);
    assert_eq!(
        shown["spec_path"],
        l.project
            .join("docs/specs/bare-records.md")
            .to_str()
            .unwrap(),
        "{shown}"
    );
}

#[test]
fn an_output_ref_under_records_satisfies_the_completion_gate() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let a = common::id_of(env.json(
        &l.code,
        &["add", "A", "--ref", "rep (output): docs/notes/r.md"],
    ));
    env.json(&l.code, &["start", &a]);
    assert_eq!(env.fail(&l.code, &["done", &a, "x"]), "ref_output_missing");
    write_file(&l.project.join("docs/notes/r.md"), "r\n");
    env.json(&l.code, &["done", &a, "x"]);

    let b = common::id_of(env.json(
        &l.code,
        &["add", "B", "--ref", "rep (output): docs/notes/c.md"],
    ));
    env.json(&l.code, &["start", &b]);
    assert_eq!(env.fail(&l.code, &["done", &b, "x"]), "ref_output_missing");
    write_file(&l.code.join("docs/notes/c.md"), "c\n");
    env.json(&l.code, &["done", &b, "x"]);
}

#[test]
fn a_document_under_records_resolves_without_asking_git_about_the_main_checkout() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    write_file(&l.project.join("docs/specs/here.md"), "# Here\n");
    write_file(&l.project.join("docs/plans/p.md"), "# P\n\n## Task 1: x\n");
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "docs"]);
    let id = common::id_of(env.json(
        &l.project,
        &[
            "add",
            "T",
            "--spec",
            "docs/specs/here.md",
            "--plan",
            "docs/plans/p.md",
            "--step",
            "Task 1: x",
        ],
    ));
    // A `git` that fails every call: any lookup that consults git before records misses
    // surfaces as an error.
    let bin = l.base.join("nogit");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("git"), "#!/bin/sh\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = env.raw(&l.project);
    command.env("PATH", &bin).args(["show", &id]);
    let out = command.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let shown: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(shown["step_found"], true, "{shown}");
    assert_eq!(
        shown["spec_path"],
        l.project.join("docs/specs/here.md").to_str().unwrap()
    );
}

/// A registered detached `det` with two committed tasks, one of them parked so the rename
/// carries a claim store: the ids.
fn rename_fixture(env: &mut TestEnv) -> (Layout, Vec<String>) {
    let l = layout(env, "det");
    register(env, &l, "det");
    let ids: Vec<String> = ["first", "second"]
        .iter()
        .map(|title| common::id_of(env.json(&l.project, &["add", title])))
        .collect();
    env.json(&l.project, &["start", &ids[0]]);
    env.json(
        &l.project,
        &["park", &ids[0], "next", "--waiting-on", "agent"],
    );
    assert_eq!(l.git(&l.records, &["status", "--porcelain"]), "");
    (l, ids)
}

/// `rename det dtx` with `TASKS_RENAME_STOP_AFTER=stop`, run in the code checkout.
fn rename_stop(env: &TestEnv, l: &Layout, stop: &str) {
    let out = env
        .raw(&l.code)
        .env("TASKS_RENAME_STOP_AFTER", stop)
        .args(["rename", "det", "dtx"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{stop}: {out:?}");
}

/// Every path and its bytes under the records root (its `.git` aside) and the test home:
/// what `--explain` and a replay must leave alone.
fn disk_state(env: &TestEnv, l: &Layout) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn collect(path: &Path, state: &mut std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>) {
        if path.file_name().is_some_and(|name| name == ".git") {
            return;
        }
        if path.is_dir() {
            state.insert(path.to_path_buf(), None);
            for entry in std::fs::read_dir(path).unwrap() {
                collect(&entry.unwrap().path(), state);
            }
        } else if path.exists() {
            state.insert(path.to_path_buf(), Some(std::fs::read(path).unwrap()));
        }
    }
    let mut state = std::collections::BTreeMap::new();
    collect(&l.records, &mut state);
    collect(env.home.path(), &mut state);
    state
}

/// The end state of `det -> dtx`, however it was reached.
fn assert_renamed(env: &TestEnv, l: &Layout, ids: &[String], label: &str) {
    let moved = l.records.join("dtx");
    assert!(!l.project.exists(), "{label}: det is gone");
    for id in ids {
        let renamed = id.replacen("det-", "dtx-", 1);
        assert!(
            moved.join(format!("tasks/{renamed}.md")).is_file(),
            "{label}: {renamed}"
        );
        assert_eq!(
            env.json(&l.code, &["show", id])["task"]["id"],
            renamed,
            "{label}: the old id resolves through the alias"
        );
    }
    let registry: toml::Value = toml::from_str(&registry_text(env)).unwrap();
    assert_eq!(
        registry["projects"]["dtx"].as_str(),
        l.code.to_str(),
        "{label}"
    );
    assert!(registry["projects"].get("det").is_none(), "{label}");
    assert_eq!(
        registry["records"]["dtx"].as_str(),
        moved.to_str(),
        "{label}"
    );
    assert!(registry["records"].get("det").is_none(), "{label}");
    assert_eq!(registry["aliases"]["det"].as_str(), Some("dtx"), "{label}");
    let config: toml::Value =
        toml::from_str(&std::fs::read_to_string(moved.join("tasks/.config.toml")).unwrap())
            .unwrap();
    assert_eq!(config["prefix"].as_str(), Some("dtx"), "{label}");
    assert_eq!(
        config["checkout"]["path"].as_str(),
        Some("../../code"),
        "{label}"
    );
    let listed = env.json(&l.code, &["list"]);
    let listed: Vec<&str> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(listed.len(), ids.len(), "{label}: {listed:?}");
    assert!(
        listed.iter().all(|id| id.starts_with("dtx-")),
        "{label}: {listed:?}"
    );
    assert!(
        !env.home
            .path()
            .join(".local/state/tasks/rename/det.toml")
            .exists(),
        "{label}: the inventory is removed"
    );
    assert!(!env.claim_store("det").exists(), "{label}");
    let store = std::fs::read_to_string(env.claim_store("dtx")).unwrap();
    assert!(
        store.contains(&ids[0].replacen("det-", "dtx-", 1)),
        "{label}: the park moved\n{store}"
    );
    let status = l.git(&l.records, &["status", "--porcelain"]);
    assert!(status.contains("?? dtx/"), "{label}: {status}");
    assert!(
        status.contains(" D det/tasks/.config.toml"),
        "{label}: the rename is the user's to commit\n{status}"
    );
    assert_eq!(
        env.json(&l.code, &["rename", "det", "dtx", "--explain"])["recovery"],
        "complete",
        "{label}"
    );
}

#[test]
fn rename_moves_the_records_directory_and_the_registry_pairing() {
    let mut env = TestEnv::new();
    let (l, ids) = rename_fixture(&mut env);
    // A directory already at the destination refuses, as a destination task file does.
    let taken = l.records.join("dtx");
    std::fs::create_dir(&taken).unwrap();
    let explained = env.json(&l.code, &["rename", "det", "dtx", "--explain"]);
    assert_eq!(explained["recovery"], "refuse", "{explained}");
    assert!(
        explained["warnings"][0]
            .as_str()
            .unwrap()
            .starts_with("both "),
        "{explained}"
    );
    assert!(
        fail_detail(&env, &l.code, &["rename", "det", "dtx"], "validation").starts_with("both ")
    );
    assert!(
        !env.home
            .path()
            .join(".local/state/tasks/rename/det.toml")
            .exists()
    );
    std::fs::remove_dir(&taken).unwrap();
    // The registry's [projects] names the code checkout, which is the invocation's identity.
    assert_eq!(
        env.json(&l.code, &["rename", "det", "dtx", "--explain"])["recovery"],
        "fresh"
    );
    let out = env.json(&l.code, &["rename", "det", "dtx"]);
    assert_eq!(out["recovery"], "fresh");
    assert_eq!(out["tasks"], 2);
    assert_eq!(out["root"], l.code.display().to_string());
    assert_renamed(&env, &l, &ids, "uninterrupted");
}

#[test]
fn rename_resumes_across_the_records_boundary() {
    for (stop, want) in [
        ("inventory", "resume_files"),
        ("file:0", "resume_files"),
        ("files", "resume_files"),
        ("config", "resume_registry"),
        ("records", "resume_registry"),
        ("registry", "resume_cleanup"),
        ("store", "resume_cleanup"),
        ("claims", "resume_cleanup"),
    ] {
        let mut env = TestEnv::new();
        let (l, ids) = rename_fixture(&mut env);
        rename_stop(&env, &l, stop);
        let moved = matches!(stop, "records" | "registry" | "store" | "claims");
        assert_eq!(l.project.exists(), !moved, "{stop}");
        assert_eq!(l.records.join("dtx").exists(), moved, "{stop}");
        let before = disk_state(&env, &l);
        let explained = env.json(&l.code, &["rename", "det", "dtx", "--explain"]);
        assert_eq!(explained["recovery"], want, "{stop}: {explained}");
        assert_eq!(disk_state(&env, &l), before, "{stop}: explain wrote");
        let resumed = env.json(&l.code, &["rename", "det", "dtx"]);
        assert_eq!(resumed["recovery"], want, "{stop}: {resumed}");
        assert_renamed(&env, &l, &ids, stop);
    }
}

#[test]
fn rename_replay_and_explain_after_the_inventory_is_gone_report_complete_without_writes() {
    let mut env = TestEnv::new();
    let (l, ids) = rename_fixture(&mut env);
    env.json(&l.code, &["rename", "det", "dtx"]);
    let registry = std::fs::read(env.home.path().join(".config/tasks/projects.toml")).unwrap();
    let before = disk_state(&env, &l);
    let status = l.porcelain(&l.records);
    for args in [
        &["rename", "det", "dtx", "--explain"][..],
        &["rename", "det", "dtx"][..],
    ] {
        let out = env.json(&l.code, args);
        assert_eq!(out["recovery"], "complete", "{args:?}: {out}");
        assert_eq!(
            std::fs::read(env.home.path().join(".config/tasks/projects.toml")).unwrap(),
            registry,
            "{args:?}"
        );
        let after = disk_state(&env, &l);
        let records: Vec<_> = before
            .keys()
            .filter(|path| path.starts_with(&l.records))
            .collect();
        assert_eq!(
            records,
            after
                .keys()
                .filter(|path| path.starts_with(&l.records))
                .collect::<Vec<_>>(),
            "{args:?}"
        );
        for path in records {
            assert_eq!(before[path], after[path], "{args:?}: {}", path.display());
        }
        assert_eq!(l.porcelain(&l.records), status, "{args:?}");
    }
    assert_renamed(&env, &l, &ids, "replayed");
}

#[test]
fn rename_refuses_a_second_worktree_of_the_records_repository_not_of_the_code_repository() {
    let mut env = TestEnv::new();
    let (l, _) = rename_fixture(&mut env);
    assert!(l.wt.is_dir(), "the code repository has a second worktree");
    env.json(&l.code, &["rename", "det", "dtx"]);
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "rename"]);
    let second = l.base.join("records-wt");
    l.git(
        &l.records,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "rw",
            second.to_str().unwrap(),
        ],
    );
    let detail = fail_detail(&env, &l.code, &["rename", "dtx", "det"], "validation");
    assert!(detail.contains("2 git worktrees"), "{detail}");
    assert!(l.records.join("dtx").is_dir());
}

#[test]
fn adopt_pairs_the_renamed_records_directory() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let id = common::id_of(env.json(&l.project, &["add", "first"]));
    let renamed = id.replacen("det-", "dtx-", 1);
    // What the sync delivers from the host that ran the rename.
    let moved = l.records.join("dtx");
    std::fs::rename(&l.project, &moved).unwrap();
    let old = moved.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&old).unwrap();
    std::fs::write(
        moved.join(format!("tasks/{renamed}.md")),
        text.replacen(&id, &renamed, 1),
    )
    .unwrap();
    std::fs::remove_file(old).unwrap();
    let config = moved.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("prefix = \"det\"", "prefix = \"dtx\""),
    )
    .unwrap();

    let registry = registry_text(&env);
    let explained = env.json(&l.code, &["rename", "det", "dtx", "--adopt", "--explain"]);
    assert_eq!(explained["recovery"], "fresh", "{explained}");
    assert_eq!(registry_text(&env), registry, "explain wrote the registry");
    let out = env.json(&l.code, &["rename", "det", "dtx", "--adopt"]);
    assert_eq!(out["mode"], "adopt");
    assert_eq!(out["recovery"], "fresh");
    assert_eq!(out["root"], l.code.display().to_string());
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(registry["projects"]["dtx"].as_str(), l.code.to_str());
    assert_eq!(registry["records"]["dtx"].as_str(), moved.to_str());
    assert!(registry["records"].get("det").is_none(), "{registry}");
    assert_eq!(registry["aliases"]["det"].as_str(), Some("dtx"));
    let listed = env.json(&l.code, &["list"]);
    assert_eq!(listed["tasks"][0]["id"], renamed, "{listed}");
    assert_eq!(env.json(&l.code, &["show", &id])["task"]["id"], renamed);
    assert_eq!(
        env.json(&l.code, &["rename", "det", "dtx", "--adopt", "--explain"])["recovery"],
        "complete"
    );
}

#[test]
fn init_records_refuses_to_re_pair_with_another_records_root_without_force() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let other = repo(&l.home, &l.base, "other");
    let before = registry_text(&env);
    let detail = fail_detail(&env, &l.code, &init_records("det", &other), "config");
    assert!(
        detail.contains(&l.project.display().to_string()) && detail.contains("--force"),
        "{detail}"
    );
    assert!(!other.join("det").exists(), "the refusal created nothing");
    assert_eq!(registry_text(&env), before);
    // The same records root again is still idempotent without --force.
    env.json(&l.code, &init_records("det", &l.records));
    assert_eq!(registry_text(&env), before);
    let mut args = init_records("det", &other).to_vec();
    args.push("--force");
    let out = env.json(&l.code, &args);
    let warnings = out["warnings"].to_string();
    assert!(
        warnings.contains(&format!(
            "prefix \\\"det\\\" was paired with {}",
            l.project.display()
        )),
        "{warnings}"
    );
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(
        registry["records"]["det"].as_str(),
        other.join("det").to_str()
    );
}

#[test]
fn a_plain_init_in_a_records_directory_refuses_and_names_init_records() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let before = registry_text(&env);
    for args in [
        &["init", "--prefix", "det", "--force"][..],
        &["init", "--prefix", "det"][..],
    ] {
        let detail = fail_detail(&env, &l.project, args, "config");
        assert!(
            detail.contains(&format!(
                "tasks init --prefix det --records {}",
                l.records.display()
            )),
            "{args:?}: {detail}"
        );
        assert!(
            detail.contains(&l.code.display().to_string()),
            "{args:?}: {detail}"
        );
        assert_eq!(registry_text(&env), before, "{args:?}");
    }
    env.json(&l.code, &["list"]);
}

#[test]
fn a_registry_mapping_a_prefix_to_its_detached_records_without_a_pairing_is_a_config_error() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    write_registry(
        &env,
        &format!("[projects]\ndet = {:?}\n", l.project.display().to_string()),
    );
    for args in [&["show", "det-000000"][..], &["projects"][..]] {
        let detail = fail_detail(&env, &l.base, args, "config");
        assert!(detail.contains("detached"), "{args:?}: {detail}");
        assert!(
            detail.contains("tasks init --prefix det --records"),
            "{args:?}: {detail}"
        );
    }
    // The named remedy works: `init --records --force` from the declared checkout pairs
    // the registry (the prefix being paired is exempt from the strict scan).
    let id = common::id_of(env.json(&l.project, &["add", "First"]));
    env.json(
        &l.code,
        &[
            "init",
            "--prefix",
            "det",
            "--records",
            l.records.to_str().unwrap(),
            "--force",
        ],
    );
    let out = env.json(&l.base, &["show", &id]);
    assert_eq!(out["task"]["title"], "First", "{out}");
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(
        registry["projects"]["det"].as_str(),
        l.code.to_str(),
        "{registry}"
    );
    assert_eq!(
        registry["records"]["det"].as_str(),
        l.project.to_str(),
        "{registry}"
    );
}

#[test]
fn rename_without_adopt_after_another_host_renamed_names_adopt() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    // What the sync delivers from the host that ran the rename.
    let moved = l.records.join("dtx");
    std::fs::rename(&l.project, &moved).unwrap();
    let config = moved.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace("prefix = \"det\"", "prefix = \"dtx\""),
    )
    .unwrap();
    let registry = registry_text(&env);
    let detail = fail_detail(&env, &l.code, &["rename", "det", "dtx"], "validation");
    assert!(detail.contains("tasks rename det dtx --adopt"), "{detail}");
    assert!(
        detail.contains(&l.project.display().to_string())
            && detail.contains(&moved.display().to_string()),
        "{detail}"
    );
    let explained = env.json(&l.code, &["rename", "det", "dtx", "--explain"]);
    assert_eq!(explained["recovery"], "refuse", "{explained}");
    assert!(
        explained["warnings"].to_string().contains("--adopt"),
        "{explained}"
    );
    assert_eq!(
        registry_text(&env),
        registry,
        "a refusal wrote the registry"
    );
    let out = env.json(&l.code, &["rename", "det", "dtx", "--adopt"]);
    assert_eq!(out["mode"], "adopt");
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(registry["records"]["dtx"].as_str(), moved.to_str());
}

#[test]
fn wide_reads_inside_an_unpaired_checkout_warn_with_the_remedy_instead_of_failing() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    write_registry(
        &env,
        &format!("[projects]\ndet = {:?}\n", l.code.display().to_string()),
    );
    let out = env.json(&l.code, &["projects"]);
    let row = &out["projects"][0];
    assert_eq!(row["prefix"], "det", "{out}");
    assert_eq!(row["reachable"], false, "{out}");
    let warnings = out["warnings"].to_string();
    assert!(
        warnings.contains("tasks init --prefix det --records"),
        "{out}"
    );
    env.json(&l.code, &["list", "--all-projects"]);
    for args in [
        &["where"][..],
        &["list"][..],
        &["list", "--project", "det"][..],
    ] {
        fail_detail(&env, &l.code, args, "records_unpaired");
    }
}

#[test]
fn a_registered_root_without_config_or_pairing_is_records_unpaired_from_every_entry_point() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    write_registry(
        &env,
        &format!("[projects]\ndet = {:?}\n", l.code.display().to_string()),
    );
    for args in [
        &["show", "det-000000"][..],
        &["list", "--project", "det"][..],
    ] {
        let detail = fail_detail(&env, &l.base, args, "records_unpaired");
        assert!(
            detail.contains("tasks init --prefix det --records"),
            "{args:?}: {detail}"
        );
    }
    let other = env.init("oth");
    let id = common::id_of(env.json(&other, &["add", "first"]));
    let detail = fail_detail(
        &env,
        &other,
        &["move", &id, "--to", "det"],
        "records_unpaired",
    );
    assert!(
        detail.contains("tasks init --prefix det --records"),
        "{detail}"
    );
}

#[test]
fn nested_doc_and_closed_backlink() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let name = "docs/entities/dataset/geo-gse34/history.md";
    let content = "# Topic title\n\nÉvidence and archival snapshots.\n";
    write_file(&l.project.join(name), content);
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "docs: add topic"]);
    write_file(&l.code.join(name), "# Wrong copy\n");
    let id = common::id_of(env.json(
        &l.code,
        &[
            "add",
            "saved topic",
            "--ref",
            &format!("topic (input, kind=note): {name}"),
        ],
    ));
    env.json(&l.code, &["start", &id]);
    env.json(&l.code, &["done", &id, "saved"]);
    let other = env.init("ot");
    for phrase in ["topic TITLE", "archival"] {
        let out = env.json(&other, &["docs", "--project", "det", "--search", phrase]);
        assert_eq!(out["docs"].as_array().unwrap().len(), 1);
        let row = &out["docs"][0];
        assert_eq!(row["path"], name);
        assert_eq!(row["kind"], "dataset");
        assert_eq!(row["title"], "Topic title");
        assert_eq!(row["tasks"][0]["id"], id);
        assert_eq!(row["tasks"][0]["status"], "done");
        assert_eq!(row["tasks"][0]["handle"], "topic");
    }
    let read = env.cmd(&l.wt).args(["doc", &id, "topic"]).output().unwrap();
    assert!(read.status.success());
    assert_eq!(read.stdout, content.as_bytes());
}

/// Acceptance case 7: `tasks docs --project <p> --kind plan --search <phrase>` lists the
/// migrated plan with its linking task ids, from anywhere; a reference document kept in
/// the code tree is not a working document and is not listed.
#[test]
fn docs_lists_a_detached_projects_plan_from_its_records_with_the_linking_tasks() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    write_file(
        &l.project.join("docs/plans/2026-01-01-moved.md"),
        "# Moved plan\n\nThe records root holds it.\n\n## Task 1: x\n",
    );
    write_file(
        &l.project.join("docs/plans/2026-01-02-other.md"),
        "# Other\n",
    );
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "docs"]);
    write_file(&l.code.join("docs/plans/kept.md"), "# Kept: records root\n");
    l.git(&l.code, &["add", "-A"]);
    l.git(&l.code, &["commit", "-qm", "kept"]);
    let planned = common::id_of(env.json(
        &l.code,
        &[
            "add",
            "planned",
            "--plan",
            "docs/plans/2026-01-01-moved.md",
            "--step",
            "Task 1: x",
        ],
    ));

    let elsewhere = tempfile::tempdir().unwrap();
    for dir in [elsewhere.path(), l.wt.as_path(), l.project.as_path()] {
        let out = env.json(
            dir,
            &[
                "docs",
                "--project",
                "det",
                "--kind",
                "plan",
                "--search",
                "RECORDS ROOT",
            ],
        );
        assert_eq!(
            out["docs"],
            serde_json::json!([{
                "project": "det",
                "kind": "plan",
                "path": "docs/plans/2026-01-01-moved.md",
                "file": l.project.join("docs/plans/2026-01-01-moved.md").to_str().unwrap(),
                "title": "Moved plan",
                "tasks": [{"id": planned, "status": "todo", "via": "plan"}],
            }]),
            "from {}",
            dir.display()
        );
    }
}

/// A detached project's worktree whose `.git` file points at an admin directory that no
/// longer exists: pruned, or its main repository moved or deleted. Read from the worktree
/// or below it, every local lookup names the worktree, the missing target and the repair.
#[test]
fn a_worktree_whose_gitlink_target_is_missing_is_worktree_orphaned() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let admin = l.code.join(".git/worktrees/wt");
    assert!(admin.is_dir());
    std::fs::create_dir_all(l.wt.join("sub")).unwrap();
    // A bare repository inside the worktree fails git for its own reason, which names
    // no gitlink: that failure stays io even once the worktree is orphaned.
    l.git(&l.wt, &["init", "-q", "--bare", "vendor.git"]);
    std::fs::remove_dir_all(&admin).unwrap();
    assert_eq!(env.fail(&l.wt.join("vendor.git"), &["list"]), "io");
    // Above a discovery ceiling git never reads the gitlink: no project, not orphaned.
    let out = env
        .cmd(&l.wt.join("sub"))
        .env("GIT_CEILING_DIRECTORIES", &l.wt)
        .arg("list")
        .output()
        .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["kind"], "no_project", "{v}");
    let assert_orphaned = |target: &Path| {
        for start in [l.wt.clone(), l.wt.join("sub")] {
            for args in [vec!["list"], vec!["show", "000000"], vec!["where"]] {
                let detail = fail_detail(&env, &start, &args, "worktree_orphaned");
                assert!(detail.contains(l.wt.to_str().unwrap()), "{detail}");
                assert!(detail.contains(target.to_str().unwrap()), "{detail}");
                assert!(detail.contains("git worktree repair"), "{detail}");
            }
        }
        let c = l.wt.to_str().unwrap();
        fail_detail(&env, &l.code, &["-C", c, "list"], "worktree_orphaned");
        fail_detail(&env, &l.code, &["where", c], "worktree_orphaned");
    };
    assert_orphaned(&admin);
    // A relative gitdir, as `worktree.useRelativePaths` writes it, is read from the
    // marker's directory.
    std::fs::write(
        l.wt.join(".git"),
        "gitdir: ../../../code/.git/worktrees/wt\n",
    )
    .unwrap();
    assert_orphaned(Path::new("../../../code/.git/worktrees/wt"));
}

/// The gate names git's failure only when a line ends in the marker or the target: a
/// hand-written `gitdir: vendor` with a missing target sits beside a bare `vendor.git`,
/// whose refusal under `safe.bareRepository=explicit` quotes a path that merely contains
/// both the written text and the target. That refusal is git's own and stays `io`.
#[test]
fn a_bare_repository_refusal_that_contains_the_gitdir_text_is_not_worktree_orphaned() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::create_dir_all(l.wt.join("sub")).unwrap();
    l.git(&l.wt, &["init", "-q", "--bare", "vendor.git"]);
    std::fs::write(l.wt.join(".git"), "gitdir: vendor\n").unwrap();
    assert!(!l.wt.join("vendor").exists());
    let kind = |dir: &Path, args: &[&str]| {
        let out = env
            .cmd(dir)
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "safe.bareRepository")
            .env("GIT_CONFIG_VALUE_0", "explicit")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success(), "{args:?}: {out:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        (
            v["error"]["kind"].as_str().unwrap().to_string(),
            v["error"]["detail"].as_str().unwrap().to_string(),
        )
    };
    let bare = l.wt.join("vendor.git");
    let (k, detail) = kind(&l.code, &["-C", bare.to_str().unwrap(), "list"]);
    assert_eq!(k, "io", "{detail}");
    assert!(detail.contains("bare repository"), "{detail}");
    // The same gitfile read from the worktree itself is still orphaned.
    let (k, detail) = kind(&l.wt.join("sub"), &["list"]);
    assert_eq!(k, "worktree_orphaned", "{detail}");
}

/// Metadata git rejects for any reason other than a missing gitlink target is corruption
/// or a permission failure, never absence: it stays `io`.
#[test]
fn a_worktree_with_unreadable_git_metadata_stays_io() {
    use std::os::unix::fs::PermissionsExt;
    type Break = (&'static str, fn(&Layout));
    let breaks: [Break; 5] = [
        // Read from the marker's directory, `../plain` exists; read from the start
        // (`wt/sub`) it would not, so a wrong base would report the worktree orphaned.
        ("relative gitfile pointing at a plain directory", |l| {
            std::fs::create_dir_all(l.wt.join("../plain")).unwrap();
            std::fs::write(l.wt.join(".git"), "gitdir: ../plain\n").unwrap()
        }),
        ("garbage gitfile", |l| {
            std::fs::write(l.wt.join(".git"), "garbage\n").unwrap()
        }),
        ("corrupt admin HEAD", |l| {
            std::fs::write(l.code.join(".git/worktrees/wt/HEAD"), "garbage\n").unwrap()
        }),
        ("gitfile pointing at a plain directory", |l| {
            let plain = l.base.join("plain");
            std::fs::create_dir_all(&plain).unwrap();
            std::fs::write(l.wt.join(".git"), format!("gitdir: {}\n", plain.display())).unwrap()
        }),
        ("unreadable gitfile", |l| {
            std::fs::set_permissions(l.wt.join(".git"), std::fs::Permissions::from_mode(0o000))
                .unwrap()
        }),
    ];
    for (name, break_it) in breaks {
        let mut env = TestEnv::new();
        let l = layout(&mut env, "det");
        register(&env, &l, "det");
        std::fs::create_dir_all(l.wt.join("sub")).unwrap();
        break_it(&l);
        // Root reads through any mode; the unreadable case cannot be staged there.
        if std::fs::read(l.wt.join(".git")).is_err() || name != "unreadable gitfile" {
            for start in [l.wt.clone(), l.wt.join("sub")] {
                for args in [vec!["list"], vec!["where"]] {
                    assert_eq!(env.fail(&start, &args), "io", "{name}: {args:?}");
                }
            }
        }
        let _ = std::fs::set_permissions(l.wt.join(".git"), std::fs::Permissions::from_mode(0o644));
    }
}

fn commit_warnings(out: &serde_json::Value) -> Vec<String> {
    out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .filter(|w| w.contains("tasks commit"))
        .collect()
}

#[test]
fn init_records_warns_when_it_leaves_a_commit_config_uncommitted() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let config = l.project.join("tasks/.config.toml");
    let args = init_records("det", &l.records);
    let registry = env.home.path().join(".config/tasks/projects.toml");

    // E1: a fresh config warns, naming the path and the remedy.
    let out = env.json(&l.code, &args);
    let warned = commit_warnings(&out);
    assert_eq!(warned.len(), 1, "{out}");
    assert!(warned[0].contains(&config.display().to_string()), "{out}");
    assert!(warned[0].contains("tasks commit --project det"), "{out}");

    // A2: second host pairing over committed, unchanged bytes does not warn.
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "records"]);
    std::fs::remove_file(&registry).unwrap();
    let out = env.json(&l.code, &args);
    assert!(commit_warnings(&out).is_empty(), "{out}");

    // E2: a committed config that init must modify warns.
    std::fs::write(&config, "prefix = \"det\"\n").unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "bare"]);
    std::fs::remove_file(&registry).unwrap();
    let out = env.json(&l.code, &args);
    assert_eq!(commit_warnings(&out).len(), 1, "{out}");

    // An unrelated staged file stays staged and nothing is committed.
    std::fs::write(l.records.join("other"), "x\n").unwrap();
    l.git(&l.records, &["add", "other"]);
    let head = l.git(&l.records, &["rev-parse", "HEAD"]);
    std::fs::remove_file(&registry).unwrap();
    env.json(&l.code, &args);
    assert_eq!(l.git(&l.records, &["rev-parse", "HEAD"]), head);
    assert!(
        l.git(&l.records, &["status", "--porcelain"])
            .contains("A  other")
    );
}

/// Moves the layout's code checkout to `<base>/<to>` and returns the new canonical path.
fn move_checkout(l: &Layout, to: &str) -> PathBuf {
    let moved = l.base.join(to);
    std::fs::rename(&l.code, &moved).unwrap();
    moved.canonicalize().unwrap()
}

/// Rewrites `<project>/tasks/.config.toml`'s `path = "../../code"` to `path = "../../<to>"`:
/// the config a sync from the moving host delivers.
fn sync_relocated_config(project: &Path, to: &str) {
    let config = project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("path = \"../../code\""), "{text}");
    std::fs::write(
        &config,
        text.replace("path = \"../../code\"", &format!("path = \"../../{to}\"")),
    )
    .unwrap();
}

/// `init_records(prefix, records)` plus `--force`.
fn init_records_force<'a>(prefix: &'a str, records: &'a Path) -> Vec<&'a str> {
    let mut args = init_records(prefix, records).to_vec();
    args.push("--force");
    args
}

#[test]
fn the_second_host_repoints_its_registry_after_a_synced_relocation() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let moved = move_checkout(&l, "moved");
    sync_relocated_config(&l.project, "moved");
    let config = std::fs::read(l.project.join("tasks/.config.toml")).unwrap();
    let detail = fail_detail(&env, &l.base, &["projects"], "config");
    assert!(
        detail.contains("--records") && detail.contains("--force"),
        "{detail}"
    );
    env.json(&moved, &init_records_force("det", &l.records));
    assert_eq!(
        std::fs::read(l.project.join("tasks/.config.toml")).unwrap(),
        config
    );
    let registry = registry_text(&env);
    assert!(
        registry.contains(&format!("det = {:?}", moved.display().to_string())),
        "{registry}"
    );
    env.json(&l.base, &["projects"]);
    assert_eq!(env.json(&moved, &["where"])["project"]["prefix"], "det");
}

#[test]
fn two_pending_relocations_repair_one_at_a_time() {
    let mut env = TestEnv::new();
    let la = layout(&mut env, "aa");
    let lb = layout(&mut env, "bb");
    register(&env, &la, "aa");
    register(&env, &lb, "bb");
    let na = move_checkout(&la, "moved");
    let nb = move_checkout(&lb, "moved");
    sync_relocated_config(&la.project, "moved");
    sync_relocated_config(&lb.project, "moved");
    // bb's declared checkout is still bb's, even while its registry root is stale.
    let detail = fail_detail(
        &env,
        &nb,
        &init_records_force("aa", &la.records),
        "checkout_conflict",
    );
    assert!(detail.contains("bb"), "{detail}");
    // A config that does not parse is still an error, mismatch or not.
    let bb_config = lb.project.join("tasks/.config.toml");
    let bb_bytes = std::fs::read(&bb_config).unwrap();
    std::fs::write(&bb_config, "prefix = \n").unwrap();
    assert_eq!(
        env.fail(&na, &init_records_force("aa", &la.records)),
        "config"
    );
    std::fs::write(&bb_config, &bb_bytes).unwrap();
    env.json(&na, &init_records_force("aa", &la.records));
    env.json(&nb, &init_records_force("bb", &lb.records));
    env.json(&la.base, &["projects"]);
}

#[test]
fn plain_init_cannot_take_a_pending_relocation() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let moved = move_checkout(&l, "moved");
    sync_relocated_config(&l.project, "moved");
    let config = std::fs::read(l.project.join("tasks/.config.toml")).unwrap();
    let registry = registry_text(&env);
    assert_eq!(
        env.fail(&moved, &["init", "--prefix", "det", "--force"]),
        "config"
    );
    let overlay = l.base.join("overlay");
    std::fs::create_dir_all(&overlay).unwrap();
    assert_eq!(
        env.fail(
            &overlay,
            &[
                "init",
                "--prefix",
                "det",
                "--checkout",
                moved.to_str().unwrap(),
                "--force"
            ]
        ),
        "config"
    );
    assert_eq!(
        std::fs::read(l.project.join("tasks/.config.toml")).unwrap(),
        config
    );
    assert_eq!(registry_text(&env), registry);
    assert!(!moved.join("tasks").exists() && !overlay.join("tasks").exists());
}

#[test]
fn a_failed_history_step_leaves_no_config_and_no_registry() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let link = l.code.join(".worktrees");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(".worktrees", &link).unwrap();
    let detail = fail_detail(&env, &l.code, &init_records("det", &l.records), "io");
    assert!(
        detail.contains("Too many levels of symbolic links"),
        "{detail}"
    );
    assert!(!l.project.join("tasks/.config.toml").exists());
    let registry = env.home.path().join(".config/tasks/projects.toml");
    assert!(
        !registry.exists() || !registry_text(&env).contains("det"),
        "{}",
        registry_text(&env)
    );
}

/// Makes the registry directory read-only for `run`, restoring it before returning `run`'s
/// result. `None` when the directory stays writable (running as root), so no save can fail.
fn with_read_only_registry<T>(env: &TestEnv, run: impl FnOnce() -> T) -> Option<T> {
    use std::os::unix::fs::PermissionsExt;
    let dir = env.home.path().join(".config/tasks");
    let set = |mode| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode));
    set(0o555).unwrap();
    let probe = dir.join(".probe");
    if std::fs::write(&probe, "").is_ok() {
        std::fs::remove_file(&probe).unwrap();
        set(0o755).unwrap();
        eprintln!("registry directory stays writable (root?); save failure not exercised");
        return None;
    }
    let out = run();
    set(0o755).unwrap();
    Some(out)
}

#[test]
fn a_registry_save_failure_on_a_first_pairing_leaves_no_config() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.init("oth");
    let registry = registry_text(&env);
    let Some(detail) = with_read_only_registry(&env, || {
        fail_detail(&env, &l.code, &init_records("det", &l.records), "io")
    }) else {
        return;
    };
    assert!(detail.contains("Permission denied"), "{detail}");
    assert!(!l.project.join("tasks/.config.toml").exists());
    assert_eq!(registry_text(&env), registry);
}

#[test]
fn init_records_force_relocates_a_moved_checkout() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("[checkout]", "# keep me\n[checkout]")).unwrap();
    l.git(&l.records, &["commit", "-qam", "comment"]);
    let old = l.code.clone();
    let moved = move_checkout(&l, "moved");
    let bytes = std::fs::read(&config).unwrap();
    let registry = registry_text(&env);
    let detail = fail_detail(&env, &moved, &init_records("det", &l.records), "config");
    assert!(
        detail.contains("--force") && detail.contains(&old.display().to_string()),
        "{detail}"
    );
    assert_eq!(std::fs::read(&config).unwrap(), bytes);
    assert_eq!(registry_text(&env), registry);
    let out = env.json(&moved, &init_records_force("det", &l.records));
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("path = \"../../moved\""), "{text}");
    assert!(text.contains("# keep me"), "{text}");
    assert!(text.contains("kind = \"detached\""), "{text}");
    let registry = registry_text(&env);
    assert!(
        registry.contains(&format!("det = {:?}", moved.display().to_string())),
        "{registry}"
    );
    assert!(registry.contains("[[locations.det.former]]"), "{registry}");
    assert!(registry.contains(&old.display().to_string()), "{registry}");
    let warnings: Vec<String> = out["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("was declared at") && w.contains(&old.display().to_string())),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| w.contains("was registered to")),
        "{warnings:?}"
    );
    assert_eq!(env.json(&moved, &["where"])["project"]["prefix"], "det");
    // Rerunning changes nothing.
    let bytes = std::fs::read(&config).unwrap();
    let out = env.json(&moved, &init_records_force("det", &l.records));
    assert_eq!(std::fs::read(&config).unwrap(), bytes);
    assert!(
        !out["warnings"].to_string().contains("was declared at"),
        "{out}"
    );
}

#[test]
fn init_records_force_relocation_keeps_the_decay_opt_out() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{text}\n[decay]\nenabled = false\n")).unwrap();
    l.git(&l.records, &["commit", "-qam", "opt out of decay"]);
    let moved = move_checkout(&l, "moved");
    env.json(&moved, &init_records_force("det", &l.records));
    let written: toml::Value = toml::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    assert!(
        written["checkout"]["path"]
            .as_str()
            .unwrap()
            .ends_with("moved"),
        "{written}"
    );
    assert_eq!(
        written["decay"]["enabled"].as_bool(),
        Some(false),
        "{written}"
    );
}

#[test]
fn init_records_force_refuses_to_relocate_away_from_an_existing_checkout() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let bytes = std::fs::read(&config).unwrap();
    let registry = registry_text(&env);
    let unchanged = |env: &TestEnv| {
        assert_eq!(std::fs::read(&config).unwrap(), bytes);
        assert_eq!(registry_text(env), registry);
    };
    // An unrelated repository while the recorded checkout is live.
    let u = repo(&l.home, &l.base, "u");
    let detail = fail_detail(&env, &u, &init_records_force("det", &l.records), "config");
    assert!(detail.contains("still exists"), "{detail}");
    unchanged(&env);
    // A dangling symlink at the recorded path still counts as existing.
    let old = l.code.clone();
    let moved = move_checkout(&l, "moved");
    std::os::unix::fs::symlink(l.base.join("nowhere"), &old).unwrap();
    let detail = fail_detail(
        &env,
        &moved,
        &init_records_force("det", &l.records),
        "config",
    );
    assert!(detail.contains("still exists"), "{detail}");
    unchanged(&env);
    std::fs::remove_file(&old).unwrap();
    // A subdirectory of the moved checkout is not its top level.
    std::fs::create_dir_all(moved.join("sub")).unwrap();
    assert_eq!(
        env.fail(&moved.join("sub"), &init_records_force("det", &l.records)),
        "config"
    );
    unchanged(&env);
    // Relocation preserves the retired table while updating the checkout path.
    let retired = format!(
        "{}\n[retired]\ndate = \"2026-11-02\"\nreason = \"over\"\n",
        String::from_utf8(bytes.clone()).unwrap()
    );
    std::fs::write(&config, &retired).unwrap();
    env.json(&moved, &init_records_force("det", &l.records));
    let after: toml::Value = toml::from_str(&std::fs::read_to_string(&config).unwrap()).unwrap();
    let before: toml::Value = toml::from_str(&retired).unwrap();
    assert_eq!(after["retired"], before["retired"]);
    assert_eq!(
        env.json(&moved, &["where"])["project"]["root"],
        moved.to_str().unwrap()
    );
}

#[test]
fn relocation_replaces_an_absolute_checkout_path_with_the_relative_form() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(
        &config,
        text.replace(
            "path = \"../../code\"",
            &format!("path = {:?}", l.code.display().to_string()),
        ),
    )
    .unwrap();
    l.git(&l.records, &["commit", "-qam", "absolute"]);
    let moved = move_checkout(&l, "moved");
    env.json(&moved, &init_records_force("det", &l.records));
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("path = \"../../moved\""), "{text}");
    assert!(!text.contains(&l.code.display().to_string()), "{text}");
}

#[test]
fn a_registry_save_failure_during_relocation_restores_the_config() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let moved = move_checkout(&l, "moved");
    let config = l.project.join("tasks/.config.toml");
    let bytes = std::fs::read(&config).unwrap();
    let registry = registry_text(&env);
    let Some(detail) = with_read_only_registry(&env, || {
        fail_detail(&env, &moved, &init_records_force("det", &l.records), "io")
    }) else {
        return;
    };
    assert!(detail.contains("Permission denied"), "{detail}");
    assert_eq!(std::fs::read(&config).unwrap(), bytes);
    assert_eq!(registry_text(&env), registry);
}

#[test]
fn commit_from_the_code_checkout_of_a_detached_project_commits_in_the_records_repository() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, text.replace("commit = true", "commit = false")).unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "no auto commit"]);
    let before = l.porcelain(&l.code);
    let commits: u32 = l
        .git(&l.records, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    // The pairing opens the project from the code checkout; its records commit there.
    let id = common::id_of(env.json(&l.code, &["add", "from the code checkout"]));
    env.json(&l.code, &["commit"]);
    let after: u32 = l
        .git(&l.records, &["rev-list", "--count", "HEAD"])
        .trim()
        .parse()
        .unwrap();
    assert_eq!(after, commits + 1);
    assert!(
        l.git(&l.records, &["show", "--name-only", "--format=", "HEAD"])
            .contains(&format!("det/tasks/{id}.md"))
    );
    assert_eq!(l.porcelain(&l.code), before);
}

#[test]
fn check_under_a_hook_index_matches_the_staged_deletion_window() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &["init", "--prefix", "det"]);
    l.git(&l.code, &["add", "tasks"]);
    l.git(&l.code, &["commit", "-qm", "in-tree records"]);
    register_by_hand(&env, &l, "det");
    // The hook's selectors (GIT_DIR, GIT_WORK_TREE, GIT_INDEX_FILE) point at the code
    // repository: the records repository's queries must not be redirected, while the
    // index read that guards the migration keeps the invoking hook's index.
    let run = |expect_moved: bool, why: &str| {
        let out = hook_cmd(&env, &l.code, &l.code)
            .arg("check")
            .output()
            .unwrap();
        if expect_moved {
            assert_eq!(out.status.code(), Some(1), "{why}: {out:?}");
            let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(error["error"]["kind"], "records_moved", "{why}: {error}");
            assert!(
                error["error"]["detail"]
                    .as_str()
                    .unwrap()
                    .contains("rebase or merge"),
                "{why}: {error}"
            );
        } else {
            assert!(out.status.success(), "{why}: {out:?}");
            let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                check["errors"].as_array().map_or(0, Vec::len),
                0,
                "{why}: {check}"
            );
        }
    };
    // (a) gone from the working tree, still in the hook's (the real) index
    std::fs::remove_file(l.code.join("tasks/.config.toml")).unwrap();
    run(true, "working-tree deletion, index holds the config");
    // (b) the index deletes it while HEAD still tracks it: the removal commit's window
    l.git(&l.code, &["rm", "-r", "-q", "tasks"]);
    run(false, "staged deletion with HEAD still tracking");
    // (c) committed
    l.git(&l.code, &["commit", "-qm", "detach"]);
    run(false, "deletion committed");
}

#[test]
fn a_paired_records_directory_without_a_config_names_the_re_pair_command() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    // The paired records directory is delivered without its config (an interrupted
    // records move, or a partial sync): the advice names the pairing command, not a
    // plain `init` in the records directory, which would create an in-tree project.
    std::fs::remove_file(l.project.join("tasks/.config.toml")).unwrap();
    let detail = fail_detail(&env, &l.code, &["list"], "config");
    assert!(
        detail.contains(&format!(
            "re-pair it with `tasks init --prefix det --records {}` in the checkout",
            l.records.display()
        )),
        "{detail}"
    );
    // The named remedy writes the missing config into the paired directory.
    env.json(
        &l.code,
        &[
            "init",
            "--prefix",
            "det",
            "--records",
            l.records.to_str().unwrap(),
        ],
    );
    assert!(l.project.join("tasks/.config.toml").is_file());
    assert_eq!(
        env.json(&l.code, &["list"])["tasks"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn wide_reads_warn_with_the_records_directory_when_the_records_are_missing() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    std::fs::remove_dir_all(&l.project).unwrap();
    let out = env.json(&l.base, &["list", "--all-projects"]);
    assert!(
        out["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().is_some_and(|w| {
                w.contains("det at") && w.contains(&l.project.display().to_string())
            })),
        "{out}"
    );
}

#[test]
fn a_records_pairing_spelled_through_a_symlink_compares_by_identity() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    // A registry value written through a symlinked records root resolves to the same
    // directory: the registered-copy comparisons are by identity, so running in the
    // records directory still sees the registered copy instead of another one.
    let link = l.base.join("records-link");
    std::os::unix::fs::symlink(&l.records, &link).unwrap();
    write_registry(
        &env,
        &format!(
            "[projects]\ndet = {:?}\n\n[records]\ndet = {:?}\n",
            l.code.display().to_string(),
            link.join("det").display().to_string()
        ),
    );
    let out = env.json(&l.project, &["unretire"]);
    assert_eq!(out["prefix"], "det", "{out}");
    assert_eq!(out["retired"], serde_json::Value::Null, "{out}");
    let out = env.json(&l.code, &["list"]);
    assert_eq!(out["tasks"].as_array().unwrap().len(), 0, "{out}");
}

#[test]
fn adopt_refuses_when_the_old_records_directory_still_holds_a_project() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let id = common::id_of(env.json(&l.project, &["add", "first"]));
    let renamed = id.replacen("det-", "dtx-", 1);
    // The sync delivers the renamed directory but the old one, with its config, is still
    // in place: adopting would repoint the registry and orphan the old records copy.
    let moved = l.records.join("dtx");
    std::fs::create_dir_all(moved.join("tasks")).unwrap();
    let old = l.project.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&old).unwrap();
    std::fs::write(
        moved.join(format!("tasks/{renamed}.md")),
        text.replacen(&id, &renamed, 1),
    )
    .unwrap();
    let config = moved.join("tasks/.config.toml");
    std::fs::write(
        &config,
        std::fs::read_to_string(l.project.join("tasks/.config.toml"))
            .unwrap()
            .replace("prefix = \"det\"", "prefix = \"dtx\""),
    )
    .unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "synced rename"]);
    let detail = fail_detail(
        &env,
        &l.code,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains("still holds a tasks project"), "{detail}");
    assert!(
        detail.contains(&l.project.display().to_string()),
        "{detail}"
    );
    // Removing the stale old copy lets the adoption through.
    std::fs::remove_dir_all(&l.project).unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "old copy removed"]);
    let out = env.json(&l.code, &["rename", "det", "dtx", "--adopt"]);
    assert_eq!(out["recovery"], "fresh", "{out}");
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(
        registry["records"]["dtx"].as_str(),
        moved.to_str(),
        "{registry}"
    );
}

#[test]
fn adopt_allows_reclaimed_successor_but_refuses_forged_or_incomplete_old_records() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let successor_code = repo(&l.home, &l.base, "successor");
    let id = common::id_of(env.json(&l.project, &["add", "first"]));
    let renamed = id.replacen("det-", "dtx-", 1);
    let moved = l.records.join("dtx");
    std::fs::create_dir_all(moved.join("tasks")).unwrap();
    let old_task = l.project.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&old_task).unwrap();
    std::fs::write(
        moved.join(format!("tasks/{renamed}.md")),
        text.replacen(&id, &renamed, 1),
    )
    .unwrap();
    let base_config = std::fs::read_to_string(l.project.join("tasks/.config.toml")).unwrap();
    let dtx_config_path = moved.join("tasks/.config.toml");
    let old_config_path = l.project.join("tasks/.config.toml");

    // 1. Retired predecessor still pointing at det2 (handoff incomplete) with stale old dir: refused.
    std::fs::write(
        &dtx_config_path,
        format!(
            "{}\n[retired]\ndate = \"2026-12-19\"\nreason = \"superseded\"\nsuccessor = \"det2\"\n",
            base_config.replace("prefix = \"det\"", "prefix = \"dtx\"")
        ),
    )
    .unwrap();
    let detail = fail_detail(
        &env,
        &l.code,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains("still holds a tasks project"), "{detail}");

    // Now mark dtx as retired with successor = "det" (Step 2's predecessor update).
    std::fs::write(
        &dtx_config_path,
        format!(
            "{}\n[retired]\ndate = \"2026-12-19\"\nreason = \"superseded\"\nsuccessor = \"det\"\n",
            base_config.replace("prefix = \"det\"", "prefix = \"dtx\"")
        ),
    )
    .unwrap();

    // 2. Old dir claims a different predecessor prefix: refused.
    let occupant_for = |checkout: &std::path::Path, pred_prefix: &str| {
        format!(
            "prefix = \"det\"\n\n[checkout]\nkind = \"detached\"\npath = {:?}\n\n[predecessor]\nprefix = {pred_prefix:?}\nsuccessor_alias = \"det2\"\nsuffixes = []\n",
            checkout.to_str().unwrap()
        )
    };
    std::fs::write(&old_config_path, occupant_for(&successor_code, "oth")).unwrap();
    let detail = fail_detail(
        &env,
        &l.code,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains("still holds a tasks project"), "{detail}");

    // 3. Old dir claims the same checkout root as the predecessor: refused.
    std::fs::write(&old_config_path, occupant_for(&l.code, "dtx")).unwrap();
    let detail = fail_detail(
        &env,
        &l.code,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains("still holds a tasks project"), "{detail}");

    // 4. Old dir has a corrupt config: refused.
    std::fs::write(&old_config_path, "prefix = [broken\n").unwrap();
    let detail = fail_detail(
        &env,
        &l.code,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains("still holds a tasks project"), "{detail}");

    // 5. Valid reclaimed successor at old_dir (distinct checkout, predecessor = dtx): succeeds.
    std::fs::write(&old_config_path, occupant_for(&successor_code, "dtx")).unwrap();
    l.git(&l.records, &["add", "-A"]);
    l.git(&l.records, &["commit", "-qm", "reclaimed successor"]);
    let out = env.json(&l.code, &["rename", "det", "dtx", "--adopt"]);
    assert_eq!(out["recovery"], "fresh", "{out}");
    let registry: toml::Value = toml::from_str(&registry_text(&env)).unwrap();
    assert_eq!(
        registry["records"]["dtx"].as_str(),
        moved.to_str(),
        "{registry}"
    );
}

#[test]
fn init_records_refuses_a_records_root_inside_another_registered_project() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let outer = repo(&l.home, &l.base, "outer");
    env.json(&outer, &["init", "--prefix", "out"]);
    // A plain directory for records, nested in another project's working tree: the
    // project's git queries would land in that project's repository.
    let records_root = outer.join("records");
    std::fs::create_dir_all(&records_root).unwrap();
    let detail = fail_detail(&env, &l.code, &init_records("det", &records_root), "config");
    assert!(
        detail.contains("overlaps registered project out"),
        "{detail}"
    );
    assert!(!records_root.join("det").exists());
    // A records root that is its own repository inside that tree is caught by
    // containment, the way a nested code repository is (validate_checkout's rule).
    let nested_repo = repo(&l.home, &records_root, "root");
    let detail = fail_detail(&env, &l.code, &init_records("det", &nested_repo), "config");
    assert!(
        detail.contains("overlaps registered project out"),
        "{detail}"
    );
}

#[test]
fn init_records_admits_a_fresh_sibling_under_a_shared_records_root() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &init_records("det", &l.records));
    // A linked project keeps its records in the shared repository too, so its registered
    // root, unlike its checkout, is in the repository that holds the new records.
    let linked = l.records.join("lnk");
    std::fs::create_dir_all(&linked).unwrap();
    let linked_code = repo(&l.home, &l.base, "linked-code");
    env.json(
        &linked,
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            linked_code.to_str().unwrap(),
        ],
    );
    let sibling = l.records.join("sib");
    assert!(!sibling.exists());
    let code = repo(&l.home, &l.base, "sibling-code");
    let out = env.json(&code, &init_records("sib", &l.records));
    assert_eq!(out["records"], sibling.display().to_string());
    // The same command again, now that the directory exists, is the idempotent path.
    env.json(&code, &init_records("sib", &l.records));
    // Nor is the linked project's root code when another directory of that repository is
    // the records root.
    let other_store = l.records.join("other-store");
    std::fs::create_dir_all(&other_store).unwrap();
    let code = repo(&l.home, &l.base, "other-code");
    env.json(&code, &init_records("oth", &other_store));
    // A records root outside any repository is shared the same way.
    let plain = l.base.join("plain-records");
    std::fs::create_dir_all(&plain).unwrap();
    for (prefix, name) in [("pla", "plain-a"), ("plb", "plain-b")] {
        let code = repo(&l.home, &l.base, name);
        env.json(&code, &init_records(prefix, &plain));
    }
}

#[test]
fn init_records_admits_a_sibling_beside_an_in_tree_entry_of_the_store() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    // An in-tree entry has no code checkout: its root is a records directory of the
    // store, so sharing the store's repository with it is no conflict.
    let entry = l.records.join("ent");
    std::fs::create_dir_all(&entry).unwrap();
    env.json(&entry, &["init", "--prefix", "ent"]);
    let args = init_records("det", &l.records);
    env.json(&l.code, &args);
    env.json(&l.code, &args);
    // Nor is an entry whose config is gone, which no longer declares its kind.
    std::fs::remove_file(entry.join("tasks/.config.toml")).unwrap();
    let code = repo(&l.home, &l.base, "sibling-code");
    env.json(&code, &init_records("sib", &l.records));
}

#[test]
fn init_records_refuses_records_nested_in_a_siblings_records_directory() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &init_records("det", &l.records));
    let code = repo(&l.home, &l.base, "sibling-code");
    let args = init_records("sib", &l.project);
    let detail = fail_detail(&env, &code, &args, "config");
    assert!(
        detail.contains("overlaps registered project det"),
        "{detail}"
    );
    assert!(!l.project.join("sib").exists());
    // The derived directory already existing changes nothing.
    std::fs::create_dir_all(l.project.join("sib")).unwrap();
    let detail = fail_detail(&env, &code, &args, "config");
    assert!(
        detail.contains("overlaps registered project det"),
        "{detail}"
    );
}

#[test]
fn init_records_refuses_a_records_root_in_a_worktree_of_another_projects_code() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    // An in-tree project, whose code repository is its registered root's.
    let outer = repo(&l.home, &l.base, "outer");
    env.json(&outer, &["init", "--prefix", "out"]);
    // A linked project, whose code repository is only its checkout's.
    let linked = l.records.join("lnk");
    std::fs::create_dir_all(&linked).unwrap();
    let linked_code = repo(&l.home, &l.base, "linked-code");
    env.json(
        &linked,
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            linked_code.to_str().unwrap(),
        ],
    );
    for (code, prefix) in [(&outer, "out"), (&linked_code, "lnk")] {
        // Stored outside the checkout, so containment alone misses it.
        let worktree = l.base.join(format!("{prefix}-worktree"));
        l.git(
            code,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "side",
                worktree.to_str().unwrap(),
            ],
        );
        let args = init_records("det", &worktree);
        let expected = format!("overlaps registered project {prefix}");
        let detail = fail_detail(&env, &l.code, &args, "config");
        assert!(detail.contains(&expected), "{detail}");
        assert!(!worktree.join("det").exists());
        std::fs::create_dir_all(worktree.join("det")).unwrap();
        let detail = fail_detail(&env, &l.code, &args, "config");
        assert!(detail.contains(&expected), "{detail}");
    }
}

#[test]
fn init_records_refuses_a_worktree_of_a_relocating_projects_registered_code() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    env.json(&l.code, &init_records("det", &l.records));
    // The synced config names the checkout's next place; this host's registry still names
    // the live one, whose repository is that project's code all the same.
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("../../code\""), "{text}");
    std::fs::write(&config, text.replace("../../code\"", "../../moved\"")).unwrap();
    let code = repo(&l.home, &l.base, "sibling-code");
    let detail = fail_detail(&env, &code, &init_records("sib", &l.wt), "config");
    assert!(
        detail.contains("overlaps registered project det"),
        "{detail}"
    );
    assert!(!l.wt.join("sib").exists());
}

#[test]
fn init_records_refuses_a_records_root_that_is_another_projects_checkout() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let linked = l.records.join("lnk");
    std::fs::create_dir_all(&linked).unwrap();
    let linked_code = repo(&l.home, &l.base, "linked-code");
    env.json(
        &linked,
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            linked_code.to_str().unwrap(),
        ],
    );
    // A detached project whose synced config declares a checkout this host has not
    // adopted yet.
    env.json(&l.code, &init_records("det", &l.records));
    let next = repo(&l.home, &l.base, "next-code");
    let config = l.project.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.contains("../../code\""), "{text}");
    std::fs::write(&config, text.replace("../../code\"", "../../next-code\"")).unwrap();
    let code = repo(&l.home, &l.base, "sibling-code");
    for (checkout, prefix) in [(&linked_code, "lnk"), (&next, "det")] {
        let detail = fail_detail(&env, &code, &init_records("sib", checkout), "config");
        assert!(
            detail.contains(&format!("overlaps registered project {prefix}")),
            "{detail}"
        );
        assert!(!checkout.join("sib").exists());
    }
}

#[test]
fn init_records_refuses_a_worktree_of_a_project_beside_it_under_the_records_root() {
    for kind in ["in-tree", "linked", "detached"] {
        let mut env = TestEnv::new();
        let l = layout(&mut env, "det");
        // A plain directory of checkouts named as the records root, holding a project's
        // checkout and a worktree of it at the derived directory.
        let source = l.base.join("src");
        std::fs::create_dir_all(&source).unwrap();
        let other = repo(&l.home, &source, "other");
        match kind {
            "in-tree" => env.json(&other, &["init", "--prefix", "oth"]),
            "detached" => env.json(&other, &init_records("oth", &l.records)),
            _ => {
                let records = l.records.join("oth");
                std::fs::create_dir_all(&records).unwrap();
                let checkout = other.to_str().unwrap();
                env.json(
                    &records,
                    &["init", "--prefix", "oth", "--checkout", checkout],
                )
            }
        };
        let worktree = source.join("det");
        let path = worktree.to_str().unwrap();
        l.git(&other, &["worktree", "add", "-q", "-b", "side", path]);
        let detail = fail_detail(&env, &l.code, &init_records("det", &source), "config");
        assert!(
            detail.contains("overlaps registered project oth"),
            "{kind}: {detail}"
        );
        assert!(!worktree.join("tasks").exists(), "{kind}");
    }
}

#[test]
fn init_records_refuses_a_symlinked_records_entry_with_another_name() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    // Register an existing project so projects.toml is present and must stay byte-identical.
    let existing = repo(&l.home, &l.base, "existing");
    env.json(&existing, &["init", "--prefix", "ext"]);
    let before = registry_text(&env);

    // Symlinked <records-root>/<prefix> pointing to a directory with another name.
    let target = l.base.join("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    let entry = l.records.join("det");
    std::os::unix::fs::symlink(&target, &entry).unwrap();

    let args = init_records("det", &l.records);
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert!(!target.join("tasks").exists());
    assert_eq!(registry_text(&env), before);

    // Adding --force still refuses and leaves the registry untouched.
    let mut forced = args.to_vec();
    forced.push("--force");
    let detail = fail_detail(&env, &l.code, &forced, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert!(!target.join("tasks").exists());
    assert_eq!(registry_text(&env), before);

    // Even when the target already holds a matching prefix config, nothing is written.
    std::fs::create_dir_all(target.join("tasks")).unwrap();
    let cfg = target.join("tasks/.config.toml");
    let cfg_text = "prefix = \"det\"\n";
    std::fs::write(&cfg, cfg_text).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert_eq!(std::fs::read_to_string(&cfg).unwrap(), cfg_text);
    assert_eq!(registry_text(&env), before);
    std::fs::remove_file(&entry).unwrap();

    // A relative symlink resolving to the records root itself (named "records", not "det").
    std::os::unix::fs::symlink(".", &entry).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(
        detail.contains(&format!("is a symlink to {},", l.records.display())),
        "{detail}"
    );
    assert_eq!(registry_text(&env), before);
    std::fs::remove_file(&entry).unwrap();

    // A dangling symlink at <records-root>/<prefix> refuses cleanly before any write.
    std::os::unix::fs::symlink("../nowhere", &entry).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains("../nowhere"), "{detail}");
    assert_eq!(registry_text(&env), before);
    std::fs::remove_file(&entry).unwrap();

    // A symlink loop (ELOOP) refuses as config naming the symlink and its target.
    std::os::unix::fs::symlink("det", &entry).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains("symlink loop to det"), "{detail}");
    assert_eq!(registry_text(&env), before);
    std::fs::remove_file(&entry).unwrap();

    // A dangling symlink traversing a regular file (ENOTDIR) refuses as config naming both.
    let blocker = l.records.join("blocker");
    std::fs::write(&blocker, "x\n").unwrap();
    std::os::unix::fs::symlink("blocker/sub", &entry).unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains("blocker/sub"), "{detail}");
    assert_eq!(registry_text(&env), before);

    // Every later command still loads the untouched registry cleanly.
    let projects = env.json(&existing, &["projects"]);
    assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
}

#[test]
fn init_records_refuses_misnamed_symlink_before_opening_target() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let target = l.base.join("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    let entry = l.records.join("det");
    std::os::unix::fs::symlink(&target, &entry).unwrap();
    let args = init_records("det", &l.records);

    // 1. Target holds a project on this host with a pending attach journal: init must refuse
    // before Project::open can run attachment recovery and mutate the target.
    #[cfg(debug_assertions)]
    {
        env.json(&target, &["init", "--prefix", "els"]);
        let id = common::id_of(env.json(&target, &["add", "t"]));
        let note_file = target.join("report.md");
        std::fs::write(&note_file, b"payload").unwrap();
        let stopped = env
            .cmd(&target)
            .env("TASKS_ATTACH_STOP_AFTER", "saved")
            .args(["attach", &id, note_file.to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(stopped.status.code(), Some(86), "{stopped:?}");
        let published = target.join(format!("tasks/files/{id}/report.md"));
        assert!(!published.exists());
        let before_attach_refusal = registry_text(&env);
        let detail = fail_detail(&env, &l.code, &args, "config");
        assert!(detail.contains(&entry.display().to_string()), "{detail}");
        assert!(detail.contains(&target.display().to_string()), "{detail}");
        assert_eq!(registry_text(&env), before_attach_refusal);
        assert!(
            !published.exists(),
            "refused init ran attachment recovery on symlink target"
        );
    }

    // 2. Malformed TOML in the target config still refuses with the symlink error.
    // Unregister `els` first so unrelated project scans in subtest 3 do not read the broken file.
    #[cfg(debug_assertions)]
    env.json(&target, &["unregister", "els"]);
    std::fs::create_dir_all(target.join("tasks")).unwrap();
    std::fs::write(target.join("tasks/.config.toml"), "not valid = [\n").unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");

    // 3. Registered active prefix at another checkout + matching config in target:
    // without --force, still refuses the symlink instead of suggesting --force;
    // with --force and a retired target config, still refuses the symlink instead of retired_project.
    let other_checkout = repo(&l.home, &l.base, "other-checkout");
    env.json(&other_checkout, &["init", "--prefix", "det"]);
    let before = registry_text(&env);
    std::fs::write(target.join("tasks/.config.toml"), "prefix = \"det\"\n").unwrap();
    let detail = fail_detail(&env, &l.code, &args, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert!(!detail.contains("--force"), "{detail}");
    assert_eq!(registry_text(&env), before);

    std::fs::write(
        target.join("tasks/.config.toml"),
        "prefix = \"det\"\n\n[retired]\nreason = \"done\"\nat = \"2026-12-01T00:00:00Z\"\n",
    )
    .unwrap();
    let mut forced = args.to_vec();
    forced.push("--force");
    let detail = fail_detail(&env, &l.code, &forced, "config");
    assert!(detail.contains(&entry.display().to_string()), "{detail}");
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert_eq!(registry_text(&env), before);
}

#[test]
fn adopt_refuses_a_symlinked_records_entry_with_another_name() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    register(&env, &l, "det");
    let id = common::id_of(env.json(&l.project, &["add", "first"]));
    let renamed = id.replacen("det-", "dtx-", 1);

    let target = l.base.join("elsewhere");
    std::fs::create_dir_all(target.join("tasks")).unwrap();
    let old_task = l.project.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&old_task).unwrap();
    std::fs::write(
        target.join(format!("tasks/{renamed}.md")),
        text.replacen(&id, &renamed, 1),
    )
    .unwrap();
    let cfg = std::fs::read_to_string(l.project.join("tasks/.config.toml"))
        .unwrap()
        .replace("prefix = \"det\"", "prefix = \"dtx\"")
        .replace("../../code", "../code");
    std::fs::write(target.join("tasks/.config.toml"), cfg).unwrap();
    std::fs::remove_dir_all(&l.project).unwrap();
    let entry = l.records.join("dtx");
    std::os::unix::fs::symlink(&target, &entry).unwrap();

    let before = registry_text(&env);
    for args in [
        &["rename", "det", "dtx", "--adopt", "--explain"][..],
        &["rename", "det", "dtx", "--adopt"][..],
    ] {
        let detail = fail_detail(&env, &l.code, args, "config");
        assert!(detail.contains(&entry.display().to_string()), "{detail}");
        assert!(detail.contains(&target.display().to_string()), "{detail}");
        assert_eq!(registry_text(&env), before);
    }

    // Running --adopt directly from the misnamed target directory (even without the
    // symlink at <records-root>/dtx) also refuses before writing claims or the registry.
    std::fs::remove_file(&entry).unwrap();
    let explained = env.json(&target, &["rename", "det", "dtx", "--adopt", "--explain"]);
    assert_eq!(explained["recovery"], "refuse", "{explained}");
    let detail = fail_detail(
        &env,
        &target,
        &["rename", "det", "dtx", "--adopt"],
        "validation",
    );
    assert!(detail.contains(&target.display().to_string()), "{detail}");
    assert_eq!(registry_text(&env), before);

    let projects = env.json(&l.base, &["projects"]);
    assert_eq!(projects["projects"].as_array().unwrap().len(), 1);
}

#[test]
fn init_records_accepts_a_symlinked_records_root_and_same_named_entry() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let root_link = l.base.join("records-link");
    std::os::unix::fs::symlink(&l.records, &root_link).unwrap();

    // Symlinked records root with fresh (absent) entry, then idempotent rerun when present.
    let out = env.json(&l.code, &init_records("det", &root_link));
    assert_eq!(out["records"], l.project.display().to_string());
    let out = env.json(&l.code, &init_records("det", &root_link));
    assert_eq!(out["records"], l.project.display().to_string());
    assert_eq!(env.json(&l.code, &["where"])["project"]["prefix"], "det");

    // A symlinked entry whose resolved target keeps the prefix name still loads cleanly.
    let alt = l.base.join("alt/sib");
    std::fs::create_dir_all(&alt).unwrap();
    std::os::unix::fs::symlink(&alt, l.records.join("sib")).unwrap();
    let sibling_code = repo(&l.home, &l.base, "sibling-code");
    let out = env.json(&sibling_code, &init_records("sib", &l.records));
    assert_eq!(out["records"], alt.display().to_string());
    assert_eq!(
        env.json(&sibling_code, &["where"])["project"]["prefix"],
        "sib"
    );
    let projects = env.json(&l.code, &["projects"]);
    assert_eq!(projects["projects"].as_array().unwrap().len(), 2);
}

#[test]
fn init_records_reads_records_root_repository_lazily_for_bare_and_broken_stores() {
    let mut env = TestEnv::new();
    let l = layout(&mut env, "det");
    let seed = repo(&l.home, &l.base, "seed");

    // 1. Bare-container layout: store/.git points at store/.bare, with each project's
    // records in a worktree of it.
    let container = l.base.join("bare-container");
    std::fs::create_dir_all(&container).unwrap();
    let bare_inner = container.join(".bare");
    l.git(
        &l.base,
        &[
            "clone",
            "-q",
            "--bare",
            seed.to_str().unwrap(),
            bare_inner.to_str().unwrap(),
        ],
    );
    std::fs::write(container.join(".git"), "gitdir: ./.bare\n").unwrap();
    for branch in ["pa", "pb", "lnk", "cit", "ccl", "cp"] {
        let wt = container.join(branch);
        l.git(
            &bare_inner,
            &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()],
        );
    }
    let code_a = repo(&l.home, &l.base, "code-a");
    let code_b = repo(&l.home, &l.base, "code-b");
    let code_lnk = repo(&l.home, &l.base, "code-lnk");
    let code_ccl = repo(&l.home, &l.base, "code-ccl");
    let code_cp = repo(&l.home, &l.base, "code-cp");
    let out = env.json(&code_a, &init_records("pa", &container));
    assert_eq!(out["records"], container.join("pa").display().to_string());
    // Idempotent rerun for an already paired project in the bare-container store.
    let out = env.json(&code_a, &init_records("pa", &container));
    assert_eq!(out["records"], container.join("pa").display().to_string());
    // A linked sibling and a second detached project in the same bare-container store.
    env.json(
        &container.join("lnk"),
        &[
            "init",
            "--prefix",
            "lnk",
            "--checkout",
            code_lnk.to_str().unwrap(),
        ],
    );
    let out = env.json(&code_b, &init_records("pb", &container));
    assert_eq!(out["records"], container.join("pb").display().to_string());
    // An in-tree worktree sibling and a config-less linked worktree sibling in the same
    // bare-container store are store entries too, not raw git errors.
    env.json(&container.join("cit"), &["init", "--prefix", "cit"]);
    env.json(
        &container.join("ccl"),
        &[
            "init",
            "--prefix",
            "ccl",
            "--checkout",
            code_ccl.to_str().unwrap(),
        ],
    );
    std::fs::remove_file(container.join("ccl/tasks/.config.toml")).unwrap();
    let out = env.json(&code_a, &init_records("pa", &container));
    assert_eq!(out["records"], container.join("pa").display().to_string());
    let out = env.json(&code_cp, &init_records("cp", &container));
    assert_eq!(out["records"], container.join("cp").display().to_string());

    // 2. Plain bare repository as the records root, holding worktrees at <root>/<prefix>,
    // including in-tree and config-less linked worktree siblings.
    let plain_bare = l.base.join("plain-bare");
    l.git(
        &l.base,
        &[
            "clone",
            "-q",
            "--bare",
            seed.to_str().unwrap(),
            plain_bare.to_str().unwrap(),
        ],
    );
    for branch in ["pc", "bit", "bcl", "bp"] {
        let wt = plain_bare.join(branch);
        l.git(
            &plain_bare,
            &["worktree", "add", "-q", "-b", branch, wt.to_str().unwrap()],
        );
    }
    let pc_wt = plain_bare.join("pc");
    let code_c = repo(&l.home, &l.base, "code-c");
    let out = env.json(&code_c, &init_records("pc", &plain_bare));
    assert_eq!(out["records"], pc_wt.display().to_string());
    env.json(&plain_bare.join("bit"), &["init", "--prefix", "bit"]);
    let code_bcl = repo(&l.home, &l.base, "code-bcl");
    env.json(
        &plain_bare.join("bcl"),
        &[
            "init",
            "--prefix",
            "bcl",
            "--checkout",
            code_bcl.to_str().unwrap(),
        ],
    );
    std::fs::remove_file(plain_bare.join("bcl/tasks/.config.toml")).unwrap();
    let code_bp = repo(&l.home, &l.base, "code-bp");
    let out = env.json(&code_bp, &init_records("bp", &plain_bare));
    assert_eq!(out["records"], plain_bare.join("bp").display().to_string());

    // 3. Records root with a broken .git gitfile while <root>/<prefix> is its own
    // standalone repository (and beside an in-tree sibling in its own repository).
    let broken = l.base.join("broken-store");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join(".git"), "gitdir: /nonexistent/orphan\n").unwrap();
    let it_dir = repo(&l.home, &broken, "it");
    env.json(&it_dir, &["init", "--prefix", "it"]);
    let pd_dir = repo(&l.home, &broken, "pd");
    let code_d = repo(&l.home, &l.base, "code-d");
    let out = env.json(&code_d, &init_records("pd", &broken));
    assert_eq!(out["records"], pd_dir.display().to_string());

    // 4. Negative guard: under a broken-.git records root, a worktree of a relocating
    // detached project's registered code checkout inside that root still refuses with
    // config overlap rather than querying the broken records root and failing with io.
    let reloc_code = repo(&l.home, &broken, "reloc-code");
    env.json(&reloc_code, &init_records("rel", &l.records));
    let rel_cfg = l.records.join("rel/tasks/.config.toml");
    let rel_text = std::fs::read_to_string(&rel_cfg).unwrap();
    let next_code = repo(&l.home, &l.base, "reloc-next");
    std::fs::write(
        &rel_cfg,
        rel_text.replace(
            rel_text
                .lines()
                .find(|line| line.starts_with("path = "))
                .unwrap(),
            &format!("path = {:?}", next_code.display().to_string()),
        ),
    )
    .unwrap();
    let pe_wt = broken.join("pe");
    l.git(
        &reloc_code,
        &["worktree", "add", "-q", "-b", "pe", pe_wt.to_str().unwrap()],
    );
    let code_e = repo(&l.home, &l.base, "code-e");
    let detail = fail_detail(&env, &code_e, &init_records("pe", &broken), "config");
    assert!(
        detail.contains("overlaps registered project rel"),
        "{detail}"
    );
    assert!(!pe_wt.join("tasks").exists());

    // 5. Under a broken-.git records root (orphaned gitfile, empty .git dir, or corrupt
    // gitfile), a worktree of a standalone in-tree sibling inside that root refuses with
    // config overlap rather than worktree_orphaned or io.
    let pf_wt = broken.join("pf");
    l.git(
        &it_dir,
        &["worktree", "add", "-q", "-b", "pf", pf_wt.to_str().unwrap()],
    );
    let code_f = repo(&l.home, &l.base, "code-f");
    let marker = broken.join(".git");
    for kind in ["orphaned", "empty-dir", "corrupt"] {
        if marker.is_dir() {
            std::fs::remove_dir(&marker).unwrap();
        } else if marker.exists() {
            std::fs::remove_file(&marker).unwrap();
        }
        match kind {
            "orphaned" => std::fs::write(&marker, "gitdir: /nonexistent/orphan\n").unwrap(),
            "empty-dir" => std::fs::create_dir(&marker).unwrap(),
            "corrupt" => std::fs::write(&marker, "not a valid gitfile\n").unwrap(),
            _ => unreachable!(),
        }
        let detail = fail_detail(&env, &code_f, &init_records("pf", &broken), "config");
        assert!(
            detail.contains("overlaps registered project it"),
            "{kind}: {detail}"
        );
        assert!(!pf_wt.join("tasks").exists(), "{kind}");
    }
}
