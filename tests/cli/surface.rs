//! End-to-end CLI tests for CLI vocabulary conformance, `--version`, sparse JSON, and closed pipes.

use crate::cli_env::write_project_color;
use crate::common;
use crate::common::{TestEnv, accept_feedback, id_of};

#[test]
fn list_help_shows_sort_values_and_examples() {
    let env = TestEnv::new();
    let out = env
        .cmd(env.home.path())
        .args(["list", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("Filter by status (repeatable)"), "{text}");
    assert!(text.contains("Filter by tag (repeatable)"), "{text}");
    assert!(text.contains("Only tasks owned by this value"), "{text}");
    assert!(text.contains("--sort <SORT>"), "{text}");
    assert!(
        text.contains("priority (then last activity), updated, or created"),
        "{text}"
    );
    assert!(text.contains("[default: priority]"), "{text}");
    assert!(text.contains("Examples:"), "{text}");
    assert!(text.contains("tasks list --sort updated"), "{text}");
    assert!(text.contains("tasks list -n 5 --sort updated"), "{text}");
    assert!(
        text.contains("tasks list --status todo --tag cli"),
        "{text}"
    );
}

#[test]
fn no_project_is_an_error_and_usage_errors_exit_2() {
    let env = TestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(env.fail(dir.path(), &["list"]), "no_project");
    let out = env.cmd(dir.path()).args(["frobnicate"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn tasks_format_env_must_be_valid() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // A flag overrides a valid TASKS_FORMAT, never the check on an invalid one.
    for args in [
        &["list"][..],
        &["--pretty", "list"][..],
        &["--json", "list"][..],
    ] {
        let out = env
            .cmd(&dir)
            .env("TASKS_FORMAT", "xml")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(
            text.contains("\"kind\":\"config\"")
                && text.contains("TASKS_FORMAT must be json or pretty"),
            "{args:?}: {text}"
        );
    }
}

/// A pipe whose read end is closed before the child writes: the first write gets EPIPE
/// whatever the output's size. Piping to `head` is the same situation with a race in it.
fn closed_pipe() -> (std::io::PipeReader, std::process::Stdio) {
    let (reader, writer) = std::io::pipe().unwrap();
    (reader, std::process::Stdio::from(writer))
}

#[test]
fn a_closed_stdout_reader_ends_the_command_quietly() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "T", "-p", "2"]));

    let (reader, stdout) = closed_pipe();
    let child = env
        .raw(&dir)
        .args(["show", &id, "--pretty"])
        .stdout(stdout)
        .spawn()
        .unwrap();
    drop(reader);
    let out = child.wait_with_output().unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(out.status.code(), Some(0), "{stderr}");
}

#[test]
fn a_closed_stderr_reader_does_not_panic_either() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    // The error path writes to stderr and exits 1. With nothing reading it, the exit code
    // must still be the one the command earned -- not 101 from a panic.
    let (reader, stderr) = closed_pipe();
    let mut child = env
        .raw(&dir)
        .args(["show", "sci-abcdef"])
        .stderr(stderr)
        .spawn()
        .unwrap();
    drop(reader);
    let status = child.wait().unwrap();

    assert_eq!(status.code(), Some(1));
}

#[test]
fn a_closed_stdout_reader_does_not_hide_what_check_found() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    std::fs::write(dir.join("tasks/sci-abcdef.md"), "garbage").unwrap();

    // Falling through rather than exiting on the broken pipe is what keeps this 1: the
    // findings are real whether or not anyone read the report.
    let (reader, stdout) = closed_pipe();
    let child = env
        .raw(&dir)
        .args(["check"])
        .stdout(stdout)
        .spawn()
        .unwrap();
    drop(reader);
    let out = child.wait_with_output().unwrap();

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(out.status.code(), Some(1), "{stderr}");
}

#[test]
fn sparse_json_omits_unset_task_fields_but_preserves_values_and_envelopes() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let empty = env.json(&dir, &["list"]);
    assert_eq!(empty, serde_json::json!({"tasks": [], "warnings": []}));
    let empty_next = env.json(&dir, &["next"]);
    assert_eq!(empty_next.get("next"), Some(&serde_json::Value::Null));

    let id = id_of(env.json(&dir, &["add", "Sparse", "-p", "0"]));
    let raw = env.read(&dir, &format!("tasks/{id}.md"));
    for command in ["list", "ready"] {
        let out = env.json(&dir, &[command]);
        let row = &out["tasks"][0];
        assert_eq!(row["id"], id);
        assert_eq!(row["priority"], 0);
        assert_eq!(row["parallel"], false);
        assert_eq!(row["child_count"], 0);
        assert_eq!(row["open_descendant_count"], 0);
        for key in [
            "size", "process", "owner", "claim", "park", "tags", "depends",
        ] {
            assert!(row.get(key).is_none(), "{command}: {key}: {row}");
        }
        assert_eq!(out["warnings"], serde_json::json!([]));
    }
    let prime = env.json(&dir, &["prime"]);
    assert!(prime["ready"][0].get("size").is_none());
    assert!(prime["roadmap"][0].get("children").is_none());
    assert_eq!(prime["doing"], serde_json::json!([]));
    let tree = env.json(&dir, &["tree"]);
    assert!(tree["nodes"][0].get("children").is_none());
    let show = env.json(&dir, &["show", &id]);
    for key in ["size", "tags", "depends"] {
        assert!(show["task"].get(key).is_none(), "{key}: {show}");
    }
    assert_eq!(
        show["task"]["notes"].as_array().unwrap().len(),
        1,
        "only the creation note: {show}"
    );
    for key in [
        "claim",
        "parent",
        "spec_path",
        "step_found",
        "depends_on",
        "children",
    ] {
        assert!(show.get(key).is_none(), "{key}: {show}");
    }
    assert_eq!(show["task"]["body"], "");
    let next = env.json(&dir, &["next"]);
    assert_eq!(next["next"]["task"], show["task"]);
    assert!(next["next"].get("depends_on").is_none());
    assert_eq!(env.read(&dir, &format!("tasks/{id}.md")), raw);

    env.json(
        &dir,
        &["edit", &id, "--tag", "cli", "--size", "s", "--every", "30d"],
    );
    let row = &env.json(&dir, &["list"])["tasks"][0];
    assert_eq!(row["tags"], serde_json::json!(["cli"]));
    assert_eq!(row["size"], "s");
    assert_eq!(row["periodic"]["every"], "30d");
    assert_eq!(row["periodic"]["due_now"], false);
    assert!(row["periodic"].get("due").is_none());
    assert!(row["periodic"].get("last_done").is_none());
    env.json(&dir, &["park", &id, "Resume here"]);
    let parked = env.json(&dir, &["list", "--parked"]);
    let row = &parked["tasks"][0];
    assert!(row.get("depends").is_none());
    assert!(row.get("parent").is_none());
    assert_eq!(row["park"]["next_step"], "Resume here");
    assert!(row["park"].get("reason").is_none());
    assert_eq!(row["parallel"], false);
}

// ---- The shared CLI vocabulary: the behaviour half of the conformance test (the
// structural half is `surface::tests::parser_surface_equals_table`). The vocabulary and
// its design live with the table vendored as tools/cli.toml; see its header.

fn table_commands() -> Vec<Vec<String>> {
    let doc: toml::Value = toml::from_str(include_str!("../../tools/cli.toml")).unwrap();
    doc["cli"]["tasks"]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            c["path"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s.as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        })
        .filter(|p| !p.is_empty())
        .collect()
}

/// `--version` names the commit of the checkout the binary was built from, so a consumer
/// can compare a host's build with a pinned commit; a build outside a checkout of this
/// source prints the bare version.
#[test]
fn version_names_the_build_commit() {
    let env = TestEnv::new();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let git = |args: &[&str]| {
        let out = common::git_fixture::command(env.home.path(), source)
            .args(args)
            .output()
            .unwrap();
        out.status.success().then(|| {
            String::from_utf8(out.stdout)
                .unwrap()
                .trim_end()
                .to_string()
        })
    };
    let toplevel = git(&["rev-parse", "--show-toplevel"])
        .map(|top| std::path::Path::new(&top).canonicalize().unwrap());
    let built_from_checkout = toplevel.as_deref() == Some(&*source.canonicalize().unwrap());
    let out = env.cmd(source).arg("--version").output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let line = String::from_utf8(out.stdout).unwrap();
    let version = format!("tasks {}", env!("CARGO_PKG_VERSION"));
    if !built_from_checkout {
        assert_eq!(line, format!("{version}\n"));
        return;
    }
    let head = git(&["rev-parse", "HEAD"]).unwrap();
    let sha = line
        .strip_prefix(&format!("{version} ("))
        .and_then(|rest| rest.strip_suffix(")\n"))
        .unwrap_or_else(|| panic!("no build commit in {line:?}"));
    assert!(
        sha.len() >= 7 && head.starts_with(sha),
        "{sha:?} is not a short form of HEAD {head}"
    );
}

struct BuildVersionFixture {
    _scratch: tempfile::TempDir,
    home: std::path::PathBuf,
    cargo_home: std::path::PathBuf,
    target_dir: std::path::PathBuf,
}

impl BuildVersionFixture {
    fn new() -> Self {
        let scratch = tempfile::tempdir().unwrap();
        let home = scratch.path().join("home");
        let cargo_home = scratch.path().join("cargo-home");
        let target_dir = scratch.path().join("target");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&cargo_home).unwrap();
        Self {
            _scratch: scratch,
            home,
            cargo_home,
            target_dir,
        }
    }

    fn write_crate(dir: &std::path::Path) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"tasks\"\nversion = \"0.4.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        std::fs::write(dir.join("build.rs"), include_str!("../../build.rs")).unwrap();
        std::fs::write(
            dir.join("src/main.rs"),
            "fn main() { println!(\"{}\", env!(\"TASKS_VERSION\")); }\n",
        )
        .unwrap();
    }

    fn git(&self, dir: &std::path::Path, args: &[&str]) -> String {
        let out = common::git_fixture::command(&self.home, dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} in {} failed: stdout={} stderr={}",
            dir.display(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }

    fn commit(&self, dir: &std::path::Path, content: &str, message: &str) -> String {
        std::thread::sleep(std::time::Duration::from_millis(25));
        std::fs::write(dir.join("marker.txt"), content).unwrap();
        self.git(dir, &["add", "marker.txt"]);
        self.git(dir, &["commit", "-qm", message]);
        self.git(dir, &["rev-parse", "--short", "HEAD"])
    }

    fn build(
        &self,
        crate_dir: &std::path::Path,
        expect_fresh: bool,
        extra_env: &[(&str, std::ffi::OsString)],
    ) -> String {
        let mut cmd = std::process::Command::new(env!("CARGO"));
        cmd.env_clear()
            .envs(common::isolated_env(&self.home))
            .env("CARGO_HOME", &self.cargo_home)
            .env("CARGO_TARGET_DIR", &self.target_dir)
            .env("CARGO_TERM_COLOR", "never")
            .env("CARGO_BUILD_JOBS", "1")
            .current_dir(crate_dir)
            .args(["build", "--offline", "-v"]);
        if let Some(rustup_home) = std::env::var_os("RUSTUP_HOME").or_else(|| {
            std::env::var_os("HOME")
                .map(|h| std::path::PathBuf::from(h).join(".rustup"))
                .filter(|p| p.is_dir())
                .map(std::ffi::OsString::from)
        }) {
            cmd.env("RUSTUP_HOME", rustup_home);
        }
        if let Some(toolchain) = std::env::var_os("RUSTUP_TOOLCHAIN") {
            cmd.env("RUSTUP_TOOLCHAIN", toolchain);
        }
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        let out = cmd.output().unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "cargo build failed in {}:\nstdout={}\nstderr={stderr}",
            crate_dir.display(),
            String::from_utf8_lossy(&out.stdout),
        );
        if expect_fresh {
            assert!(
                stderr.contains("Fresh tasks v0.4.0")
                    && !stderr.contains("Compiling tasks v0.4.0")
                    && !stderr.contains("Dirty tasks v0.4.0"),
                "expected no-edit build to stay Fresh, got:\n{stderr}"
            );
        } else {
            assert!(
                stderr.contains("Compiling tasks v0.4.0"),
                "expected build to recompile tasks, got:\n{stderr}"
            );
        }
        let bin = self.target_dir.join("debug/tasks");
        let run = std::process::Command::new(&bin)
            .env_clear()
            .envs(common::isolated_env(&self.home))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "running {} failed: {run:?}",
            bin.display()
        );
        String::from_utf8(run.stdout)
            .unwrap()
            .trim_end()
            .to_string()
    }
}

#[test]
fn build_script_tracks_version_across_loose_packed_branch_and_detached_transitions() {
    let fixture = BuildVersionFixture::new();
    let repo = fixture._scratch.path().join("repo");
    BuildVersionFixture::write_crate(&repo);

    fixture.git(&repo, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(&fixture.home, &repo);
    fixture.git(&repo, &["add", "Cargo.toml", "build.rs", "src/main.rs"]);
    let c1 = fixture.commit(&repo, "c1\n", "c1");
    assert!(repo.join(".git/refs/heads/main").is_file());
    assert!(!repo.join(".git/packed-refs").exists());

    // Loose ref: initial build records c1; immediate no-edit repeat stays Fresh.
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c1})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c1})"));

    // Commit on loose branch updates version; repeat stays Fresh.
    let c2 = fixture.commit(&repo, "c2\n", "c2");
    assert_ne!(c1, c2);
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c2})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c2})"));

    // Loose -> packed transition (`git pack-refs --all`): reruns once, then repeat stays Fresh.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["pack-refs", "--all"]);
    assert!(!repo.join(".git/refs/heads/main").exists());
    assert!(repo.join(".git/packed-refs").is_file());
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c2})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c2})"));

    // Packed -> loose transition (commit creates loose ref without modifying packed-refs or HEAD).
    let c3 = fixture.commit(&repo, "c3\n", "c3");
    assert!(repo.join(".git/refs/heads/main").is_file());
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c3})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c3})"));

    // Packed branch updated in packed-refs (branch stays packed, commit changes).
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["checkout", "-q", "-b", "topic", &c1]);
    fixture.git(&repo, &["pack-refs", "--all"]);
    assert!(!repo.join(".git/refs/heads/topic").exists());
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c1})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c1})"));

    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["update-ref", "refs/heads/topic", &c3]);
    fixture.git(&repo, &["pack-refs", "--all"]);
    assert!(!repo.join(".git/refs/heads/topic").exists());
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c3})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c3})"));

    // Nested branch name: loose -> packed (pruning nested dirs) -> commit creates nested loose ref.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(
        &repo,
        &["checkout", "-q", "-f", "-b", "feat/deep/topic", &c2],
    );
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c2})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c2})"));

    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["pack-refs", "--all"]);
    assert!(!repo.join(".git/refs/heads/feat/deep/topic").exists());
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c2})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c2})"));

    let c4 = fixture.commit(&repo, "c4\n", "c4");
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c4})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c4})"));

    // Branch switch back to main.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["checkout", "-q", "main"]);
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c3})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c3})"));

    // Detached HEAD and commit on detached HEAD.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["checkout", "-q", "--detach", &c1]);
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c1})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c1})"));

    let c5 = fixture.commit(&repo, "c5\n", "c5");
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c5})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c5})"));

    // Chained symbolic ref: HEAD -> refs/heads/alias -> refs/heads/main.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(
        &repo,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    fixture.git(&repo, &["symbolic-ref", "HEAD", "refs/heads/alias"]);
    assert_eq!(
        std::fs::read_to_string(repo.join(".git/HEAD"))
            .unwrap()
            .trim(),
        "ref: refs/heads/alias"
    );
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c3})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c3})"));

    // Updating the final target ref updates version.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&repo, &["update-ref", "refs/heads/main", &c2]);
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c2})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c2})"));

    // Repointing the intermediate symbolic ref updates version without touching HEAD or main.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(
        &repo,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/topic"],
    );
    assert_eq!(fixture.build(&repo, false, &[]), format!("0.4.0 ({c3})"));
    assert_eq!(fixture.build(&repo, true, &[]), format!("0.4.0 ({c3})"));
}

#[test]
fn build_script_tracks_version_in_linked_worktree_and_outside_git() {
    let fixture = BuildVersionFixture::new();
    let main_repo = fixture._scratch.path().join("main-repo");
    let wt_dir = fixture._scratch.path().join("linked-wt");
    let foreign = fixture._scratch.path().join("foreign");
    BuildVersionFixture::write_crate(&main_repo);

    fixture.git(&main_repo, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(&fixture.home, &main_repo);
    fixture.git(
        &main_repo,
        &["add", "Cargo.toml", "build.rs", "src/main.rs"],
    );
    let c1 = fixture.commit(&main_repo, "c1\n", "c1");
    fixture.git(
        &main_repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt-branch",
            wt_dir.to_str().unwrap(),
        ],
    );
    common::git_fixture::assert_worktree(&fixture.home, &main_repo, &wt_dir);

    // Prepare a foreign repository to ensure inherited GIT_* selectors cannot hijack build.rs.
    std::fs::create_dir_all(&foreign).unwrap();
    fixture.git(&foreign, &["init", "-q", "-b", "foreign-main"]);
    common::git_fixture::assert_repo(&fixture.home, &foreign);
    let foreign_sha = fixture.commit(&foreign, "foreign\n", "foreign");
    let hostile_env = [
        ("GIT_DIR", foreign.join(".git").into_os_string()),
        ("GIT_COMMON_DIR", foreign.join(".git").into_os_string()),
        ("GIT_WORK_TREE", foreign.clone().into_os_string()),
        (
            "GIT_INDEX_FILE",
            foreign.join(".git/index").into_os_string(),
        ),
    ];

    assert_eq!(
        fixture.build(&wt_dir, false, &hostile_env),
        format!("0.4.0 ({c1})")
    );
    assert_eq!(
        fixture.build(&wt_dir, true, &hostile_env),
        format!("0.4.0 ({c1})")
    );

    // Commit in the linked worktree updates version; repeat stays Fresh.
    let c2 = fixture.commit(&wt_dir, "c2\n", "c2");
    assert_eq!(
        fixture.build(&wt_dir, false, &hostile_env),
        format!("0.4.0 ({c2})")
    );
    assert_eq!(
        fixture.build(&wt_dir, true, &hostile_env),
        format!("0.4.0 ({c2})")
    );

    // Packing refs from main repo transitions the linked worktree to packed mode cleanly.
    std::thread::sleep(std::time::Duration::from_millis(25));
    fixture.git(&main_repo, &["pack-refs", "--all"]);
    assert_eq!(
        fixture.build(&wt_dir, false, &hostile_env),
        format!("0.4.0 ({c2})")
    );
    assert_eq!(
        fixture.build(&wt_dir, true, &hostile_env),
        format!("0.4.0 ({c2})")
    );

    // Committing in the packed linked worktree updates version cleanly.
    let c3 = fixture.commit(&wt_dir, "c3\n", "c3");
    assert_eq!(
        fixture.build(&wt_dir, false, &hostile_env),
        format!("0.4.0 ({c3})")
    );
    assert_eq!(
        fixture.build(&wt_dir, true, &hostile_env),
        format!("0.4.0 ({c3})")
    );
    assert_eq!(
        fixture.git(&foreign, &["rev-parse", "--short", "HEAD"]),
        foreign_sha
    );

    // Outside git (source archive) and nested inside a foreign git checkout emit bare version.
    let archive_fixture = BuildVersionFixture::new();
    let archive_dir = archive_fixture._scratch.path().join("archive");
    BuildVersionFixture::write_crate(&archive_dir);
    assert_eq!(archive_fixture.build(&archive_dir, false, &[]), "0.4.0");
    assert_eq!(archive_fixture.build(&archive_dir, true, &[]), "0.4.0");

    let nested_fixture = BuildVersionFixture::new();
    let outer = nested_fixture._scratch.path().join("outer");
    let nested = outer.join("nested-crate");
    std::fs::create_dir_all(&outer).unwrap();
    nested_fixture.git(&outer, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(&nested_fixture.home, &outer);
    nested_fixture.commit(&outer, "outer\n", "outer");
    BuildVersionFixture::write_crate(&nested);
    assert_eq!(nested_fixture.build(&nested, false, &[]), "0.4.0");
    assert_eq!(nested_fixture.build(&nested, true, &[]), "0.4.0");

    // Reftable backend, when the host git supports it (Git 2.45+).
    let reftable_fixture = BuildVersionFixture::new();
    let rt_repo = reftable_fixture._scratch.path().join("reftable-repo");
    BuildVersionFixture::write_crate(&rt_repo);
    let init = common::git_fixture::command(&reftable_fixture.home, &rt_repo)
        .args(["init", "-q", "--ref-format=reftable", "-b", "main"])
        .output()
        .unwrap();
    if init.status.success() {
        common::git_fixture::assert_repo(&reftable_fixture.home, &rt_repo);
        reftable_fixture.git(&rt_repo, &["add", "Cargo.toml", "build.rs", "src/main.rs"]);
        let rc1 = reftable_fixture.commit(&rt_repo, "r1\n", "r1");
        assert_eq!(
            reftable_fixture.build(&rt_repo, false, &[]),
            format!("0.4.0 ({rc1})")
        );
        assert_eq!(
            reftable_fixture.build(&rt_repo, true, &[]),
            format!("0.4.0 ({rc1})")
        );
        let rc2 = reftable_fixture.commit(&rt_repo, "r2\n", "r2");
        assert_eq!(
            reftable_fixture.build(&rt_repo, false, &[]),
            format!("0.4.0 ({rc2})")
        );
        assert_eq!(
            reftable_fixture.build(&rt_repo, true, &[]),
            format!("0.4.0 ({rc2})")
        );
    }
}

#[test]
fn cli_vocabulary_help_version_usage() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let mut paths = table_commands();
    paths.push(vec![]);
    for path in &paths {
        for flag in ["--help", "-h"] {
            let mut args = path.clone();
            args.push(flag.to_string());
            let out = env.cmd(&dir).args(&args).output().unwrap();
            assert!(
                out.status.success() && !out.stdout.is_empty() && out.stderr.is_empty(),
                "{path:?} {flag}"
            );
        }
        if !path.is_empty() {
            let mut via_help = vec!["help".to_string()];
            via_help.extend(path.iter().cloned());
            let mut direct = path.clone();
            direct.push("--help".into());
            let a = env.cmd(&dir).args(&via_help).output().unwrap();
            let b = env.cmd(&dir).args(&direct).output().unwrap();
            assert_eq!(a.stdout, b.stdout, "help routing for {path:?}");
        }
    }
    for flag in ["--version", "-V"] {
        let out = env.cmd(&dir).args([flag]).output().unwrap();
        assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).starts_with("tasks "));
    }
    for args in [
        vec!["bogus"],
        vec!["list", "--bogus"],
        vec!["show"],
        vec!["help", "bogus"],
    ] {
        let out = env.cmd(&dir).args(&args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            out.stdout.is_empty()
                && !out.stderr.is_empty()
                && String::from_utf8_lossy(&out.stderr).lines().count() <= 2,
            "{args:?}"
        );
    }
}

#[test]
fn cli_vocabulary_enum_baselines_cover_every_enum_row() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // `feedback` files into the registered `tasks` project; here that is a fixture
    let target = env.init("tasks");
    accept_feedback(&target, "The tasks CLI.");
    let id = id_of(env.json(&dir, &["add", "Baseline"]));
    let i = id.as_str();
    // (path, binding) -> a real success; the value that must be replaced is the word after the binding, or the binding itself for a positional
    let route_policy = env.home.path().join("records-route.toml");
    std::fs::write(
        &route_policy,
        format!(
            "version = 1\nhost = {:?}\nauthority_host = 'baseline'\nretired_roots = ['/nonexistent/former-records']\n[projects]\n",
            std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap().trim()
        ),
    )
    .unwrap();
    let route_policy = route_policy.to_str().unwrap().to_string();
    let route_policy = route_policy.as_str();
    type Baseline<'a> = ((Vec<&'a str>, &'a str), Vec<&'a str>);
    let baselines: Vec<Baseline> = vec![
        (
            (vec!["list"], "--min-priority"),
            vec!["list", "--min-priority", "1"],
        ),
        (
            (vec!["list"], "--date-field"),
            vec!["list", "--since", "2000-01-01", "--date-field", "created"],
        ),
        (
            (vec!["ready"], "--min-priority"),
            vec!["ready", "--min-priority", "1"],
        ),
        (
            (vec!["ready"], "--date-field"),
            vec!["ready", "--since", "2000-01-01", "--date-field", "created"],
        ),
        (
            (vec!["search"], "--min-priority"),
            vec!["search", "Baseline", "--min-priority", "1"],
        ),
        (
            (vec!["search"], "--date-field"),
            vec![
                "search",
                "Baseline",
                "--since",
                "2000-01-01",
                "--date-field",
                "created",
            ],
        ),
        (
            (vec!["tree"], "--min-priority"),
            vec!["tree", "--min-priority", "1"],
        ),
        (
            (vec!["tree"], "--priority"),
            vec!["tree", "--priority", "1"],
        ),
        ((vec!["tree"], "--sort"), vec!["tree", "--sort", "focus"]),
        ((vec!["tree"], "--status"), vec!["tree", "--status", "todo"]),
        (
            (vec!["tree"], "--date-field"),
            vec!["tree", "--since", "2000-01-01", "--date-field", "created"],
        ),
        (
            (vec!["records", "route"], "--operation"),
            vec![
                "records",
                "route",
                "--config",
                route_policy,
                "--operation",
                "session",
            ],
        ),
        (
            (vec!["goals"], "--sort"),
            vec!["goals", "--sort", "activity"],
        ),
        (
            (vec!["add"], "--status"),
            vec!["add", "B1", "--status", "idea"],
        ),
        ((vec!["add"], "--size"), vec!["add", "B2", "--size", "s"]),
        (
            (vec!["add"], "--complexity"),
            vec!["add", "B3", "--complexity", "low"],
        ),
        (
            (vec!["add"], "--process"),
            vec!["add", "B4", "--process", "direct"],
        ),
        (
            (vec!["add"], "--priority"),
            vec!["add", "B5", "--priority", "1"],
        ),
        (
            (vec!["edit"], "--status"),
            vec!["edit", i, "--status", "todo"],
        ),
        ((vec!["edit"], "--size"), vec!["edit", i, "--size", "m"]),
        (
            (vec!["edit"], "--complexity"),
            vec!["edit", i, "--complexity", "mid"],
        ),
        (
            (vec!["edit"], "--process"),
            vec!["edit", i, "--process", "planned"],
        ),
        (
            (vec!["edit"], "--priority"),
            vec!["edit", i, "--priority", "2"],
        ),
        (
            (vec!["add"], "--origin"),
            vec!["add", "B6", "--origin", "user"],
        ),
        (
            (vec!["edit"], "--origin"),
            vec!["edit", i, "--origin", "agent"],
        ),
        (
            (vec!["list"], "--origin"),
            vec!["list", "--origin", "agent"],
        ),
        (
            (vec!["ready"], "--origin"),
            vec!["ready", "--origin", "agent"],
        ),
        (
            (vec!["search"], "--origin"),
            vec!["search", "Baseline", "--origin", "agent"],
        ),
        (
            (vec!["feedback"], "--origin"),
            vec![
                "feedback",
                "--project",
                "tasks",
                "the tool works",
                "--category",
                "positive",
                "--origin",
                "user",
            ],
        ),
        ((vec!["list"], "--status"), vec!["list", "--status", "todo"]),
        ((vec!["list"], "--sort"), vec!["list", "--sort", "updated"]),
        (
            (vec!["list"], "--priority"),
            vec!["list", "--priority", "1"],
        ),
        ((vec!["list"], "--size"), vec!["list", "--size", "s"]),
        (
            (vec!["list"], "--complexity"),
            vec!["list", "--complexity", "mid"],
        ),
        (
            (vec!["list"], "--process"),
            vec!["list", "--process", "direct"],
        ),
        (
            (vec!["list"], "--waiting-on"),
            vec!["list", "--parked", "--waiting-on", "user"],
        ),
        (
            (vec!["search"], "--status"),
            vec!["search", "x", "--status", "todo"],
        ),
        (
            (vec!["search"], "--sort"),
            vec!["search", "x", "--sort", "updated"],
        ),
        (
            (vec!["search"], "--priority"),
            vec!["search", "x", "--priority", "1"],
        ),
        (
            (vec!["search"], "--size"),
            vec!["search", "x", "--size", "s"],
        ),
        (
            (vec!["search"], "--complexity"),
            vec!["search", "x", "--complexity", "mid"],
        ),
        (
            (vec!["search"], "--process"),
            vec!["search", "x", "--process", "direct"],
        ),
        (
            (vec!["search"], "--waiting-on"),
            vec!["search", "x", "--parked", "--waiting-on", "user"],
        ),
        ((vec!["tags"], "--status"), vec!["tags", "--status", "todo"]),
        ((vec!["docs"], "--kind"), vec!["docs", "--kind", "plan"]),
        (
            (vec!["projects"], "--sort"),
            vec!["projects", "--sort", "size"],
        ),
        ((vec!["ready"], "--size"), vec!["ready", "--size", "m"]),
        (
            (vec!["ready"], "--priority"),
            vec!["ready", "--priority", "1"],
        ),
        (
            (vec!["ready"], "--complexity"),
            vec!["ready", "--complexity", "mid"],
        ),
        (
            (vec!["ready"], "--process"),
            vec!["ready", "--process", "direct"],
        ),
        (
            (vec!["ready"], "--max-complexity"),
            vec!["ready", "--max-complexity", "low"],
        ),
        (
            (vec!["next"], "--max-complexity"),
            vec!["next", "--max-complexity", "low"],
        ),
        (
            (vec!["lanes"], "--max-complexity"),
            vec!["lanes", "--max-complexity", "low"],
        ),
        (
            (vec!["graph"], "--format"),
            vec!["graph", "--format", "dot"],
        ),
        (
            (vec!["park"], "--waiting-on"),
            vec!["park", i, "step", "--waiting-on", "user"],
        ),
        (
            (vec!["park"], "--reason"),
            vec!["park", i, "step", "--reason", "review"],
        ),
        (
            (vec!["park"], "--complexity"),
            vec![
                "park",
                i,
                "step",
                "--reason",
                "capability",
                "--complexity",
                "high",
            ],
        ),
        (
            (vec!["decision", "open"], "--kind"),
            vec![
                "decision", "open", i, "--kind", "question", "--origin", "workflow", "--text",
                "Which?",
            ],
        ),
        (
            (vec!["park"], "--decision-kind"),
            vec![
                "park",
                i,
                "step",
                "--waiting-on",
                "user",
                "--reason",
                "decision",
                "--decision-kind",
                "question",
                "--decision-origin",
                "workflow",
                "--decision-text",
                "Which?",
            ],
        ),
        (
            (vec!["feedback"], "--category"),
            vec![
                "feedback",
                "--project",
                "tasks",
                "the tool works",
                "--category",
                "positive",
            ],
        ),
    ];
    let table = tasks_surface_enum_rows(); // (path, binding) for every enum option/arg row of `tasks` in tools/cli.toml
    let covered: std::collections::BTreeSet<_> = baselines
        .iter()
        .map(|((p, b), _)| {
            (
                p.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
                b.to_string(),
            )
        })
        .collect();
    assert_eq!(covered, table, "every enum row needs a baseline");
    for ((_, binding), argv) in &baselines {
        let ok = env.cmd(&dir).args(argv).output().unwrap();
        assert!(
            ok.status.success(),
            "baseline {argv:?}: {}",
            String::from_utf8_lossy(&ok.stderr)
        );
        let pos = argv.iter().position(|w| w == binding).unwrap() + 1;
        let mut bad = argv.clone();
        bad[pos] = "__not_in_set__";
        let out = env.cmd(&dir).args(&bad).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{bad:?}");
        assert!(
            err.contains(binding) && err.contains("__not_in_set__"),
            "{bad:?}: {err}"
        );
    }
}

fn tasks_surface_enum_rows() -> std::collections::BTreeSet<(Vec<String>, String)> {
    let doc: toml::Value = toml::from_str(include_str!("../../tools/cli.toml")).unwrap();
    let mut rows = std::collections::BTreeSet::new();
    for cmd in doc["cli"]["tasks"]["commands"].as_array().unwrap() {
        let path: Vec<String> = cmd["path"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect();
        for opt in cmd
            .get("options")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
        {
            if opt["value"].as_str() == Some("enum") {
                let name = match opt.get("shared") {
                    Some(k) => doc["vocabulary"]["options"][k.as_str().unwrap()]["names"][0]
                        .as_str()
                        .unwrap()
                        .to_string(),
                    None => opt["names"][0].as_str().unwrap().to_string(),
                };
                rows.insert((path.clone(), name));
            }
        }
        for arg in cmd
            .get("args")
            .and_then(|a| a.as_array())
            .into_iter()
            .flatten()
        {
            if arg["value"].as_str() == Some("enum") {
                rows.insert((path.clone(), arg["name"].as_str().unwrap().to_string()));
            }
        }
    }
    rows
}

#[test]
fn cli_vocabulary_routing_output() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // global routing: both placements, and the conflict
    for args in [
        vec!["--json", "list"],
        vec!["list", "--json"],
        vec!["--pretty", "list"],
        vec!["list", "--pretty"],
    ] {
        assert!(
            env.cmd(&dir).args(&args).output().unwrap().status.success(),
            "{args:?}"
        );
    }
    assert_eq!(
        env.cmd(&dir)
            .args(["--json", "list", "--pretty"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    // json failure: error object on stderr, nothing on stdout
    let out = env.cmd(&dir).args(["show", "sci-000000"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert!(err["error"]["kind"].is_string() && err["error"]["detail"].is_string());
    // output precedence: default json; TASKS_FORMAT=pretty flips it; --json wins over the variable
    assert!(
        serde_json::from_slice::<serde_json::Value>(
            &env.cmd(&dir).args(["list"]).output().unwrap().stdout
        )
        .is_ok()
    );
    let out = env
        .cmd(&dir)
        .env("TASKS_FORMAT", "pretty")
        .args(["list"])
        .output()
        .unwrap();
    assert!(serde_json::from_slice::<serde_json::Value>(&out.stdout).is_err());
    let out = env
        .cmd(&dir)
        .env("TASKS_FORMAT", "pretty")
        .args(["--json", "list"])
        .output()
        .unwrap();
    assert!(serde_json::from_slice::<serde_json::Value>(&out.stdout).is_ok());
    // color: accepted both sides, refused outside its set, honoured from the variable
    assert!(
        env.cmd(&dir)
            .args(["--color", "never", "--pretty", "list"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert!(
        env.cmd(&dir)
            .args(["--pretty", "list", "--color", "never"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(
        env.cmd(&dir)
            .args(["--color", "sometimes", "list"])
            .output()
            .unwrap()
            .status
            .code(),
        Some(2)
    );
    assert!(
        env.cmd(&dir)
            .env("TASKS_COLOR", "always")
            .args(["--pretty", "list"])
            .output()
            .unwrap()
            .status
            .success()
    );
    // check: clean prints nothing; findings containing an error print a JSON object and exit 1
    write_project_color(&dir, "sci", "#123456");
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert!(out.status.success() && out.stdout.is_empty());
    std::fs::write(
        dir.join("tasks/sci-ffffff.md"),
        "---\nid: sci-ffffff\ntitle: Broken\nstatus: nonsense\n---\n",
    )
    .unwrap();
    let out = env.cmd(&dir).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout)
            .map(|v| v.is_object())
            .unwrap_or(false)
    );
}

#[test]
fn cli_vocabulary_completion() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let complete = |words: &[&str], index: usize| {
        let out = env
            .cmd(&dir)
            .env("TASKS_COMPLETE", "zsh")
            .env("_CLAP_COMPLETE_INDEX", index.to_string())
            .env("_CLAP_IFS", "\n")
            .arg("--")
            .args(words)
            .output()
            .unwrap();
        // clap's zsh callback prints `value:description` (its bash form prints bare values)
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.split(':').next().unwrap_or("").to_string())
            .collect::<Vec<_>>()
    };
    let root = complete(&["tasks", ""], 1);
    for name in ["add", "list", "sample", "prime", "quiet", "help"] {
        assert!(root.contains(&name.to_string()), "{root:?}");
    }
    let list_flags = complete(&["tasks", "list", "--"], 2);
    assert!(list_flags.iter().any(|w| w == "--sort"));
    assert!(!list_flags.iter().any(|w| w == "--activity"));
    assert!(
        !complete(&["tasks", "--"], 1)
            .iter()
            .any(|w| w == "--activity")
    );
    assert!(complete(&["tasks", "graph", "--"], 2).contains(&"--activity".into()));
    let sorts = complete(&["tasks", "list", "--sort", ""], 3);
    for v in ["priority", "updated", "created"] {
        assert!(sorts.contains(&v.to_string()), "{sorts:?}");
    }
    // the script registers the completer when sourced
    let script = env
        .cmd(&dir)
        .env("TASKS_COMPLETE", "zsh")
        .output()
        .unwrap()
        .stdout;
    let path = dir.join("_tasks");
    std::fs::write(&path, &script).unwrap();
    let z = std::process::Command::new("zsh")
        .args([
            "-f",
            "-c",
            &format!(
                "autoload -Uz compinit; compinit -D -u; source {}; print -r -- ${{_comps[tasks]}}",
                path.display()
            ),
        ])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&z.stdout).trim(),
        "_clap_dynamic_completer_tasks"
    );
    let script = env
        .cmd(&dir)
        .env("TASKS_COMPLETE", "bash")
        .output()
        .unwrap()
        .stdout;
    std::fs::write(dir.join("tasks.bash"), &script).unwrap();
    let b = std::process::Command::new("bash")
        .args([
            "-c",
            &format!(
                "source {}; complete -p tasks",
                dir.join("tasks.bash").display()
            ),
        ])
        .output()
        .unwrap();
    assert!(b.status.success(), "{}", String::from_utf8_lossy(&b.stderr));
}
