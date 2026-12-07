//! Exercises the disposable cutover inventory and both rollback routes.

mod common;

use std::path::Path;
use std::process::Command;

#[test]
fn validates_source_pairings_and_restores_both_routes_after_rollback() {
    let home = tempfile::tempdir().unwrap();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records-cutover/scenarios.py");
    let output = Command::new("python3")
        .env_clear()
        .envs(common::isolated_env(home.path()))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .arg(script)
        .arg(assert_cmd::cargo::cargo_bin("tasks"))
        .arg("2")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let reports: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reports[0]["projects"], 2);
    assert_eq!(reports[0]["post_write"], false);
    assert_eq!(reports[1]["post_write"], true);
    assert_eq!(reports[1]["verdict"], "verified");
}

#[test]
fn timed_fixture_uses_distinct_sessions_for_simultaneous_operations() {
    let home = tempfile::tempdir().unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records-cutover");
    let output = Command::new("python3")
        .env_clear()
        .envs(common::isolated_env(home.path()))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONPATH", fixtures)
        .args([
            "-c",
            r#"
from collections import Counter
from pathlib import Path
from workload import event_schedule
class Fixture:
    code = Path(".")
    def tasks(self, *_):
        return {"id": "p00-000000"}
jobs = event_schedule(Fixture(), False)
assert len({(job[1], job[-1]) for job in jobs}) == len(jobs)
assert Counter(job[0] for job in jobs) == {
    "note": 135, "add": 45, "edit": 45, "commit": 2, "test": 2, "backup": 1, "draft": 1,
}
assert [(job[1] // 2, job[-1]) for job in jobs if job[0] == "commit"] == [(0, 300), (1, 660)]
"#,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}
