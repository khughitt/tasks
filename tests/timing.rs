//! End-to-end tests for the host-local record-write and staged-check timing log
//! (`$XDG_STATE_HOME/tasks/timing/record-writes.jsonl`).

mod common;
use common::{TestEnv, git_fixture};
use sha2::{Digest, Sha256};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PREFIX: &str = "tm";

struct Fx {
    env: TestEnv,
    _base: tempfile::TempDir,
    records: PathBuf,
    code: PathBuf,
}

fn init_git(home: &Path, dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let run = |args: &[&str]| {
        let out = git_fixture::command(home, dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    run(&["init", "-q", "-b", "main"]);
    git_fixture::assert_repo(home, dir);
    std::fs::write(dir.join("README"), "init\n").unwrap();
    run(&["add", "README"]);
    run(&["commit", "-qm", "init"]);
}

impl Fx {
    fn new(with_staged_hook: bool) -> Self {
        let env = TestEnv::new();
        let base = tempfile::tempdir().unwrap();
        let root = base.path().canonicalize().unwrap();
        let records = root.join("records");
        let code = root.join("code");
        init_git(env.home.path(), &records);
        init_git(env.home.path(), &code);
        let out = env
            .cmd(&code)
            .args(["init", "--prefix", PREFIX, "--records"])
            .arg(&records)
            .output()
            .unwrap();
        assert!(out.status.success(), "init: {out:?}");
        let fx = Self {
            env,
            _base: base,
            records,
            code,
        };
        fx.git(&["add", "-A"]);
        fx.git(&["commit", "-qm", "project"]);
        if with_staged_hook {
            fx.install_staged_hook();
        }
        fx
    }

    fn install_staged_hook(&self) {
        let hooks = self.records.parent().unwrap().join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records-pre-commit"),
            &hook,
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let fake_tasks = self.env.fake_bin().join("tasks");
        let _ = std::fs::remove_file(&fake_tasks);
        std::os::unix::fs::symlink(assert_cmd::cargo::cargo_bin("tasks"), fake_tasks).unwrap();
        self.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    }

    fn install_hook(&self, name: &str, body: &str) {
        let hooks = self.records.parent().unwrap().join(name);
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::write(&hook, body).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        self.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
    }

    fn git(&self, args: &[&str]) -> String {
        let out = git_fixture::command(self.env.home.path(), &self.records)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn timing_dir(&self) -> PathBuf {
        self.env.home.path().join(".local/state/tasks/timing")
    }

    fn timing_log(&self) -> PathBuf {
        self.timing_dir().join("record-writes.jsonl")
    }

    fn read_lines(&self) -> Vec<serde_json::Value> {
        let text = std::fs::read_to_string(self.timing_log()).unwrap_or_default();
        text.lines()
            .map(|line| serde_json::from_str(line).expect("valid jsonl line"))
            .collect()
    }

    fn commit_lock_path(&self) -> PathBuf {
        let common = self.records.join(".git").canonicalize().unwrap();
        let digest = format!(
            "{:x}",
            Sha256::digest(common.as_os_str().as_encoded_bytes())
        );
        let hex = &digest[..16];
        self.env
            .home
            .path()
            .join(format!(".local/state/tasks/claims/.commit-{hex}.lock"))
    }

    fn prefix_lock_path(&self) -> PathBuf {
        self.env
            .home
            .path()
            .join(format!(".local/state/tasks/claims/{PREFIX}.lock"))
    }
}

#[test]
fn record_write_and_staged_check_append_clean_lines_without_private_content() {
    let fx = Fx::new(true);
    let title = "Secret unique title XYZ";
    let note_text = "Super secret note body ABC";

    let added = fx.env.json(&fx.code, &["add", title]);
    let id = added["id"].as_str().unwrap().to_string();
    let head_add = fx.git(&["rev-parse", "HEAD"]).trim().to_string();

    let noted = fx.env.json(&fx.code, &["note", &id, note_text]);
    assert_eq!(noted["warnings"], serde_json::json!([]));
    let head_note = fx.git(&["rev-parse", "HEAD"]).trim().to_string();

    let raw = std::fs::read_to_string(fx.timing_log()).unwrap();
    assert!(!raw.contains(title), "log must not hold task titles: {raw}");
    assert!(
        !raw.contains(note_text),
        "log must not hold note text: {raw}"
    );
    assert!(
        !raw.contains("chore(tasks):"),
        "log must not hold commit messages: {raw}"
    );
    assert!(
        !raw.contains(fx.code.to_str().unwrap()),
        "log must not hold paths outside records root: {raw}"
    );

    let lines = fx.read_lines();
    assert_eq!(
        lines.len(),
        4,
        "expected 2 staged_check + 2 record_write lines: {lines:#?}"
    );

    // 1. First commit's pre-commit hook runs full staged audit (base not yet validated).
    assert_eq!(lines[0]["v"], 1);
    assert_eq!(lines[0]["kind"], "staged_check");
    assert_eq!(lines[0]["prefix"], PREFIX);
    assert_eq!(lines[0]["records_repo"], fx.records.to_str().unwrap());
    assert_eq!(lines[0]["route"], "full");
    assert_eq!(lines[0]["reason"], "unvalidated");
    assert!(lines[0]["wall_ms"].is_u64());
    assert_eq!(lines[0]["tree"].as_str().unwrap().len(), 40);
    assert_eq!(lines[0]["outcome"], "passed");

    // 2. `add` record_write line.
    assert_eq!(lines[1]["v"], 1);
    assert_eq!(lines[1]["kind"], "record_write");
    assert!(lines[1]["at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(lines[1]["verb"], "add");
    assert_eq!(lines[1]["prefix"], PREFIX);
    assert_eq!(lines[1]["records_repo"], fx.records.to_str().unwrap());
    assert!(lines[1]["prefix_lock_wait_ms"].is_u64());
    assert!(lines[1]["commit_lock_wait_ms"].is_u64());
    assert!(lines[1]["hold_ms"].is_u64());
    assert!(lines[1]["staging_ms"].is_u64());
    assert!(lines[1]["commit_ms"].is_u64());
    assert!(lines[1]["cleanup_ms"].is_u64());
    assert_eq!(lines[1]["outcome"], "committed");
    assert_eq!(lines[1]["commit"], head_add);

    // 3. Second commit's pre-commit hook takes the note route.
    assert_eq!(lines[2]["kind"], "staged_check");
    assert_eq!(lines[2]["route"], "note");
    assert!(lines[2].get("reason").is_none());
    assert_eq!(lines[2]["outcome"], "passed");

    // 4. `note` record_write line.
    assert_eq!(lines[3]["kind"], "record_write");
    assert_eq!(lines[3]["verb"], "note");
    assert_eq!(lines[3]["outcome"], "committed");
    assert_eq!(lines[3]["commit"], head_note);
}

#[test]
fn record_write_line_is_written_after_commit_lock_is_released() {
    let fx = Fx::new(false);
    let marker = fx.records.parent().unwrap().join("seen-in-hook");
    let log_path = fx.timing_log();
    fx.install_hook(
        "order-hook",
        &format!(
            "#!/bin/sh\nif [ -f '{}' ]; then grep -c '\"record_write\"' '{}' > '{}' || true; else echo 0 > '{}'; fi\n",
            log_path.display(),
            log_path.display(),
            marker.display(),
            marker.display()
        ),
    );

    fx.env.json(&fx.code, &["add", "Check write order"]);

    let during_hook = std::fs::read_to_string(&marker).unwrap();
    assert_eq!(
        during_hook.trim(),
        "0",
        "record_write line must not be written while the commit lock is held"
    );
    let lines = fx.read_lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0]["kind"], "record_write");
    assert_eq!(lines[0]["verb"], "add");
}

#[test]
fn record_write_logs_deferred_failed_and_nothing_to_commit_outcomes() {
    let fx = Fx::new(false);
    let id = fx.env.json(&fx.code, &["add", "Outcomes task"])["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Deferred: unrelated staged file blocks automatic commit.
    std::fs::write(fx.records.join("stray.txt"), "staged\n").unwrap();
    fx.git(&["add", "stray.txt"]);
    let out = fx.env.json(&fx.code, &["note", &id, "deferred note"]);
    assert!(
        out["warnings"][0]
            .as_str()
            .unwrap()
            .starts_with("commit_deferred:")
    );
    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert_eq!(last["kind"], "record_write");
    assert_eq!(last["verb"], "note");
    assert_eq!(last["outcome"], "deferred");
    assert!(last.get("commit").is_none());
    assert_eq!(last["commit_ms"], 0);

    // Clear unrelated staging and commit explicitly -> committed.
    fx.git(&["reset", "-q", "HEAD", "--", "stray.txt"]);
    std::fs::remove_file(fx.records.join("stray.txt")).unwrap();
    let commit_out = fx.env.json(&fx.code, &["commit"]);
    assert_eq!(commit_out["committed"], 1);
    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert_eq!(last["verb"], "commit");
    assert_eq!(last["outcome"], "committed");
    assert!(last["commit"].is_string());

    // Explicit `tasks commit` with nothing dirty -> nothing_to_commit.
    let empty_out = fx.env.json(&fx.code, &["commit"]);
    assert_eq!(empty_out["committed"], 0);
    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert_eq!(last["verb"], "commit");
    assert_eq!(last["outcome"], "nothing_to_commit");
    assert!(last.get("commit").is_none());

    // Refusing hook -> failed.
    fx.install_hook("fail-hook", "#!/bin/sh\necho refused >&2\nexit 1\n");
    let fail_out = fx.env.json(&fx.code, &["note", &id, "hook will fail"]);
    assert!(
        fail_out["warnings"][0]
            .as_str()
            .unwrap()
            .starts_with("commit_failed:")
    );
    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert_eq!(last["verb"], "note");
    assert_eq!(last["outcome"], "failed");
    assert!(last.get("commit").is_none());
}

#[test]
fn record_write_measures_prefix_and_commit_lock_waits() {
    let fx = Fx::new(false);
    let id = fx.env.json(&fx.code, &["add", "Wait timing task"])["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Contend on the prefix lock.
    let prefix_lock = fx.prefix_lock_path();
    std::fs::create_dir_all(prefix_lock.parent().unwrap()).unwrap();
    let held = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&prefix_lock)
        .unwrap();
    held.lock().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        drop(held);
    });
    fx.env.json(&fx.code, &["note", &id, "waited on prefix"]);
    releaser.join().unwrap();

    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert!(
        last["prefix_lock_wait_ms"].as_u64().unwrap() >= 40,
        "expected >=40ms prefix wait, got {last}"
    );

    // 2. Contend on the commit lock.
    let commit_lock = fx.commit_lock_path();
    let held = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&commit_lock)
        .unwrap();
    held.lock().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        drop(held);
    });
    fx.env.json(&fx.code, &["note", &id, "waited on commit"]);
    releaser.join().unwrap();

    let lines = fx.read_lines();
    let last = lines.last().unwrap();
    assert!(
        last["commit_lock_wait_ms"].as_u64().unwrap() >= 40,
        "expected >=40ms commit wait, got {last}"
    );
}

#[test]
fn staged_check_records_full_audit_reasons() {
    let fx = Fx::new(true);
    let id = fx.env.json(&fx.code, &["add", "First task"])["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Add a second task -> not_one_record (it creates a new record, status 'A').
    fx.env.json(&fx.code, &["add", "Second task"]);
    // Append a structured note -> structured.
    fx.env
        .json(&fx.code, &["note", &id, "archived-notes: 2026-12.md"]);
    // Plain note afterwards -> note route.
    fx.env.json(&fx.code, &["note", &id, "ordinary note"]);

    // Malformed staged task -> guard_error and outcome failed.
    let bad_file = fx
        .records
        .join(PREFIX)
        .join("tasks")
        .join(format!("{id}.md"));
    std::fs::write(&bad_file, "not valid frontmatter\n").unwrap();
    fx.git(&["add", "-A"]);
    let out = fx
        .env
        .cmd(&fx.records.join(PREFIX))
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    let staged: Vec<_> = fx
        .read_lines()
        .into_iter()
        .filter(|l| l["kind"] == "staged_check")
        .collect();
    assert_eq!(staged.len(), 5, "{staged:#?}");
    assert_eq!(staged[0]["route"], "full");
    assert_eq!(staged[0]["reason"], "unvalidated");
    assert_eq!(staged[1]["route"], "full");
    assert_eq!(staged[1]["reason"], "not_one_record");
    assert_eq!(staged[2]["route"], "full");
    assert_eq!(staged[2]["reason"], "structured");
    assert_eq!(staged[3]["route"], "note");
    assert!(staged[3].get("reason").is_none());
    assert_eq!(staged[4]["route"], "full");
    assert_eq!(staged[4]["reason"], "guard_error");
    assert_eq!(staged[4]["outcome"], "failed");
}

#[test]
fn unwritable_log_directory_leaves_exit_status_json_and_stderr_unchanged() {
    let fx = Fx::new(true);
    let id = fx.env.json(&fx.code, &["add", "Unwritable log test"])["id"]
        .as_str()
        .unwrap()
        .to_string();

    // 1. Read-only timing directory (0o555) with no existing log file.
    let timing_dir = fx.timing_dir();
    let _ = std::fs::remove_dir_all(&timing_dir);
    std::fs::create_dir_all(&timing_dir).unwrap();
    std::fs::set_permissions(&timing_dir, std::fs::Permissions::from_mode(0o555)).unwrap();

    let out = fx
        .env
        .cmd(&fx.code)
        .args(["note", &id, "note with readonly timing dir"])
        .output()
        .unwrap();
    std::fs::set_permissions(&timing_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json, serde_json::json!({"id": id, "warnings": []}));
    assert!(!fx.timing_log().exists());

    // 2. Regular file blocking the timing directory path.
    std::fs::remove_dir_all(&timing_dir).unwrap();
    std::fs::write(&timing_dir, "blocked").unwrap();
    let out = fx
        .env
        .cmd(&fx.code)
        .args(["note", &id, "note with blocked timing dir"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.stderr.is_empty(),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json, serde_json::json!({"id": id, "warnings": []}));
    assert_eq!(std::fs::read_to_string(&timing_dir).unwrap(), "blocked");
}
