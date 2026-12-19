//! `tasks docs`: the working documents under each project's records, with the tasks that
//! link them (docs/project-operations.md).
//!
//! A project's working documents include flat specs, plans and notes, subject pages
//! and dated task records. Read them from its records directory: the project root for an
//! in-tree project, the overlay for a linked one, `<records>/<prefix>` for a detached
//! one. Reference documents a detached project keeps in its code tree are not working
//! documents and are not listed. Listing never fetches, and never reads a task's links
//! beyond comparing the stored value with the document's path.

use super::ReadCtx;
use crate::error::{Error, Result};
use crate::filter::TextQuery;
use crate::model::{Task, TaskId};
use crate::output::{DocLink, DocRow, DocsOut, Output};
use crate::repo::{Project, is_iso_date};
use crate::scope::Scope;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Where briefs, handoffs and other notes live; specs and plans follow the project's
/// configured directories.
const NOTES_DIR: &str = "docs/notes";
const GENES: &str = "docs/entities/gene";
const DATASETS: &str = "docs/entities/dataset";
const PROCESS: &str = "docs/process";
const COVERAGE: &str = "Report and review filters cover dated files in docs/process/. Older reports and reviews in docs/notes/ are listed under note. Include --kind note to see those candidates too.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Spec,
    Plan,
    Brief,
    Handoff,
    Note,
    Gene,
    Dataset,
    Guide,
    Report,
    Review,
    Decision,
    Receipt,
    Ledger,
    Retro,
}

impl Kind {
    pub const ALL: [Kind; 14] = [
        Kind::Spec,
        Kind::Plan,
        Kind::Brief,
        Kind::Handoff,
        Kind::Note,
        Kind::Gene,
        Kind::Dataset,
        Kind::Guide,
        Kind::Report,
        Kind::Review,
        Kind::Decision,
        Kind::Receipt,
        Kind::Ledger,
        Kind::Retro,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Spec => "spec",
            Kind::Plan => "plan",
            Kind::Brief => "brief",
            Kind::Handoff => "handoff",
            Kind::Note => "note",
            Kind::Gene => "gene",
            Kind::Dataset => "dataset",
            Kind::Guide => "guide",
            Kind::Report => "report",
            Kind::Review => "review",
            Kind::Decision => "decision",
            Kind::Receipt => "receipt",
            Kind::Ledger => "ledger",
            Kind::Retro => "retro",
        }
    }

    pub fn parse(value: &str) -> Result<Kind> {
        Kind::ALL
            .into_iter()
            .find(|kind| kind.as_str() == value)
            .ok_or_else(|| {
                Error::Validation(format!(
                    "unknown document kind {value:?}; expected one of {}",
                    Kind::ALL.map(Kind::as_str).join(", ")
                ))
            })
    }

    /// A file in the notes directory takes its kind from its name.
    fn of_note(file: &str) -> Kind {
        if file.ends_with("-brief.md") {
            Kind::Brief
        } else if file.ends_with("-handoff.md") {
            Kind::Handoff
        } else {
            Kind::Note
        }
    }
}

pub fn run(ctx: ReadCtx, kinds: &[String], text: Option<TextQuery>) -> Result<Output> {
    let kinds = kinds
        .iter()
        .map(|kind| Kind::parse(kind))
        .collect::<Result<Vec<_>>>()?;
    let mut warnings = ctx.warnings;
    if kinds
        .iter()
        .any(|kind| matches!(kind, Kind::Report | Kind::Review))
    {
        warnings.push(COVERAGE.into());
    }
    let mut docs = Vec::new();
    for (project, mut tasks) in ctx.scope.scan_each()? {
        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        for (path, kind) in documents(project, &mut warnings)? {
            if !kinds.is_empty() && !kinds.contains(&kind) {
                continue;
            }
            let file = project.records.join(&path);
            let stem = file
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or(&path)
                .to_string();
            let bytes = std::fs::read(&file).map_err(io_at(&file))?;
            let (title, body) = match String::from_utf8(bytes) {
                Ok(body) => (title_of(&body).unwrap_or_else(|| stem.clone()), Some(body)),
                Err(_) => {
                    let fate = if text.is_some() {
                        "not listed, since --search cannot match it"
                    } else {
                        "listed under its file name"
                    };
                    warnings.push(format!(
                        "{}: {path} is not UTF-8 text; {fate}",
                        project.prefix
                    ));
                    (stem.clone(), None)
                }
            };
            if let Some(text) = &text
                && !body.as_deref().is_some_and(|body| {
                    text.matches_text(&title, body) || text.matches_field(&stem)
                })
            {
                continue;
            }
            docs.push(DocRow {
                project: project.prefix.clone(),
                kind: kind.as_str(),
                tasks: links(&tasks, &path),
                file: file.to_string_lossy().into_owned(),
                path,
                title,
            });
        }
    }
    Ok(Output::Docs(DocsOut {
        docs,
        warnings,
        wide: matches!(ctx.scope, Scope::All { .. }),
    }))
}

fn digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit())
}

fn slug(value: &str) -> bool {
    value.split('-').all(|word| {
        !word.is_empty()
            && word
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    })
}

fn accession(name: &str) -> bool {
    name.strip_prefix("geo-gse").is_some_and(digits)
}

/// Classify by the stored path alone. The checker owns the document contents and owner ref.
fn typed_kind(path: &str) -> Option<Kind> {
    let (dir, file) = path.rsplit_once('/')?;
    let name = file.strip_suffix(".md")?;
    match dir {
        GENES if name == "index" => Some(Kind::Guide),
        GENES => {
            let (symbol, id) = name.rsplit_once("-hgnc-")?;
            (slug(symbol) && digits(id)).then_some(Kind::Gene)
        }
        PROCESS => {
            let (day, rest) = name.split_at_checked(10)?;
            if !is_iso_date(day) {
                return None;
            }
            let mut parts = rest.strip_prefix('-')?.splitn(4, '-');
            let kind = Kind::parse(parts.next()?).ok()?;
            let (prefix, hex, topic) = (parts.next()?, parts.next()?, parts.next()?);
            TaskId::parse(&format!("{prefix}-{hex}")).ok()?;
            (slug(topic)
                && matches!(
                    kind,
                    Kind::Brief
                        | Kind::Handoff
                        | Kind::Report
                        | Kind::Review
                        | Kind::Decision
                        | Kind::Receipt
                        | Kind::Ledger
                        | Kind::Retro
                ))
            .then_some(kind)
        }
        _ => {
            let (parent, series) = dir.rsplit_once('/')?;
            (parent == DATASETS && accession(series) && slug(name)).then_some(Kind::Dataset)
        }
    }
}

fn typed_dir(dir: &str) -> bool {
    let path = Path::new(dir);
    path.starts_with("docs/entities") || path.starts_with(PROCESS)
}

/// Keep existing aliases in flat roots when their targets stay in records.
fn local_alias(root: &Path, path: &Path) -> Result<bool> {
    let target = path.canonicalize().map_err(io_at(path))?;
    Ok(target.starts_with(root.canonicalize().map_err(io_at(root))?))
}

/// Each root is a normalized relative path. Reject links in typed paths even
/// when a configured spec or plan root overlaps a subject directory.
fn directory(root: &Path, dir: &str) -> Result<Option<PathBuf>> {
    let mut path = root.to_path_buf();
    for component in dir.split('/') {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => {}
            Ok(meta)
                if meta.is_symlink()
                    && !typed_dir(dir)
                    && path.exists()
                    && local_alias(root, &path)?
                    && path.is_dir() => {}
            Ok(_) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(io_at(&path)(e)),
        }
    }
    Ok(Some(path))
}

/// Visit only flat configured roots, notes, the two fixed v1 directories and one
/// level of GEO series. First match wins. BTreeMap keeps the original path order.
fn documents(project: &Project, warnings: &mut Vec<String>) -> Result<BTreeMap<String, Kind>> {
    let mut found = BTreeMap::new();
    let mut dirs: Vec<_> = project
        .spec_dirs
        .iter()
        .map(|d| (d.clone(), Some(Kind::Spec)))
        .chain(
            project
                .plan_dirs
                .iter()
                .map(|d| (d.clone(), Some(Kind::Plan))),
        )
        .chain([NOTES_DIR, GENES, PROCESS].map(|d| (d.to_owned(), None)))
        .collect();
    if let Some(root) = directory(&project.records, DATASETS)? {
        for entry in std::fs::read_dir(&root).map_err(io_at(&root))? {
            let entry = entry.map_err(io_at(&root))?;
            if let Some(series) = entry.file_name().to_str()
                && accession(series)
            {
                dirs.push((format!("{DATASETS}/{series}"), None));
            }
        }
    }
    for (dir, configured) in dirs {
        let Some(root) = directory(&project.records, &dir)? else {
            continue;
        };
        for entry in std::fs::read_dir(&root).map_err(io_at(&root))? {
            let entry = entry.map_err(io_at(&root))?;
            let name = entry.file_name();
            let Some(file) = name.to_str().filter(|s| s.ends_with(".md")) else {
                continue;
            };
            let path = format!("{dir}/{file}");
            let kind = match configured {
                Some(kind) => kind,
                None if dir == NOTES_DIR => Kind::of_note(file),
                None => match typed_kind(&path) {
                    Some(kind) => kind,
                    None => continue,
                },
            };
            let file_type = entry.file_type().map_err(io_at(&entry.path()))?;
            if file_type.is_symlink() && !entry.path().exists() {
                let line = format!(
                    "{}: {path} is a symlink to nothing; not listed",
                    project.prefix
                );
                if !warnings.contains(&line) {
                    warnings.push(line);
                }
            }
            if file_type.is_file()
                || (file_type.is_symlink()
                    && !typed_dir(&dir)
                    && entry.path().exists()
                    && local_alias(&project.records, &entry.path())?
                    && entry.path().is_file())
            {
                found.entry(path).or_insert(kind);
            }
        }
    }
    Ok(found)
}

/// An io error that names the path it happened at, so a failure in one of many projects
/// says which file to fix.
fn io_at(path: &Path) -> impl Fn(std::io::Error) -> Error + '_ {
    move |error| Error::Io(format!("{}: {error}", path.display()))
}

/// The first level-one ATX heading's text.
fn title_of(body: &str) -> Option<String> {
    body.lines()
        .find_map(|line| line.strip_prefix("# "))
        .map(|title| title.trim().to_string())
        .filter(|title| !title.is_empty())
}

/// The tasks whose `spec`, `plan` or a `--ref` entry stores exactly `path`, in the order
/// of `tasks` (sorted by id), then spec, plan and refs in entry order.
fn links(tasks: &[Task], path: &str) -> Vec<DocLink> {
    let mut links = Vec::new();
    for task in tasks {
        let link = |via, handle| DocLink {
            id: task.id.to_string(),
            status: task.status.as_str().to_string(),
            via,
            handle,
        };
        if task.spec.as_deref() == Some(path) {
            links.push(link("spec", None));
        }
        if task.plan.as_deref() == Some(path) {
            links.push(link("plan", None));
        }
        for entry in task.refs.iter().filter(|entry| entry.reference == path) {
            links.push(link("ref", Some(entry.handle.clone())));
        }
    }
    links
}
