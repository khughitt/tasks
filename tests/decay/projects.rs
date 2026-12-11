//! Committed git projects with planted records, which a decay run reads: the retained
//! clearance reads committed records, so a record never committed stays exempt
//! (Ruling 5).

use crate::common::{TestEnv, git, git_fixture};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Every planted record is created 2026-09-01 and has no later attention, so it is past
/// every built-in lifetime.
pub const PLANTED: &str = "2026-09-01T00:00:00Z";

/// Plants a record and commits it.
pub fn plant(
    dir: &Path,
    id: &str,
    status: &str,
    tags: &[&str],
    frontmatter: &str,
    notes: &[(&str, &str)],
) {
    crate::common::decayed::plant(dir, id, status, tags, frontmatter, notes);
    git(dir, &["add", "tasks"]);
    git(dir, &["commit", "-qm", &format!("plant {id}")]);
}

/// Plants a stale todo and commits it.
pub fn stale(dir: &Path, id: &str, tags: &[&str], frontmatter: &str) {
    plant(dir, id, "todo", tags, frontmatter, &[]);
}

pub fn workspace() -> (TestEnv, tempfile::TempDir, PathBuf) {
    let ws = tempfile::tempdir().unwrap();
    let root = ws.path().canonicalize().unwrap();
    (TestEnv::new(), ws, root)
}

/// A git repository at `<root>/<prefix>` holding a project with `[git] commit = true`.
pub fn git_project(env: &TestEnv, root: &Path, prefix: &str) -> PathBuf {
    git_project_committing(env, root, prefix, true)
}

/// A git repository at `<root>/<prefix>` holding a project with `[git] commit` set to
/// `commit`.
pub fn git_project_committing(env: &TestEnv, root: &Path, prefix: &str, commit: bool) -> PathBuf {
    let dir = root.join(prefix);
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "-q", "-b", "main"]);
    git_fixture::assert_repo(env.home.path(), &dir);
    std::fs::write(dir.join("README.md"), format!("{prefix}\n")).unwrap();
    git(&dir, &["add", "README.md"]);
    git(&dir, &["commit", "-qm", "seed"]);
    env.json(&dir, &["init", "--prefix", prefix]);
    let cfg = dir.join("tasks/.config.toml");
    let mut doc: toml::Value = toml::from_str(&std::fs::read_to_string(&cfg).unwrap()).unwrap();
    doc.as_table_mut().unwrap().insert(
        "git".into(),
        toml::Value::Table(toml::map::Map::from_iter([(
            "commit".into(),
            toml::Value::Boolean(commit),
        )])),
    );
    std::fs::write(&cfg, toml::to_string(&doc).unwrap()).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "configure git commit"]);
    dir
}

/// The `id` of each row.
pub fn ids(rows: &Value) -> Vec<String> {
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

/// A kept retained item handed to `next_owner`.
pub fn kept(path: &str, next_owner: &str) -> Value {
    json!({
        "version": 1,
        "host": "host-a",
        "kind": "worktree",
        "path": path,
        "state": "kept",
        "verification": "verified",
        "purpose": "Retained worktree fixture",
        "next_owner": next_owner,
        "cleanup_trigger": "After target task completes"
    })
}
