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
