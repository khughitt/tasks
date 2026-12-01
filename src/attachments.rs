//! Files a task carries under `tasks/files/<id>/`, and the ledger notes that say which
//! record owns each one. See docs/attachments.md

use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::repo::Project;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub mod blob;
mod eligibility;
pub(crate) mod transaction;
pub(crate) use eligibility::local_query;
pub use eligibility::{EligibilityRow, eligibility};

pub const FILES_DIR: &str = "files";
pub const DEFAULT_MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_NAME_BYTES: usize = 128;

/// One path component of `[A-Za-z0-9._-]`, at most 128 bytes, not starting with `.`. No
/// space or colon, so a name parses unambiguously out of a ledger note.
pub fn validate_name(name: &str) -> Result<()> {
    let valid = !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
    if valid {
        Ok(())
    } else {
        Err(Error::InvalidAttachmentName(format!(
            "attachment name {name:?} must be 1-{MAX_NAME_BYTES} bytes of [A-Za-z0-9._-], not starting with '.'"
        )))
    }
}

pub fn refuse_reserved(
    project: &crate::repo::Project,
    task: &crate::model::Task,
    name: &str,
) -> Result<()> {
    use crate::multipart::{self, audit::DeclState};

    let reserved = multipart::audit::reserved_names(task);
    for (logical, state) in multipart::audit::declarations(task) {
        match state {
            DeclState::Live(_)
                if logical == name || multipart::audit::is_member(name, &logical) =>
            {
                if logical == name {
                    return Err(Error::AttachmentExists(format!(
                        "{} already has multipart attachment {name}; run tasks commit, then tasks export {} {name} --at HEAD --verify",
                        task.id, task.id
                    )));
                }
                return Err(Error::MultipartMember(format!(
                    "{name} is a member of multipart attachment {logical}; use its logical name"
                )));
            }
            DeclState::Closed(decl)
                if reserved.get(name) == Some(&logical)
                    || (multipart::audit::is_member(name, &logical)
                        && multipart::audit::recovery_bounds(&decl).is_err()) =>
            {
                match multipart::audit::removal_state(project, task, &decl) {
                    Ok(multipart::audit::RemovalState::Complete { .. }) => {}
                    result => {
                        let detail = match result {
                            Err(error) => format!("{error}; "),
                            _ => String::new(),
                        };
                        return Err(Error::MultipartRemovalUnpublished(format!(
                            "{name} is reserved by unpublished removal of {logical}; {detail}{}",
                            multipart::audit::removal_next(project, task, &decl)
                        )));
                    }
                }
            }
            _ => {}
        }
    }
    if blob::live_declarations(task).contains_key(name) {
        return Err(Error::AttachmentExists(format!(
            "{} already has blob attachment {name}; detach it or choose another --name",
            task.id
        )));
    }
    Ok(())
}

pub fn files_root(project: &Project) -> PathBuf {
    project.tasks_dir().join(FILES_DIR)
}

pub fn task_dir(project: &Project, id: &TaskId) -> PathBuf {
    files_root(project).join(id.to_string())
}

/// Where `id`'s attachments live under the project's records path, for comparing with a
/// path a record names. Unlike [`task_dir`], never the private copy a staged check reads.
pub fn recorded_task_dir(project: &Project, id: &TaskId) -> PathBuf {
    project
        .records
        .join("tasks")
        .join(FILES_DIR)
        .join(id.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirState {
    Absent,
    Directory,
    Unsafe(String),
}

/// A storage directory's state, read without following a symlink.
pub fn dir_state(path: &Path) -> Result<DirState> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(DirState::Directory),
        Ok(meta) => Ok(DirState::Unsafe(format!(
            "{} is a {}, not a directory",
            path.display(),
            kind_of(&meta)
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(DirState::Absent),
        Err(error) => Err(error.into()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    Absent,
    /// A regular file of this many bytes.
    File(u64),
    Unsafe(String),
}

/// An attachment's state, read without following a symlink or opening the entry.
pub fn entry_state(path: &Path) -> Result<EntryState> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(EntryState::File(meta.len())),
        Ok(meta) => Ok(EntryState::Unsafe(format!(
            "{} is a {}, not a regular file",
            path.display(),
            kind_of(&meta)
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(EntryState::Absent),
        Err(error) => Err(error.into()),
    }
}

fn kind_of(meta: &std::fs::Metadata) -> &'static str {
    let kind = meta.file_type();
    if kind.is_symlink() {
        "symlink"
    } else if kind.is_dir() {
        "directory"
    } else if kind.is_file() {
        "regular file"
    } else {
        "special file"
    }
}

/// Checks both storage directories without following links. `Ok(true)` when the task's
/// directory exists; an unsafe one is `attachment_unsafe`.
pub fn check_storage(project: &Project, id: &TaskId) -> Result<bool> {
    for path in [files_root(project), task_dir(project, id)] {
        match dir_state(&path)? {
            DirState::Directory => {}
            DirState::Absent => return Ok(false),
            DirState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        }
    }
    Ok(true)
}

/// Creates whichever storage directories are missing. `create_dir` fails on an existing
/// symlink rather than writing through it. `Ok(true)` when the task directory was created.
pub fn ensure_task_dir(project: &Project, id: &TaskId) -> Result<bool> {
    let mut created = false;
    for path in [files_root(project), task_dir(project, id)] {
        match dir_state(&path)? {
            DirState::Directory => {}
            DirState::Absent => {
                std::fs::create_dir(&path)?;
                created = true;
            }
            DirState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        }
    }
    Ok(created)
}

/// Reads at most `max + 1` bytes, so a source over the cap costs no more memory than the
/// cap; one byte over is `attachment_too_large`.
pub fn read_capped(reader: impl Read, max: u64, what: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(max + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(Error::AttachmentTooLarge(format!(
            "{what} is more than {max} bytes, the cap ([attachments] max_bytes in tasks/.config.toml)"
        )));
    }
    Ok(bytes)
}

/// Publishes fsynced bytes through an exclusive hard link; an existing name is never replaced.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .expect("attachment paths end in a validated name");
    let temp = path.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written
        .and_then(|()| std::fs::hard_link(&temp, path))
        .and_then(|()| std::fs::remove_file(&temp))
    {
        let _ = std::fs::remove_file(&temp);
        return Err(error.into());
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ledger {
    Attached,
    Detached,
}

pub fn attached_note(name: &str, bytes: u64, caption: Option<&str>) -> String {
    match caption {
        Some(caption) => format!("attached: {name} ({bytes} bytes): {caption}"),
        None => format!("attached: {name} ({bytes} bytes)"),
    }
}

pub fn detached_note(name: &str, why: &str) -> String {
    format!("detached: {name}: {why}")
}

/// The ledger entry a note text records, if it is one.
pub fn parse_ledger_note(text: &str) -> Option<(Ledger, &str)> {
    if let Some(rest) = text.strip_prefix("attached: ") {
        let (name, rest) = rest.split_once(' ')?;
        let (count, rest) = rest.strip_prefix('(')?.split_once(" bytes)")?;
        let counted = !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit());
        let tail = rest.is_empty() || rest.starts_with(": ");
        return (counted && tail && validate_name(name).is_ok())
            .then_some((Ledger::Attached, name));
    }
    let (name, why) = text.strip_prefix("detached: ")?.split_once(": ")?;
    (!why.is_empty() && validate_name(name).is_ok()).then_some((Ledger::Detached, name))
}

/// Each name's latest ledger entry in `task`'s notes. A name is live when it is `Attached`.
pub fn ledger(task: &Task) -> BTreeMap<String, Ledger> {
    let mut state = BTreeMap::new();
    for note in &task.notes {
        if let Some((entry, name)) = parse_ledger_note(&note.text) {
            state.insert(name.to_string(), entry);
        }
    }
    state
}

/// `812 B`, `1.4 KiB`, `1.9 MiB`.
pub fn human_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value < KIB {
        format!("{bytes} B")
    } else if value < KIB * KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{:.1} MiB", value / (KIB * KIB))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One `check` finding about attachments, also shown as a `show` warning.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Problem {
    pub severity: Severity,
    pub kind: &'static str,
    pub id: Option<TaskId>,
    /// Repo-relative, like every other finding's `file`.
    pub file: String,
    pub detail: String,
}

impl Problem {
    /// The form `show` warnings use: `file [kind] detail`, as `check --pretty` prints.
    pub fn line(&self) -> String {
        format!("{} [{}] {}", self.file, self.kind, self.detail)
    }
}

/// A valid regular file in a task's directory, noted or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
}

fn rel_root() -> String {
    format!("tasks/{FILES_DIR}")
}

/// What `show` lists for `task`, and every problem `check` would report about it,
/// including an unsafe `tasks/files`.
pub fn audit_task(project: &Project, task: &Task) -> Result<(Vec<Attachment>, Vec<Problem>)> {
    if let DirState::Unsafe(detail) = dir_state(&files_root(project))? {
        let problem = Problem {
            severity: Severity::Error,
            kind: "attachment_unsafe",
            id: None,
            file: rel_root(),
            detail,
        };
        return Ok((Vec::new(), vec![problem]));
    }
    audit_task_dir(project, task)
}

/// Every attachment problem in the project: each record's ledger against its directory,
/// then orphans under `tasks/files`.
pub fn audit(project: &Project, tasks: &[Task]) -> Result<Vec<Problem>> {
    let root = files_root(project);
    let root_state = dir_state(&root)?;
    if let DirState::Unsafe(detail) = root_state {
        return Ok(vec![Problem {
            severity: Severity::Error,
            kind: "attachment_unsafe",
            id: None,
            file: rel_root(),
            detail,
        }]);
    }
    let mut problems = Vec::new();
    for task in tasks {
        problems.extend(audit_task_dir(project, task)?.1);
    }
    if root_state == DirState::Directory {
        let mut entries: Vec<_> = std::fs::read_dir(&root)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let raw = entry.file_name();
            let shown = format!("{}/{}", rel_root(), raw.to_string_lossy());
            // An entry named after a live record is that record's to judge: `audit_task_dir`
            // reports it as `attachment_unsafe` when it is not a real directory.
            let owner = raw
                .to_str()
                .and_then(|name| TaskId::parse(name).ok())
                .filter(|id| project.task_path(id).is_file());
            if owner.is_none() {
                problems.push(Problem {
                    severity: Severity::Error,
                    kind: "attachment_orphan",
                    id: None,
                    file: shown,
                    detail: format!(
                        "{} names no task record; attachments live in tasks/files/<id>/ beside tasks/<id>.md",
                        raw.to_string_lossy()
                    ),
                });
            }
        }
    }
    Ok(problems)
}

/// `task`'s own directory against its ledger; assumes `tasks/files` itself is safe.
fn audit_task_dir(project: &Project, task: &Task) -> Result<(Vec<Attachment>, Vec<Problem>)> {
    let dir = task_dir(project, &task.id);
    let rel = format!("{}/{}", rel_root(), task.id);
    let ledger = ledger(task);
    let folded_blobs = blob::fold_ledger(task);
    let mut files = Vec::new();
    let mut problems = folded_blobs.problems;
    let problem = |severity, kind, file: String, detail: String| Problem {
        severity,
        kind,
        id: Some(task.id.clone()),
        file,
        detail,
    };
    match dir_state(&dir)? {
        DirState::Unsafe(detail) => {
            problems.push(problem(Severity::Error, "attachment_unsafe", rel, detail));
            return Ok((files, problems));
        }
        DirState::Absent => {}
        DirState::Directory => {
            let mut entries: Vec<_> = std::fs::read_dir(&dir)?.collect::<std::io::Result<_>>()?;
            entries.sort_by_key(|entry| entry.file_name());
            for entry in entries {
                let raw = entry.file_name();
                let shown = format!("{rel}/{}", raw.to_string_lossy());
                let meta = std::fs::symlink_metadata(entry.path())?;
                let name = raw.to_str().filter(|name| validate_name(name).is_ok());
                let Some(name) = name.filter(|_| meta.is_file()) else {
                    problems.push(problem(
                        Severity::Warning,
                        "attachment_invalid",
                        shown,
                        format!("a {} that is not an attachment", kind_of(&meta)),
                    ));
                    continue;
                };
                if meta.len() > project.attachments_max_bytes {
                    problems.push(problem(
                        Severity::Warning,
                        "attachment_too_large",
                        shown.clone(),
                        format!(
                            "{} bytes is above the {}-byte cap",
                            meta.len(),
                            project.attachments_max_bytes
                        ),
                    ));
                }
                if folded_blobs.live_blobs.contains_key(name) {
                    problems.push(problem(
                        Severity::Error,
                        "attachment_ownership_conflict",
                        shown,
                        format!("{name} is live as a blob attachment, but a physical file also exists under tasks/files/{}/", task.id),
                    ));
                } else if ledger.get(name) != Some(&Ledger::Attached) {
                    problems.push(problem(
                        Severity::Error,
                        "attachment_unnoted",
                        shown,
                        format!("{name} is not attached in {}'s notes; rerun tasks attach {} <source> --name {name} with the same bytes, or detach it", task.id, task.id),
                    ));
                }
                files.push(Attachment {
                    name: name.to_string(),
                    path: entry.path(),
                    bytes: meta.len(),
                });
            }
        }
    }
    for (name, entry) in &ledger {
        if *entry == Ledger::Attached
            && !folded_blobs.live_blobs.contains_key(name)
            && !files.iter().any(|file| &file.name == name)
        {
            problems.push(problem(
                Severity::Error,
                "attachment_missing",
                format!("{rel}/{name}"),
                format!("{}'s notes attach {name} but no file is there", task.id),
            ));
        }
    }
    problems.extend(crate::multipart::audit::audit(project, task)?);
    Ok((files, problems))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(812), "812 B");
        assert_eq!(human_size(1434), "1.4 KiB");
        assert_eq!(human_size(2_000_000), "1.9 MiB");
    }

    #[test]
    fn names_follow_the_storage_rule() {
        for good in ["a.png", "Shot_2026-09-28.PNG", "x", &"a".repeat(128)] {
            assert!(validate_name(good).is_ok(), "{good}");
        }
        for bad in ["", ".a", "a/b", "a b", "a:b", "é.png", &"a".repeat(129)] {
            assert!(validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ledger_notes_round_trip_and_reject_near_misses() {
        assert_eq!(
            parse_ledger_note(&attached_note("a.png", 12, None)),
            Some((Ledger::Attached, "a.png"))
        );
        assert_eq!(
            parse_ledger_note(&attached_note("a.png", 12, Some("x (3 bytes): y"))),
            Some((Ledger::Attached, "a.png"))
        );
        assert_eq!(
            parse_ledger_note(&detached_note("a.png", "wrong: it was old")),
            Some((Ledger::Detached, "a.png"))
        );
        for text in [
            "attached: a.png",
            "attached: a.png (x bytes)",
            "attached: a.png (12 bytes)trailing",
            "attached: .a (1 bytes)",
            "detached: a.png",
            "detached: a.png: ",
            "note about attached: a.png (1 bytes)",
        ] {
            assert_eq!(parse_ledger_note(text), None, "{text}");
        }
    }
}
