//! Host-local JSONL timing log for record writes and staged checks
//! (`docs/project-operations.md`).
//!
//! Lives under `$XDG_STATE_HOME/tasks/timing/record-writes.jsonl` (beside `claims/` and
//! `staged-checks/`). Every record-write entry is appended only after the repository's
//! commit lock is released, so logging adds nothing to the lock hold. Failures are
//! swallowed silently: logging never fails, delays, or warns on a command and never
//! enters JSON output. Only verbs, IDs, the records repository root, timestamps, and
//! durations are recorded — never note text, titles, commit messages, or paths outside
//! the records root.

use serde::Serialize;
use std::cell::Cell;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) const SUBDIR: &str = "timing";
pub(crate) const FILENAME: &str = "record-writes.jsonl";
const ROTATE_LOCK: &str = ".rotate.lock";
const SCHEMA_VERSION: u32 = 1;
/// Maximum bytes before an active log file rotates to `.1.jsonl`.
const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Number of rotated generations kept (`record-writes.1.jsonl`, `.2.jsonl`).
const MAX_ROTATED: usize = 2;

thread_local! {
    static PREFIX_WAIT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Resets the current command's accumulated prefix-lock wait.
pub(crate) fn begin_command() {
    PREFIX_WAIT.with(|cell| cell.set(Duration::ZERO));
}

/// Adds one prefix-lock wait to the current command's accumulator.
pub(crate) fn record_prefix_wait(wait: Duration) {
    if !wait.is_zero() {
        PREFIX_WAIT.with(|cell| cell.set(cell.get().saturating_add(wait)));
    }
}

/// Drains and returns the prefix-lock wait accumulated since the last drain.
pub(crate) fn take_prefix_wait() -> Duration {
    PREFIX_WAIT.with(|cell| cell.replace(Duration::ZERO))
}

pub(crate) fn duration_ms(d: Duration) -> u64 {
    d.as_millis().min(u64::MAX as u128) as u64
}

/// RFC 3339 UTC timestamp with millisecond precision (`YYYY-MM-DDTHH:MM:SS.mmmZ`).
fn now_utc_ms() -> String {
    let t = ::time::OffsetDateTime::now_utc();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.millisecond(),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum WriteOutcome {
    Committed,
    Deferred,
    Failed,
    NothingToCommit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StagedRoute {
    Note,
    Full,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StagedOutcome {
    Passed,
    Failed,
    Error,
}

#[derive(Serialize)]
struct RecordWriteLine<'a> {
    v: u32,
    kind: &'static str,
    at: String,
    verb: &'a str,
    prefix: &'a str,
    records_repo: &'a str,
    prefix_lock_wait_ms: u64,
    commit_lock_wait_ms: u64,
    hold_ms: u64,
    staging_ms: u64,
    commit_ms: u64,
    cleanup_ms: u64,
    outcome: WriteOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<&'a str>,
}

#[derive(Serialize)]
struct StagedCheckLine<'a> {
    v: u32,
    kind: &'static str,
    at: String,
    prefix: &'a str,
    records_repo: &'a str,
    route: StagedRoute,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    wall_ms: u64,
    tree: &'a str,
    outcome: StagedOutcome,
}

/// A measured record-write event waiting to be written after its commit lock drops.
#[derive(Debug)]
pub(crate) struct PendingRecordWrite {
    pub(crate) state: PathBuf,
    pub(crate) verb: String,
    pub(crate) prefix: String,
    pub(crate) records_repo: String,
    pub(crate) prefix_lock_wait: Duration,
    pub(crate) commit_lock_wait: Duration,
    pub(crate) hold: Duration,
    pub(crate) staging: Duration,
    pub(crate) commit_phase: Duration,
    pub(crate) cleanup: Duration,
    pub(crate) outcome: WriteOutcome,
    pub(crate) commit: Option<String>,
}

impl PendingRecordWrite {
    /// Serializes and appends this entry to the host-local log. Call only after
    /// releasing the repository commit lock.
    pub(crate) fn write(self) {
        let line = RecordWriteLine {
            v: SCHEMA_VERSION,
            kind: "record_write",
            at: now_utc_ms(),
            verb: &self.verb,
            prefix: &self.prefix,
            records_repo: &self.records_repo,
            prefix_lock_wait_ms: duration_ms(self.prefix_lock_wait),
            commit_lock_wait_ms: duration_ms(self.commit_lock_wait),
            hold_ms: duration_ms(self.hold),
            staging_ms: duration_ms(self.staging),
            commit_ms: duration_ms(self.commit_phase),
            cleanup_ms: duration_ms(self.cleanup),
            outcome: self.outcome,
            commit: self.commit.as_deref(),
        };
        append_json(&self.state.join("tasks").join(SUBDIR), &line);
    }
}

/// Appends one `staged_check` line to the host-local timing log. Best-effort and
/// non-blocking; failures are silently ignored.
pub(crate) fn log_staged_check(
    prefix: &str,
    records_repo: &str,
    route: StagedRoute,
    reason: Option<&'static str>,
    wall: Duration,
    tree: &str,
    outcome: StagedOutcome,
) {
    let Some(state) = state_home() else {
        return;
    };
    let line = StagedCheckLine {
        v: SCHEMA_VERSION,
        kind: "staged_check",
        at: now_utc_ms(),
        prefix,
        records_repo,
        route,
        reason,
        wall_ms: duration_ms(wall),
        tree,
        outcome,
    };
    append_json(&state.join("tasks").join(SUBDIR), &line);
}

fn state_home() -> Option<PathBuf> {
    if let Some(state) = std::env::var_os("XDG_STATE_HOME") {
        return Some(PathBuf::from(state));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
}

fn append_json<T: Serialize>(dir: &Path, record: &T) {
    let Ok(mut buf) = serde_json::to_vec(record) else {
        return;
    };
    buf.push(b'\n');
    append_line_in(dir, &buf, MAX_BYTES, MAX_ROTATED);
}

fn open_append(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // O_NONBLOCK avoids blocking on a FIFO; O_NOFOLLOW avoids following a symlink;
        // O_CLOEXEC keeps the descriptor out of child processes.
        opts.custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    opts.open(path)
}

fn open_rotate_lock(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }
    opts.open(path)
}

fn rotated_path(dir: &Path, generation: usize) -> PathBuf {
    dir.join(format!("record-writes.{generation}.jsonl"))
}

fn try_rotate(
    dir: &Path,
    active: &Path,
    incoming_len: u64,
    max_bytes: u64,
    max_rotated: usize,
) -> bool {
    let Ok(lock_file) = open_rotate_lock(&dir.join(ROTATE_LOCK)) else {
        return false;
    };
    if lock_file.try_lock().is_err() {
        return false;
    }
    let needs_rotate = std::fs::symlink_metadata(active).is_ok_and(|meta| {
        meta.is_file() && meta.len() > 0 && meta.len().saturating_add(incoming_len) > max_bytes
    });
    if !needs_rotate {
        return false;
    }
    if max_rotated == 0 {
        let _ = std::fs::remove_file(active);
    } else {
        for generation in (1..max_rotated).rev() {
            let from = rotated_path(dir, generation);
            let to = rotated_path(dir, generation + 1);
            let _ = std::fs::rename(from, to);
        }
        let _ = std::fs::rename(active, rotated_path(dir, 1));
    }
    true
}

fn append_line_in(dir: &Path, line: &[u8], max_bytes: u64, max_rotated: usize) {
    let path = dir.join(FILENAME);
    let mut file = match open_append(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if std::fs::create_dir_all(dir).is_err() {
                return;
            }
            match open_append(&path) {
                Ok(file) => file,
                Err(_) => return,
            }
        }
        Err(_) => return,
    };
    let Ok(meta) = file.metadata() else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    let incoming = line.len() as u64;
    if meta.len() > 0
        && meta.len().saturating_add(incoming) > max_bytes
        && try_rotate(dir, &path, incoming, max_bytes, max_rotated)
    {
        match open_append(&path) {
            Ok(fresh) if fresh.metadata().is_ok_and(|m| m.is_file()) => file = fresh,
            _ => return,
        }
    }
    let _ = file.write_all(line);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_write_and_staged_check_serialize_clean_jsonl() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path();
        PendingRecordWrite {
            state: state.to_path_buf(),
            verb: "note".into(),
            prefix: "tasks".into(),
            records_repo: "/records".into(),
            prefix_lock_wait: Duration::from_millis(12),
            commit_lock_wait: Duration::from_millis(340),
            hold: Duration::from_millis(500),
            staging: Duration::from_millis(40),
            commit_phase: Duration::from_millis(440),
            cleanup: Duration::from_millis(15),
            outcome: WriteOutcome::Committed,
            commit: Some("0123456789abcdef0123456789abcdef01234567".into()),
        }
        .write();

        let timing_dir = state.join("tasks").join(SUBDIR);
        let staged_note = StagedCheckLine {
            v: SCHEMA_VERSION,
            kind: "staged_check",
            at: now_utc_ms(),
            prefix: "tasks",
            records_repo: "/records",
            route: StagedRoute::Note,
            reason: None,
            wall_ms: 85,
            tree: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            outcome: StagedOutcome::Passed,
        };
        append_json(&timing_dir, &staged_note);

        let staged_full = StagedCheckLine {
            v: SCHEMA_VERSION,
            kind: "staged_check",
            at: now_utc_ms(),
            prefix: "tasks",
            records_repo: "/records",
            route: StagedRoute::Full,
            reason: Some("not_one_record"),
            wall_ms: 612,
            tree: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            outcome: StagedOutcome::Failed,
        };
        append_json(&timing_dir, &staged_full);

        let text = std::fs::read_to_string(timing_dir.join(FILENAME)).unwrap();
        let lines: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 3);

        assert_eq!(lines[0]["v"], 1);
        assert_eq!(lines[0]["kind"], "record_write");
        assert!(lines[0]["at"].as_str().unwrap().ends_with('Z'));
        assert_eq!(lines[0]["verb"], "note");
        assert_eq!(lines[0]["prefix"], "tasks");
        assert_eq!(lines[0]["records_repo"], "/records");
        assert_eq!(lines[0]["prefix_lock_wait_ms"], 12);
        assert_eq!(lines[0]["commit_lock_wait_ms"], 340);
        assert_eq!(lines[0]["hold_ms"], 500);
        assert_eq!(lines[0]["staging_ms"], 40);
        assert_eq!(lines[0]["commit_ms"], 440);
        assert_eq!(lines[0]["cleanup_ms"], 15);
        assert_eq!(lines[0]["outcome"], "committed");
        assert_eq!(
            lines[0]["commit"],
            "0123456789abcdef0123456789abcdef01234567"
        );

        assert_eq!(lines[1]["kind"], "staged_check");
        assert_eq!(lines[1]["route"], "note");
        assert!(lines[1].get("reason").is_none());
        assert_eq!(lines[1]["wall_ms"], 85);
        assert_eq!(lines[1]["tree"], "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(lines[1]["outcome"], "passed");

        assert_eq!(lines[2]["kind"], "staged_check");
        assert_eq!(lines[2]["route"], "full");
        assert_eq!(lines[2]["reason"], "not_one_record");
        assert_eq!(lines[2]["wall_ms"], 612);
        assert_eq!(lines[2]["outcome"], "failed");
    }

    #[test]
    fn rotation_bounds_active_and_backup_files() {
        let dir = tempfile::tempdir().unwrap();
        let max_bytes = 120;
        for i in 0..25u32 {
            let line = format!("{{\"seq\":{i},\"pad\":\"0123456789abcdef0123456789\"}}\n");
            append_line_in(dir.path(), line.as_bytes(), max_bytes, 2);
        }
        let active = dir.path().join(FILENAME);
        let rot1 = rotated_path(dir.path(), 1);
        let rot2 = rotated_path(dir.path(), 2);
        let rot3 = rotated_path(dir.path(), 3);
        assert!(active.is_file());
        assert!(rot1.is_file());
        assert!(rot2.is_file());
        assert!(!rot3.exists(), "generations past MAX_ROTATED are pruned");

        for file in [&active, &rot1, &rot2] {
            let content = std::fs::read_to_string(file).unwrap();
            assert!(
                content.len() as u64 <= max_bytes,
                "{} exceeded {max_bytes} bytes: {}",
                file.display(),
                content.len()
            );
            assert!(!content.is_empty());
            for line in content.lines() {
                let parsed: serde_json::Value = serde_json::from_str(line).unwrap();
                assert!(parsed["seq"].is_u64());
            }
        }
    }

    #[test]
    fn unwritable_or_hostile_targets_fail_silently_without_blocking() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();

        // 1. A regular file where the timing directory should be.
        let blocked_dir = dir.path().join("blocked");
        std::fs::write(&blocked_dir, "not a dir").unwrap();
        append_line_in(&blocked_dir, b"{\"ok\":true}\n", MAX_BYTES, MAX_ROTATED);
        assert_eq!(std::fs::read_to_string(&blocked_dir).unwrap(), "not a dir");

        // 2. Read-only timing directory.
        let ro_dir = dir.path().join("readonly");
        std::fs::create_dir(&ro_dir).unwrap();
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        append_line_in(&ro_dir, b"{\"ok\":true}\n", MAX_BYTES, MAX_ROTATED);
        assert!(!ro_dir.join(FILENAME).exists());
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        // 3. Symlink at the log path is not followed.
        let sym_dir = dir.path().join("symlink");
        std::fs::create_dir(&sym_dir).unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, "untouched").unwrap();
        std::os::unix::fs::symlink(&victim, sym_dir.join(FILENAME)).unwrap();
        append_line_in(&sym_dir, b"{\"ok\":true}\n", MAX_BYTES, MAX_ROTATED);
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
    }

    #[test]
    fn prefix_wait_accumulator_tracks_and_drains_per_thread() {
        begin_command();
        assert_eq!(take_prefix_wait(), Duration::ZERO);
        record_prefix_wait(Duration::from_millis(15));
        record_prefix_wait(Duration::from_millis(25));
        assert_eq!(take_prefix_wait(), Duration::from_millis(40));
        assert_eq!(take_prefix_wait(), Duration::ZERO);
    }
}
