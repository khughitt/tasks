//! End-to-end CLI tests against the built `tasks` binary in isolated temp repos.

#[path = "../common/mod.rs"]
mod common;

mod add;
mod check;
mod claims;
mod cli_env;
mod completion;
mod edit;
mod feedback;
mod identity;
mod lanes;
mod list;
mod needs;
mod park;
mod pretty;
mod prime;
mod projects;
mod query;
mod release;
mod sample;
mod schedule;
mod search;
mod shelf;
mod show;
mod surface;
mod tags;
mod worktrees;

use common::{TestEnv, git};

#[test]
fn common_git_fixtures_ignore_hostile_environment() {
    if common::git_fixture::hostile_parent("common_git_fixtures_ignore_hostile_environment") {
        return;
    }
    let env = TestEnv::new();
    let root = tempfile::tempdir().unwrap();
    let main = root.path().join("main");
    std::fs::create_dir(&main).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    common::git_fixture::assert_repo(env.home.path(), &main);
    std::fs::write(main.join("README"), "main\n").unwrap();
    git(&main, &["add", "README"]);
    git(&main, &["commit", "-qm", "seed"]);

    let side = root.path().join("side");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    common::git_fixture::assert_worktree(env.home.path(), &main, &side);
    std::fs::write(side.join("README"), "side\n").unwrap();
    git(&side, &["add", "README"]);
    git(&side, &["commit", "-qm", "side"]);
    let read = |dir: &std::path::Path, args: &[&str]| {
        let out = common::git_fixture::command(env.home.path(), dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        out.stdout
    };
    assert_eq!(read(&main, &["show", "HEAD:README"]), b"main\n");
    assert_eq!(read(&side, &["show", "HEAD:README"]), b"side\n");
    worktrees::start_warns_when_a_repo_with_several_worktrees_leaves_the_claim_uncommitted();
    worktrees::start_reports_a_git_worktree_inspection_failure_as_a_warning();
    prime::prime_warns_about_uncommitted_task_files_only_in_a_git_checkout();
}
