//! Freeze each project in isolation, then prove cross-project identity on frozen inputs.
use super::{
    Failure, Result, Statement, canonical, decode, digest, encoding, fingerprint, history::Local,
};
use crate::{
    attachments::{self, Ledger},
    entries::{self, RecordEnvelope},
    history::sha256,
    model::{Task, TaskId},
    registry::Registry,
    repo::Project,
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

#[derive(Serialize, Clone, PartialEq, Eq, PartialOrd, Ord, Default)]
pub(crate) struct Gap {
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passage_id: Option<String>,
}
#[derive(Serialize)]
pub(crate) struct ProjectSummary {
    pub prefix: String,
    pub captured_at: String,
    pub record_count: usize,
    pub digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub pins: Vec<RecordPin>,
}
#[derive(Serialize)]
pub(crate) struct RecordPin {
    pub task: String,
    pub physical_id: String,
    pub revision: String,
    pub attachments: Vec<FilePin>,
}
#[derive(Serialize)]
pub(crate) struct FilePin {
    pub name: String,
    pub sha256: String,
}
pub(crate) struct Fact {
    pub owner: String,
    pub state: &'static str,
    pub statement: Statement,
}
#[derive(Default)]
pub(crate) struct Resolved {
    pub limited: bool,
    pub facts: BTreeMap<String, Fact>,
    pub projects: BTreeMap<String, ProjectSummary>,
    pub gaps: BTreeSet<Gap>,
    pub entries: BTreeMap<String, BTreeSet<String>>,
    pub owners: BTreeMap<String, String>,
    pub warnings: Vec<String>,
}
struct Physical {
    task: Option<Task>,
    revision: String,
    files: BTreeMap<String, Statement>,
}
pub(crate) struct Capture {
    prefix: String,
    at: String,
    local: Option<Local>,
    commit: Option<String>,
    rows: BTreeMap<String, Physical>,
}
fn hash_of(name: &str) -> Option<&str> {
    name.strip_prefix("intent-v1-")?
        .strip_suffix(".json")
        .filter(|h| entries::is_sha256_hex(h))
}
fn regular(path: &Path, cap: u64) -> Result<Vec<u8>> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| Failure::Corrupt)?;
    let meta = file.metadata().map_err(|_| Failure::Corrupt)?;
    if !meta.is_file() || meta.len() > cap {
        return Err(Failure::Corrupt);
    }
    attachments::read_capped(file, meta.len(), "record input").map_err(|_| Failure::Corrupt)
}
fn logical(p: &Project, id: &TaskId, bytes: &[u8]) -> Result<Option<Task>> {
    let raw = std::str::from_utf8(bytes).map_err(|_| Failure::Corrupt)?;
    let name = format!("tasks/{id}.md");
    if id.prefix != p.prefix {
        return Err(Failure::Corrupt);
    }
    if let RecordEnvelope::Future(future) =
        entries::inspect_envelope(raw, &name).map_err(|_| Failure::Corrupt)?
    {
        if future.id != *id {
            return Err(Failure::Corrupt);
        }
        return Ok(None);
    }
    let physical = crate::format::parse_physical(raw, &name).map_err(|_| Failure::Corrupt)?;
    if physical.id() != id {
        return Err(Failure::Corrupt);
    }
    let t = crate::history::load_logical(physical, |a| p.read_archive(id, a))
        .map_err(|_| Failure::Corrupt)?;
    p.validate_docs(&t).map_err(|_| Failure::Corrupt)?;
    Ok(Some(t))
}

// File names have a reserved shape only for ordinary attachments. Never consult a blob provider.
fn citation_names(dir: &Path) -> Result<BTreeSet<String>> {
    let mut names = BTreeSet::new();
    for file in fs::read_dir(dir).map_err(|_| Failure::Corrupt)? {
        let file = file.map_err(|_| Failure::Corrupt)?;
        if let Some(name) = file.file_name().to_str()
            && hash_of(name).is_some()
        {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

// Check the storage side against this pass's membership, even for an empty
// project. Unrelated ordinary attachments are outside the citation scan.
fn audit_owners(p: &Project, rows: &BTreeMap<String, Physical>) -> Result<()> {
    let root = attachments::files_root(p);
    match attachments::dir_state(&root).map_err(|_| Failure::Corrupt)? {
        attachments::DirState::Absent => return Ok(()),
        attachments::DirState::Unsafe(_) => return Err(Failure::Corrupt),
        attachments::DirState::Directory => (),
    }
    for entry in fs::read_dir(root).map_err(|_| Failure::Corrupt)? {
        let entry = entry.map_err(|_| Failure::Corrupt)?;
        if !entry.file_type().map_err(|_| Failure::Corrupt)?.is_dir() {
            return Err(Failure::Corrupt);
        }
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|id| rows.contains_key(id))
            && !citation_names(&entry.path())?.is_empty()
        {
            return Err(Failure::Corrupt);
        }
    }
    Ok(())
}
type Manifest = BTreeMap<String, String>;
fn scan(p: &Project) -> Result<(BTreeMap<String, Physical>, Manifest)> {
    let mut manifest = Manifest::new();
    let mut rows = BTreeMap::new();
    for id in p.task_files().map_err(|_| Failure::Corrupt)? {
        let raw = regular(&p.task_path(&id), u64::MAX)?;
        let task = logical(p, &id, &raw)?;
        let revision = sha256(&raw);
        manifest.insert(format!("tasks/{id}.md"), revision.clone());
        let mut files = BTreeMap::new();
        if let Some(t) = &task {
            for archive in &t.note_archives {
                manifest.insert(
                    format!("tasks/files/{id}/{}", archive.file_name()),
                    archive.sha256.clone(),
                );
            }
            let disk = if attachments::check_storage(p, &id).map_err(|_| Failure::Corrupt)? {
                citation_names(&attachments::task_dir(p, &id))?
            } else {
                BTreeSet::new()
            };
            let ledger = attachments::ledger(t);
            let expected: BTreeSet<_> = ledger
                .iter()
                .filter(|(name, state)| **state == Ledger::Attached && hash_of(name).is_some())
                .map(|(k, _)| k.clone())
                .collect();
            if disk != expected {
                return Err(Failure::Corrupt);
            }
            for name in disk {
                attachments::refuse_reserved(p, t, &name).map_err(|_| Failure::Corrupt)?;
                let path = attachments::task_dir(p, &id).join(&name);
                let bytes = regular(&path, p.attachments_max_bytes.min(encoding::MAX as u64))?;
                let hex = sha256(&bytes);
                if hash_of(&name) != Some(&hex) {
                    return Err(Failure::Corrupt);
                }
                manifest.insert(format!("tasks/files/{id}/{name}"), hex);
                files.insert(name, decode(&bytes)?);
            }
        }
        rows.insert(
            id.to_string(),
            Physical {
                task,
                revision,
                files,
            },
        );
    }
    audit_owners(p, &rows)?;
    Ok((rows, manifest))
}
pub(crate) fn capture(p: &Project) -> Result<Capture> {
    capture_with(p, || {})
}
pub(super) fn capture_with(p: &Project, between: impl FnOnce()) -> Result<Capture> {
    if !matches!(
        attachments::dir_state(&p.tasks_dir()),
        Ok(attachments::DirState::Directory)
    ) {
        return Err(Failure::Corrupt);
    }
    let guard = attachments::transaction::read_guard(p, |_| true).map_err(|_| Failure::Corrupt)?;
    let at = crate::time::now();
    let local = Local::open(p);
    let (rows, files) = scan(p)?;
    between();
    let (_, after) = scan(p).map_err(|_| Failure::Snapshot)?;
    if files != after {
        return Err(Failure::Snapshot);
    }
    drop(guard);
    let commit = local
        .as_ref()
        .filter(|git| git.matches(&files))
        .map(|git| git.head.clone());
    Ok(Capture {
        prefix: p.prefix.clone(),
        at,
        local,
        commit,
        rows,
    })
}

// Resolve each stored ID once, preserving a reclaimed prefix's displaced suffixes.
fn successors(captures: &[Capture], r: &Registry) -> BTreeMap<String, Option<String>> {
    let all: BTreeMap<_, _> = captures
        .iter()
        .flat_map(|c| c.rows.iter())
        .filter_map(|(id, row)| Some((id.clone(), row.task.as_ref()?)))
        .collect();
    let mut owners = BTreeMap::new();
    for (id, start) in &all {
        let mut task = *start;
        let mut visited = BTreeSet::new();
        let end = loop {
            if !visited.insert(&task.id) {
                break None;
            }
            let Some(to) = &task.moved_to else {
                break Some(task.id.to_string());
            };
            let next_id = r.canonical_id(to).to_string();
            let Some(next) = all.get(&next_id) else {
                break None;
            };
            if next.moved_from.as_ref().map(|x| r.canonical_id(x)).as_ref() != Some(&task.id) {
                break None;
            }
            task = next;
        };
        owners.insert(id.clone(), end);
    }
    owners
}
fn gap(out: &mut Resolved, kind: &'static str, id: &str, hash: Option<String>) {
    out.gaps.insert(Gap {
        kind,
        task: Some(id.into()),
        hash,
        ..Default::default()
    });
}
fn audit_detaches(out: &mut Resolved, t: &Task, successor: Option<&Physical>) {
    let mut last = BTreeMap::new();
    for note in &t.notes {
        let Some((entry, name)) = attachments::parse_ledger_note(&note.text) else {
            continue;
        };
        let Some(hex) = hash_of(name) else { continue };
        let previous = last.insert(name, (entry, note));
        if entry != Ledger::Detached {
            continue;
        }
        if let Some(to) = &t.moved_to
            && note.text == attachments::detached_note(name, &format!("moved to {to}"))
            && let Some((Ledger::Attached, attached)) = previous
            && let Some(dst) = successor
            && dst.files.contains_key(name)
            && dst
                .task
                .as_ref()
                .is_some_and(|task| task.notes.contains(attached))
        {
            continue;
        }
        gap(
            out,
            "detached",
            &t.id.to_string(),
            Some(format!("sha256:{hex}")),
        );
    }
}
pub(crate) fn finalize(mut captures: Vec<Capture>, registry: &Registry) -> Result<Resolved> {
    let mut out = Resolved::default();
    let owners = successors(&captures, registry);
    let rows: BTreeMap<_, _> = captures.iter().flat_map(|c| c.rows.iter()).collect();
    for (id, row) in &rows {
        let Some(t) = &row.task else {
            gap(&mut out, "future_record", id, None);
            continue;
        };
        let owner = owners.get(*id).and_then(Option::as_ref);
        if let Some(dest) = owner {
            out.owners.insert((*id).clone(), dest.clone());
        } else {
            gap(&mut out, "ownership_unknown", id, None)
        }
        audit_detaches(&mut out, t, owner.and_then(|dest| rows.get(dest).copied()));
        if t.moved_to.is_none() {
            out.entries.insert(
                (*id).clone(),
                t.entries.iter().map(|e| e.id.clone()).collect(),
            );
        }
    }
    let git: BTreeMap<_, _> = captures
        .iter_mut()
        .filter_map(|c| Some((c.prefix.clone(), c.local.take()?)))
        .collect();
    for c in captures {
        let mut pins = vec![];
        let mut lines = vec![];
        for (id, row) in c.rows {
            let owner = out.owners.get(&id).unwrap_or(&id).clone();
            let mut attachments = vec![];
            let mut pairs = vec![];
            for (name, s) in row.files {
                let hex = hash_of(&name).ok_or(Failure::Corrupt)?.to_owned();
                pairs.push(json!([name, hex]));
                attachments.push(FilePin {
                    name,
                    sha256: hex.clone(),
                });
                let hash = format!("sha256:{hex}");
                let initial = TaskId::parse(&s.subject.task).map_err(|_| Failure::Corrupt)?;
                let origin = registry.canonical_id(&initial);
                if out.owners.get(&origin.to_string()) != Some(&id) || id != owner {
                    gap(&mut out, "ownership_unknown", &id, Some(hash));
                    continue;
                }
                let proof = git.get(&origin.prefix);
                if proof.is_some_and(|g| g.path(&initial) != s.subject.path) {
                    gap(&mut out, "ownership_unknown", &id, Some(hash));
                    continue;
                }
                let state = match proof
                    .map(|g| g.task_at(&s.subject.commit, &initial))
                    .transpose()?
                    .flatten()
                {
                    None => {
                        gap(&mut out, "history_unavailable", &id, Some(hash.clone()));
                        "unknown"
                    }
                    Some(old) => {
                        if fingerprint(&old, &s.subject.target).as_ref()
                            != Ok(&s.subject.fingerprint)
                        {
                            gap(&mut out, "ownership_unknown", &id, Some(hash));
                            continue;
                        }
                        if row
                            .task
                            .as_ref()
                            .and_then(|t| fingerprint(t, &s.subject.target).ok())
                            .as_ref()
                            == Some(&s.subject.fingerprint)
                        {
                            "current"
                        } else {
                            "changed"
                        }
                    }
                };
                out.facts.insert(
                    hash,
                    Fact {
                        owner: id.clone(),
                        state,
                        statement: s,
                    },
                );
            }
            lines.push(canonical(&json!([owner, id, row.revision, pairs]))?);
            pins.push(RecordPin {
                task: owner,
                physical_id: id,
                revision: row.revision,
                attachments,
            });
        }
        lines.sort();
        let mut data = vec![];
        for line in lines {
            data.extend(line);
            data.push(b'\n');
        }
        if c.commit.is_none() {
            out.warnings
                .push(format!("No matching records commit for {}", c.prefix));
        }
        out.projects.insert(
            c.prefix.clone(),
            ProjectSummary {
                prefix: c.prefix,
                captured_at: c.at,
                record_count: pins.len(),
                digest: digest(&data),
                commit: c.commit,
                pins,
            },
        );
    }
    Ok(out)
}
