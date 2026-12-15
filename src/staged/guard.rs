//! Shared staged-index record guard for `check --staged` and plain `check` in Git-backed
//! records checkouts: classifies index blobs changed since HEAD (including rename targets
//! and unborn HEAD) and refuses changed unsupported or malformed records even when the
//! working tree holds valid bytes.

use crate::entries::{RecordEnvelope, inspect_envelope};
use crate::error::{Error, Result};
use crate::format::parse_physical;
use crate::model::TaskId;
use crate::output::Finding;
use crate::repo::Project;
use crate::staged::snapshot::{self, Inherited, Snapshot};
use std::collections::BTreeSet;

/// Git's well-known empty tree OID, used to diff against an unborn HEAD or absent project tree.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Default)]
pub(crate) struct StagedGuardReport {
    pub(crate) errors: Vec<Finding>,
    pub(crate) changed_task_paths: BTreeSet<String>,
}

fn task_id_from_path(path: &str) -> Option<&str> {
    let name = path.strip_prefix("tasks/")?;
    if name.contains('/') || name.starts_with('.') {
        return None;
    }
    name.strip_suffix(".md")
}

/// Inspects every staged task file added or modified relative to HEAD (in `snap`'s scoped
/// project tree), reading all candidate blobs through one batched `git cat-file` process.
pub(crate) fn check_index(project: &Project, snap: &Snapshot) -> Result<StagedGuardReport> {
    let base_tree = snap
        .head
        .as_ref()
        .and_then(|head| head.tree.as_deref())
        .unwrap_or(EMPTY_TREE);
    let changes = snapshot::changes(&snap.top, base_tree, &snap.tree)?;

    let mut report = StagedGuardReport::default();
    let mut indexed_errors: Vec<(usize, Finding)> = Vec::new();
    let mut pending: Vec<(usize, &snapshot::Change, TaskId)> = Vec::new();

    for (idx, change) in changes.iter().enumerate() {
        let Some(stem) = task_id_from_path(&change.path) else {
            continue;
        };
        // Deleted records have no new blob to validate.
        if change.status == 'D' {
            continue;
        }
        report.changed_task_paths.insert(change.path.clone());
        let Ok(id) = TaskId::parse(stem) else {
            indexed_errors.push((
                idx,
                Finding {
                    project: None,
                    id: None,
                    file: change.path.clone(),
                    kind: "parse".into(),
                    detail: format!("{}: filename is not a valid task id", change.path),
                },
            ));
            continue;
        };
        if !matches!(change.new_mode.as_str(), "100644" | "100755") {
            indexed_errors.push((
                idx,
                Finding {
                    project: None,
                    id: Some(id.to_string()),
                    file: change.path.clone(),
                    kind: "parse".into(),
                    detail: format!(
                        "{}: staged record must be a regular file (mode {})",
                        change.path, change.new_mode
                    ),
                },
            ));
            continue;
        }
        pending.push((idx, change, id));
    }

    let oids: Vec<&str> = pending
        .iter()
        .map(|(_, change, _)| change.new_oid.as_str())
        .collect();
    snapshot::read_blobs(&snap.top, &oids, |slot, bytes| {
        let (idx, change, ref id) = pending[slot];
        let Some(bytes) = bytes else {
            return Err(Error::StagedSnapshot(format!(
                "cannot read the staged records: git cat-file --batch: missing blob {} for {}",
                change.new_oid, change.path
            )));
        };
        let Ok(text) = std::str::from_utf8(bytes) else {
            indexed_errors.push((
                idx,
                Finding {
                    project: None,
                    id: Some(id.to_string()),
                    file: change.path.clone(),
                    kind: "parse".into(),
                    detail: format!("{}: staged record is not valid UTF-8", change.path),
                },
            ));
            return Ok(());
        };
        match inspect_envelope(text, &change.path) {
            Ok(RecordEnvelope::Future(future)) => {
                if &future.id != id || future.id.prefix != project.prefix {
                    indexed_errors.push((
                        idx,
                        Finding {
                            project: None,
                            id: Some(id.to_string()),
                            file: change.path.clone(),
                            kind: "parse".into(),
                            detail: format!(
                                "{}: staged record id {} does not match filename/project {}",
                                change.path, future.id, project.prefix
                            ),
                        },
                    ));
                } else {
                    indexed_errors.push((
                        idx,
                        Finding {
                            project: None,
                            id: Some(future.id.to_string()),
                            file: change.path.clone(),
                            kind: "unsupported_record_version".into(),
                            detail: format!(
                                "staged change writes unsupported record format {} to {}",
                                future.format, change.path
                            ),
                        },
                    ));
                }
            }
            Ok(RecordEnvelope::Format1 | RecordEnvelope::Current(_)) => {
                match parse_physical(text, &change.path) {
                    Ok(physical) => {
                        if physical.id() != id {
                            indexed_errors.push((
                                idx,
                                Finding {
                                    project: None,
                                    id: Some(id.to_string()),
                                    file: change.path.clone(),
                                    kind: "parse".into(),
                                    detail: format!(
                                        "{}: id field is {}",
                                        change.path,
                                        physical.id()
                                    ),
                                },
                            ));
                        } else if physical.id().prefix != project.prefix {
                            indexed_errors.push((
                                idx,
                                Finding {
                                    project: None,
                                    id: Some(id.to_string()),
                                    file: change.path.clone(),
                                    kind: "parse".into(),
                                    detail: format!(
                                        "{}: prefix {:?} does not match project prefix {:?}",
                                        change.path,
                                        physical.id().prefix,
                                        project.prefix
                                    ),
                                },
                            ));
                        }
                    }
                    Err(error) => {
                        indexed_errors.push((
                            idx,
                            Finding {
                                project: None,
                                id: Some(id.to_string()),
                                file: change.path.clone(),
                                kind: "parse".into(),
                                detail: error.to_string(),
                            },
                        ));
                    }
                }
            }
            Err(error) => {
                indexed_errors.push((
                    idx,
                    Finding {
                        project: None,
                        id: Some(id.to_string()),
                        file: change.path.clone(),
                        kind: "parse".into(),
                        detail: error.to_string(),
                    },
                ));
            }
        }
        Ok(())
    })?;

    indexed_errors.sort_by_key(|(idx, _)| *idx);
    report.errors = indexed_errors.into_iter().map(|(_, f)| f).collect();
    Ok(report)
}

/// Collects `unsupported_record_version` warnings for untouched future-format siblings in
/// `snap.tree` so the note route surfaces the same warnings as the full staged audit,
/// reading all candidate blobs through one batched `git cat-file` process.
pub(crate) fn untouched_future_warnings(
    project: &Project,
    snap: &Snapshot,
    changed_task_paths: &BTreeSet<String>,
) -> Result<Vec<Finding>> {
    let tree_list = crate::git::at(&snap.top)
        .args(["ls-tree", "-z", "--full-tree", &snap.tree, "--", "tasks/"])
        .output()?;
    if !tree_list.status.success() {
        return Err(Error::StagedSnapshot(format!(
            "cannot read the staged records: git ls-tree: {}",
            String::from_utf8_lossy(&tree_list.stderr).trim()
        )));
    }

    let mut candidates: Vec<(&str, TaskId, &str)> = Vec::new();
    for raw_entry in tree_list
        .stdout
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
    {
        let Ok(entry_str) = std::str::from_utf8(raw_entry) else {
            continue;
        };
        let Some((meta, path)) = entry_str.split_once('\t') else {
            continue;
        };
        if changed_task_paths.contains(path) {
            continue;
        }
        let Some(stem) = task_id_from_path(path) else {
            continue;
        };
        let Ok(id) = TaskId::parse(stem) else {
            continue;
        };
        let parts: Vec<&str> = meta.split(' ').collect();
        if parts.len() != 3 || parts[1] != "blob" || !matches!(parts[0], "100644" | "100755") {
            continue;
        }
        candidates.push((path, id, parts[2]));
    }

    let oids: Vec<&str> = candidates.iter().map(|(_, _, oid)| *oid).collect();
    let mut warnings = Vec::new();
    snapshot::read_blobs(&snap.top, &oids, |idx, bytes| {
        let (path, ref id, oid) = candidates[idx];
        let Some(bytes) = bytes else {
            return Err(Error::StagedSnapshot(format!(
                "cannot read the staged records: git cat-file --batch: missing blob {oid} for {path}"
            )));
        };
        let Ok(text) = std::str::from_utf8(bytes) else {
            return Ok(());
        };
        if let Ok(RecordEnvelope::Future(future)) = inspect_envelope(text, path)
            && &future.id == id
            && future.id.prefix == project.prefix
        {
            warnings.push(Finding {
                project: None,
                id: Some(future.id.to_string()),
                file: path.to_string(),
                kind: "unsupported_record_version".into(),
                detail: future.warning(),
            });
        }
        Ok(())
    })?;

    Ok(warnings)
}

/// Runs the changed-index record guard for plain `tasks check` when the records checkout is
/// inside a Git repository with an existing index: the one its hook commits, else its own.
/// Non-Git checkouts return `Ok(None)`.
pub(crate) fn check_plain_git_index(project: &Project) -> Result<Option<StagedGuardReport>> {
    let own = match snapshot::repository_index(&project.records) {
        Ok(path) => path,
        Err(Error::StagedSnapshot(detail)) if detail.contains(snapshot::NOT_A_REPOSITORY) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    let index = match snapshot::inherited_index(&project.records)? {
        Inherited::Records(index) => index,
        // In a code checkout's hook the commit publishes none of these records; their own
        // staged changes are still guarded.
        Inherited::None | Inherited::Foreign(_) => own,
    };
    if !index.is_file() {
        return Ok(None);
    }
    let snap = match snapshot::read(&project.records, &index) {
        Ok(snap) => snap,
        // A project directory not yet staged in the index has no staged changes to guard.
        Err(Error::StagedSnapshot(detail)) if detail.contains(snapshot::PREFIX_NOT_STAGED) => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    check_index(project, &snap).map(Some)
}
