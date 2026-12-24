//! Which declaration a task record is bound to. The binding is an ordinary attachment plus
//! one reserved note, `quiet-job: <name> sha256:<hex>`: no record key and no format change,
//! so every reader that syncs these records already accepts it. The latest such note wins,
//! and it outlives the park, since `start` clears only the host-local store.

use super::declaration::{self, Parsed};
use crate::attachments::{self, Ledger};
use crate::error::{Error, Result};
use crate::model::Task;
use crate::repo::Project;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Reserved for the tracker: a caller's note may not start with it.
pub const NOTE_PREFIX: &str = "quiet-job:";

/// The binding a record's notes state, before its file is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Binding {
    pub name: String,
    pub sha256: String,
    pub at: String,
}

fn name_for(sha256: &str) -> String {
    format!("quiet-job-{}.toml", &sha256[..12])
}

/// Whether `name` is one `name_for` gives.
pub(super) fn is_declaration_name(name: &str) -> bool {
    name.strip_prefix("quiet-job-")
        .and_then(|rest| rest.strip_suffix(".toml"))
        .is_some_and(|hex| {
            hex.len() == 12 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

fn note(name: &str, sha256: &str) -> String {
    format!("{NOTE_PREFIX} {name} sha256:{sha256}")
}

fn parse_note(text: &str) -> Option<(&str, &str)> {
    let (name, sha256) = text
        .strip_prefix(NOTE_PREFIX)?
        .strip_prefix(' ')?
        .split_once(" sha256:")?;
    (attachments::validate_name(name).is_ok() && crate::entries::is_sha256_hex(sha256))
        .then_some((name, sha256))
}

/// The latest binding in the task's notes, archived ones included.
pub(super) fn of(task: &Task) -> Option<Binding> {
    task.notes.iter().rev().find_map(|note| {
        parse_note(&note.text).map(|(name, sha256)| Binding {
            name: name.into(),
            sha256: sha256.into(),
            at: note.at.clone(),
        })
    })
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The bound file as it is on disk now.
pub(super) enum Stored {
    Read(Vec<u8>),
    Missing(String),
    Unreadable(String),
}

pub(super) fn path(project: &Project, task: &Task, binding: &Binding) -> PathBuf {
    attachments::task_dir(project, &task.id).join(&binding.name)
}

pub(super) fn stored(project: &Project, task: &Task, binding: &Binding) -> Stored {
    if attachments::ledger(task).get(&binding.name) != Some(&Ledger::Attached) {
        return Stored::Missing(format!("{} is not attached", binding.name));
    }
    let read = || -> Result<Option<Vec<u8>>> {
        if !attachments::check_storage(project, &task.id)? {
            return Ok(None);
        }
        let path = path(project, task, binding);
        match attachments::entry_state(&path)? {
            attachments::EntryState::Absent => Ok(None),
            attachments::EntryState::Unsafe(detail) => Err(Error::AttachmentUnsafe(detail)),
            attachments::EntryState::File(_) => attachments::read_capped(
                std::fs::File::open(&path)?,
                project.attachments_max_bytes,
                &binding.name,
            )
            .map(Some),
        }
    };
    match read() {
        Ok(Some(bytes)) => Stored::Read(bytes),
        Ok(None) => Stored::Missing(format!("{} is attached but its file is gone", binding.name)),
        Err(error) => Stored::Unreadable(error.to_string()),
    }
}

/// A validated declaration ready to bind: what the park writes, and what it can check.
pub struct Prepared {
    pub parsed: Parsed,
    pub sha256: String,
    /// The attachment to publish; `None` when the record already carries these bytes.
    pub file: Option<(String, Vec<u8>)>,
    /// The binding note; `None` when these bytes are already the bound declaration.
    pub note: Option<String>,
}

/// Reads and validates the file at `source` for `task`. Nothing is written.
pub fn prepare(
    project: &Project,
    registry: &crate::registry::Registry,
    task: &Task,
    source: &Path,
) -> Result<Prepared> {
    let shown = source.display();
    let refuse = |detail: String| Error::Validation(format!("--declaration {shown}: {detail}"));
    let file =
        std::fs::File::open(source).map_err(|error| Error::Io(format!("{shown}: {error}")))?;
    let bytes = attachments::read_capped(file, project.attachments_max_bytes, &shown.to_string())
        .map_err(|error| match error {
        Error::Io(detail) => Error::Io(format!("{shown}: {detail}")),
        other => other,
    })?;
    let text = std::str::from_utf8(&bytes).map_err(|error| refuse(error.to_string()))?;
    let parsed = declaration::parse(text).map_err(|problems| refuse(problems.join("; ")))?;
    if !names_task(&parsed.declaration, registry, task) {
        return Err(refuse(format!(
            "task: {} is not {}, the task being parked",
            parsed.declaration.task, task.id
        )));
    }
    let sha256 = digest(&bytes);
    let name = name_for(&sha256);
    let bound = of(task).is_some_and(|binding| binding.sha256 == sha256 && binding.name == name);
    let candidate = Binding {
        name: name.clone(),
        sha256: sha256.clone(),
        at: String::new(),
    };
    let attached = match stored(project, task, &candidate) {
        Stored::Read(existing) if existing == bytes => true,
        Stored::Read(_) => {
            return Err(Error::AttachmentExists(format!(
                "{} holds {name} with other bytes; detach it, then park again",
                task.id
            )));
        }
        Stored::Unreadable(detail) => return Err(Error::AttachmentUnsafe(detail)),
        Stored::Missing(_) => false,
    };
    Ok(Prepared {
        parsed,
        note: (!bound).then(|| note(&name, &sha256)),
        file: (!attached).then_some((name, bytes)),
        sha256,
    })
}

/// Whether the declaration names `task`, under any prefix the registry still maps to it.
pub(super) fn names_task(
    declaration: &declaration::Declaration,
    registry: &crate::registry::Registry,
    task: &Task,
) -> bool {
    crate::model::TaskId::parse(&declaration.task)
        .is_ok_and(|id| registry.canonical_id(&id) == registry.canonical_id(&task.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binding_notes_round_trip_and_reject_near_misses() {
        let sha256 = "ab".repeat(32);
        let name = name_for(&sha256);
        assert_eq!(name, "quiet-job-abababababab.toml");
        assert!(is_declaration_name(&name));
        assert!(!is_declaration_name("quiet-job-abababababab.toml.bak"));
        assert!(!is_declaration_name("quiet-job-plan.toml"));
        assert_eq!(
            parse_note(&note(&name, &sha256)),
            Some((name.as_str(), sha256.as_str()))
        );
        for text in [
            "quiet-job: a.toml".to_string(),
            format!("quiet-job:a.toml sha256:{sha256}"),
            format!("quiet-job: .a sha256:{sha256}"),
            format!("quiet-job: a.toml sha256:{}", &sha256[1..]),
            format!("quiet-job: a.toml sha256:{sha256} later"),
            format!("see quiet-job: a.toml sha256:{sha256}"),
        ] {
            assert_eq!(parse_note(&text), None, "{text}");
        }
    }
}
