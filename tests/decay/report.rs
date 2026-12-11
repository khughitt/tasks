//! `tasks decay` without `--apply`: the report's shape, its scope and lifetimes, the
//! retained exemption read from git, and that a dry run writes nothing (§7 of the task
//! lifetimes design).

use crate::common::{TestEnv, git, git_fixture};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Every planted record is created 2026-09-01 and has no later attention, so it is past
/// every built-in lifetime.
const PLANTED: &str = "2026-09-01T00:00:00Z";

/// Plants a record and commits it: the retained clearance reads committed records, and
/// one never committed stays exempt (Ruling 5).
fn plant(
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

fn stale(dir: &Path, id: &str, tags: &[&str], frontmatter: &str) {
    plant(dir, id, "todo", tags, frontmatter, &[]);
}

fn workspace() -> (TestEnv, tempfile::TempDir, PathBuf) {
    let ws = tempfile::tempdir().unwrap();
    let root = ws.path().canonicalize().unwrap();
    (TestEnv::new(), ws, root)
}

fn decay(env: &TestEnv, dir: &Path, args: &[&str]) -> Value {
    let mut all = vec!["decay"];
    all.extend_from_slice(args);
    env.json(dir, &all)
}

fn ids(rows: &Value) -> Vec<String> {
    rows.as_array()
        .unwrap_or_else(|| panic!("not an array: {rows}"))
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

fn keys(value: &Value) -> Vec<&str> {
    value
        .as_object()
        .unwrap_or_else(|| panic!("not an object: {value}"))
        .keys()
        .map(String::as_str)
        .collect()
}

#[test]
fn decay_reports_the_set_holds_exemptions_projects_and_trend() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    stale(&aa, "aa-000002", &["keep"], "");
    stale(&aa, "aa-000003", &[], "");
    plant(
        &aa,
        "aa-000004",
        "shelved",
        &[],
        "wake_on: [aa-000003]\n",
        &[],
    );
    env.json(&aa, &["add", "Fresh work", "--tldr", "Recently filed"]);

    let report = decay(&env, &aa, &[]);
    let mut top = keys(&report);
    top.sort();
    assert_eq!(
        top,
        [
            "applied",
            "exempt",
            "held",
            "lifetimes",
            "now",
            "projects",
            "skipped",
            "tasks",
            "trend",
            "unreachable",
            "warnings"
        ]
    );
    assert_eq!(report["applied"], false);
    assert!(report["now"].as_str().unwrap().ends_with('Z'), "{report}");
    assert_eq!(
        report["lifetimes"],
        json!({"feedback": "14d", "default": "30d", "user": "45d"})
    );

    let tasks = report["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1, "{report}");
    let row = &tasks[0];
    let mut fields = keys(row);
    fields.sort();
    assert_eq!(
        fields,
        [
            "age_days",
            "class",
            "id",
            "last_attention",
            "lifetime_days",
            "status",
            "title"
        ]
    );
    assert_eq!(row["id"], "aa-000001");
    assert_eq!(row["title"], "Planted aa-000001");
    assert_eq!(row["status"], "todo");
    assert_eq!(row["class"], "default");
    assert_eq!(row["last_attention"], PLANTED);
    assert!(row["age_days"].as_i64().unwrap() > 30, "{row}");
    assert_eq!(row["lifetime_days"], 30);

    assert_eq!(
        report["held"],
        json!([{"id": "aa-000003", "by": "wake", "holder": "aa-000004"}])
    );
    assert_eq!(
        report["exempt"],
        json!([{"id": "aa-000002", "reason": "keep"}])
    );
    assert_eq!(report["skipped"], json!([]));
    assert_eq!(
        report["projects"],
        json!([{"prefix": "aa", "open": 5, "decays": 1, "enabled": true}])
    );
    assert_eq!(report["unreachable"], json!([]));
    let trend = report["trend"].as_array().unwrap();
    assert_eq!(trend.len(), 8);
    for week in trend {
        let mut fields = keys(week);
        fields.sort();
        assert_eq!(
            fields,
            ["closed", "created", "decayed", "open", "revived", "week"]
        );
    }
    assert_eq!(trend[7]["open"], 5, "{report}");
    assert_eq!(report["warnings"], json!([]));

    let pretty = env.pretty(&aa, &["decay"]);
    assert!(pretty.contains("aa-000001"), "{pretty}");
    assert!(pretty.contains("held by wake aa-000004"), "{pretty}");
    assert!(pretty.contains("exempt: keep"), "{pretty}");
}

#[test]
fn a_lifetime_override_changes_the_set() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "origin: user\n");
    assert_eq!(ids(&decay(&env, &aa, &[])["tasks"]), ["aa-000001"]);
    let longer = decay(&env, &aa, &["--lifetime", "user=1000d"]);
    assert_eq!(longer["tasks"], json!([]), "{longer}");
    assert_eq!(longer["lifetimes"]["user"], "1000d");
    let error = env.fail(&aa, &["decay", "--lifetime", "people=3d"]);
    assert_eq!(error, "validation");
}

#[test]
fn decay_reads_the_scope_it_is_given() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    stale(&aa, "aa-000001", &[], "");
    stale(&bb, "bb-000001", &[], "");
    env.json(&aa, &["group", "set", "g", "bb"]);
    let prefixes = |report: &Value| -> Vec<String> {
        report["projects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["prefix"].as_str().unwrap().to_string())
            .collect()
    };

    let local = decay(&env, &aa, &[]);
    assert_eq!(ids(&local["tasks"]), ["aa-000001"], "{local}");
    assert_eq!(prefixes(&local), ["aa"]);
    let project = decay(&env, &aa, &["--project", "bb"]);
    assert_eq!(ids(&project["tasks"]), ["bb-000001"]);
    let group = decay(&env, &aa, &["--group", "g"]);
    assert_eq!(ids(&group["tasks"]), ["bb-000001"]);
    assert_eq!(prefixes(&group), ["bb"]);
    let all = decay(&env, &aa, &["--all-projects"]);
    assert_eq!(ids(&all["tasks"]), ["aa-000001", "bb-000001"]);
    assert_eq!(prefixes(&all), ["aa", "bb"]);
}

#[test]
fn a_dependent_in_another_project_holds_a_scoped_run() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let bb = git_project(&env, &root, "bb");
    stale(&aa, "aa-000001", &[], "");
    stale(&bb, "bb-000001", &[], "depends: [aa-000001]\n");
    let local = decay(&env, &aa, &[]);
    assert_eq!(local["tasks"], json!([]), "{local}");
    assert_eq!(
        local["held"],
        json!([{"id": "aa-000001", "by": "dependent", "holder": "bb-000001"}])
    );
}

#[test]
fn an_unreachable_registered_project_is_listed_with_a_warning() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    let gone = git_project(&env, &root, "gone");
    stale(&aa, "aa-000001", &[], "");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    let report = decay(&env, &aa, &[]);
    assert_eq!(report["unreachable"], json!(["gone"]), "{report}");
    assert!(
        report["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("this set may be wrong")),
        "{report}"
    );
    // The custody walk cannot read the unreachable project, so nothing is cleared.
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        report["exempt"],
        json!([{"id": "aa-000001", "reason": "retained"}])
    );
}

#[test]
fn decay_exits_zero_when_nothing_would_decay() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    env.json(&aa, &["add", "Fresh work", "--tldr", "Recently filed"]);
    let out = env.cmd(&aa).args(["decay"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["tasks"], json!([]));
    assert!(env.pretty(&aa, &["decay"]).contains("nothing to decay"));
}

/// Every file under `root`, by path, with its bytes.
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn decay_dry_run_changes_no_file_under_the_home() {
    let (env, _ws, root) = workspace();
    let aa = git_project(&env, &root, "aa");
    stale(&aa, "aa-000001", &[], "");
    // A linked park whose task is now done: a read that repairs the claim store removes it.
    let parked = crate::common::id_of(env.json(&aa, &["add", "Parked work", "--tldr", "Parked"]));
    env.json(&aa, &["start", &parked]);
    env.json(
        &aa,
        &[
            "park",
            &parked,
            "choose a direction",
            "--waiting-on",
            "user",
            "--reason",
            "decision",
            "--decision-kind",
            "question",
            "--decision-origin",
            "workflow",
            "--decision-text",
            "Which direction?",
        ],
    );
    let path = aa.join(format!("tasks/{parked}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let now = crate::common::decayed::DECAYED_AT;
    std::fs::write(
        &path,
        text.replacen(
            "status: doing\n",
            &format!("status: done\ncompleted: {now}\nclosed: {now}\n"),
            1,
        ),
    )
    .unwrap();
    git(&aa, &["add", "tasks"]);
    git(&aa, &["commit", "-qm", "finish the parked task"]);

    let before = files(env.home.path());
    let report = decay(&env, &aa, &["--all-projects"]);
    assert_eq!(ids(&report["tasks"]), ["aa-000001"], "{report}");
    let after = files(env.home.path());
    assert_eq!(
        before.keys().collect::<Vec<_>>(),
        after.keys().collect::<Vec<_>>()
    );
    for (path, bytes) in &before {
        assert!(after[path] == *bytes, "{} changed", path.display());
    }
}

/// A project in its own git repository with `[git] commit = true`, its records
/// committed, as the retained tests build them.
fn git_project(env: &TestEnv, root: &Path, prefix: &str) -> PathBuf {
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
            toml::Value::Boolean(true),
        )])),
    );
    std::fs::write(&cfg, toml::to_string(&doc).unwrap()).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "-qm", "enable git commit"]);
    dir
}

fn kept(path: &str, next_owner: &str) -> Value {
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

fn warns_about(report: &Value, id: &str) -> bool {
    report["warnings"].as_array().unwrap().iter().any(|w| {
        let w = w.as_str().unwrap();
        w.starts_with(&format!("{id} is exempt as retained"))
    })
}

#[test]
fn a_task_holding_its_own_kept_item_is_exempt_and_one_with_nothing_retained_decays() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    let retained = format!("retained: {}", kept(".worktrees/own", "task:sci-000002"));
    plant(&sci, "sci-000002", "todo", &[], "", &[(PLANTED, &retained)]);

    let report = decay(&env, &sci, &[]);
    assert_eq!(ids(&report["tasks"]), ["sci-000001"], "{report}");
    assert_eq!(
        report["exempt"],
        json!([{"id": "sci-000002", "reason": "retained"}])
    );
    assert!(warns_about(&report, "sci-000002"), "{report}");
}

#[test]
fn dry_run_exempts_a_task_with_a_handoff_staged_only_in_the_index() {
    let (env, _ws, root) = workspace();
    let sci = git_project(&env, &root, "sci");
    stale(&sci, "sci-000001", &[], "");
    let holder = crate::common::id_of(env.json(&sci, &["add", "Holder", "--tldr", "Holds"]));

    // Another record's handoff naming sci-000001 exists in the index alone.
    let holder = sci.join(format!("tasks/{holder}.md"));
    let clean = std::fs::read_to_string(&holder).unwrap();
    let staged = format!(
        "{clean}- 2026-11-18T00:00:01Z (fixture): retained: {}\n",
        kept(".worktrees/staged-only", "task:sci-000001")
    );
    std::fs::write(&holder, &staged).unwrap();
    git(&sci, &["add", "tasks"]);
    std::fs::write(&holder, &clean).unwrap();

    let report = decay(&env, &sci, &[]);
    assert_eq!(report["tasks"], json!([]), "{report}");
    assert_eq!(
        report["exempt"],
        json!([{"id": "sci-000001", "reason": "retained"}])
    );
    assert!(warns_about(&report, "sci-000001"), "{report}");
}
