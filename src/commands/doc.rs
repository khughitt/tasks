use super::Ctx;
use crate::attachments::blob::{self, cache::CHUNK_BYTES};
use crate::error::{Error, Result};
use crate::model::{Ref, Relation, Task};
use crate::output::{DocListOut, DocOut, InventoryRow, Origin, Output, RawStreamOut, RowLocation};
use crate::refs::{Location, Presence};
use crate::repo::Project;
use crate::resolve::{DocKind, Fetch, Resolver};
use std::io::{Read, Seek, SeekFrom};

pub enum DocTarget {
    /// No target: the task's document inventory.
    List,
    Plan,
    Spec,
    /// `ref:<handle>`: a declared reference, nothing else.
    Ref(String),
    /// `files:<name>`: an attachment, nothing else.
    File(String),
    /// A bare name: the spec or plan link it names, a reference handle or an attachment.
    Name(String),
}

impl DocTarget {
    pub fn parse(target: String) -> Self {
        if let Some(handle) = target.strip_prefix("ref:") {
            Self::Ref(handle.to_string())
        } else if let Some(name) = target.strip_prefix("files:") {
            Self::File(name.to_string())
        } else {
            Self::Name(target)
        }
    }
}

/// One document a name can reach, and the qualified form that reaches only it.
enum Found<'a> {
    Link(DocKind),
    Ref(&'a Ref),
    File(&'a str),
}

impl Found<'_> {
    fn form(&self) -> String {
        match self {
            Found::Link(kind) => format!("--{}", kind.name()),
            Found::Ref(entry) => format!("ref:{}", entry.handle),
            Found::File(name) => format!("files:{name}"),
        }
    }
}

pub fn run(mut ctx: Ctx, id: String, target: DocTarget, fetch: Fetch) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let claims = crate::claims::ClaimSnapshot::load(std::iter::once(ctx.project.prefix.as_str()))?;
    let (recorded, task, _) = super::show::read_record(&mut ctx, &id, &claims)?;
    let project = recorded.as_ref().unwrap_or(&ctx.project);
    let mut resolver = Resolver::new(project, &ctx.registry, &ctx.host);
    resolver.set_fetch(fetch);
    let found = match &target {
        DocTarget::List => {
            let step_found =
                super::show::step_found(&mut resolver, project, &task, &mut ctx.warnings)?;
            let inventory = crate::inventory::build(
                &resolver,
                project,
                &task,
                step_found,
                fetch,
                &mut ctx.warnings,
            )?;
            ctx.warnings.extend(resolver.take_warnings());
            return Ok(Output::DocList(DocListOut {
                id: task.id.to_string(),
                inventory,
                warnings: ctx.warnings,
            }));
        }
        DocTarget::Plan => Found::Link(DocKind::Plan),
        DocTarget::Spec => Found::Link(DocKind::Spec),
        DocTarget::Ref(handle) => Found::Ref(
            task.refs
                .iter()
                .find(|entry| entry.handle == *handle)
                .ok_or_else(|| {
                    Error::DocNotFound(format!("{} has no reference {handle}", task.id))
                })?,
        ),
        DocTarget::File(name) => {
            if !is_attached(&task, name) {
                return Err(Error::DocNotFound(format!(
                    "{} has no attachment {name}",
                    task.id
                )));
            }
            Found::File(name)
        }
        DocTarget::Name(name) => resolve_name(&resolver, project, &task, name)?,
    };
    let entry;
    let body = match found {
        Found::Link(kind) => {
            let value = match kind {
                DocKind::Plan => task.plan.as_deref(),
                DocKind::Spec => task.spec.as_deref(),
            }
            .ok_or_else(|| {
                Error::DocNotFound(format!("{} has no {} link", task.id, kind.name()))
            })?;
            Body::Text(resolver.read(kind, value)?.required()?.body)
        }
        Found::Ref(declared) => read_entry(&ctx, &mut resolver, project, &task, declared, fetch)?,
        Found::File(name) => {
            entry = attachment_entry(name);
            read_entry(&ctx, &mut resolver, project, &task, &entry, fetch)?
        }
    };
    let body = match body {
        Body::Text(body) => body,
        Body::Stream(obj) => {
            ctx.warnings.extend(resolver.take_warnings());
            return Ok(Output::RawStream(RawStreamOut {
                obj,
                warnings: ctx.warnings,
            }));
        }
    };
    ctx.warnings.extend(resolver.take_warnings());
    Ok(Output::Doc(DocOut {
        body,
        warnings: ctx.warnings,
    }))
}

/// The one document a bare name reaches. Two ways to the same document are one match;
/// two different documents refuse as `ambiguous`, naming the form that selects each.
fn resolve_name<'a>(
    resolver: &Resolver,
    project: &Project,
    task: &'a Task,
    name: &'a str,
) -> Result<Found<'a>> {
    let mut found = Vec::new();
    for (link, kind) in [(&task.spec, DocKind::Spec), (&task.plan, DocKind::Plan)] {
        if link.is_some() && name == kind.name() {
            found.push(Found::Link(kind));
        }
    }
    if let Some(entry) = task.refs.iter().find(|entry| entry.handle == name) {
        found.push(Found::Ref(entry));
    }
    if is_attached(task, name) {
        found.push(Found::File(name));
    }
    if found.len() > 1 {
        // The inventory already settles which links and entries reach the same target.
        let rows = crate::inventory::build(
            resolver,
            project,
            task,
            None,
            Fetch::Disabled,
            &mut Vec::new(),
        )?;
        let mut keys: Vec<String> = Vec::new();
        let mut distinct = Vec::new();
        for candidate in found {
            let key = target_key(&rows, &candidate);
            if !keys.contains(&key) {
                keys.push(key);
                distinct.push(candidate);
            }
        }
        found = distinct;
    }
    match found.len() {
        0 => Err(Error::DocNotFound(format!(
            "{id} has no document {name}; `tasks doc {id}` lists its documents",
            id = task.id
        ))),
        1 => Ok(found.remove(0)),
        _ => Err(Error::Ambiguous(format!(
            "{name} names {} documents of {}: {}; name one with its form",
            found.len(),
            task.id,
            found
                .iter()
                .map(|candidate| {
                    let target = match candidate {
                        Found::Link(DocKind::Spec) => task.spec.clone().unwrap_or_default(),
                        Found::Link(DocKind::Plan) => task.plan.clone().unwrap_or_default(),
                        Found::Ref(entry) => entry.reference.clone(),
                        Found::File(name) => format!("files:{name}"),
                    };
                    format!("`{}` ({target})", candidate.form())
                })
                .collect::<Vec<_>>()
                .join(", ")
        ))),
    }
}

/// What a candidate resolves to: an attachment by its reference, an external document
/// by its reference, a local one by its resolved path.
fn target_key(rows: &[InventoryRow], candidate: &Found) -> String {
    let row = match candidate {
        Found::File(name) => return format!("files:{name}"),
        Found::Link(DocKind::Spec) => rows.iter().find(|row| row.origin == Origin::Spec),
        Found::Link(DocKind::Plan) => rows.iter().find(|row| row.origin == Origin::Plan),
        // An entry that agrees with a link is merged into the link's row, which keeps only
        // one handle; such an entry shares that row's reference.
        Found::Ref(entry) => rows
            .iter()
            .find(|row| row.handle.as_deref() == Some(entry.handle.as_str()))
            .or_else(|| {
                rows.iter().find(|row| {
                    matches!(row.origin, Origin::Spec | Origin::Plan)
                        && row.reference == entry.reference
                })
            }),
    }
    .expect("every link and declared entry has its own row or shares its link's");
    if row.reference.starts_with("files:") || row.location == RowLocation::External {
        row.reference.clone()
    } else {
        row.path.clone().unwrap_or_else(|| row.reference.clone())
    }
}

fn is_attached(task: &Task, name: &str) -> bool {
    crate::attachments::ledger(task).get(name) == Some(&crate::attachments::Ledger::Attached)
        || blob::live_declarations(task).contains_key(name)
        || matches!(
            crate::multipart::audit::declarations(task).get(name),
            Some(crate::multipart::audit::DeclState::Live(_))
        )
}

/// An undeclared attachment read as if a reference named it.
fn attachment_entry(name: &str) -> Ref {
    Ref {
        handle: name.to_string(),
        relation: Relation::Context,
        required: false,
        kind: None,
        reference: format!("files:{name}"),
        description: None,
    }
}

enum Body {
    Text(String),
    Stream(crate::attachments::blob::cache::VerifiedCacheObject),
}

fn read_entry(
    ctx: &Ctx,
    resolver: &mut Resolver,
    project: &Project,
    task: &Task,
    entry: &Ref,
    fetch: Fetch,
) -> Result<Body> {
    let handle = &entry.handle;
    if let Location::Attachment(name) = crate::refs::location(&entry.reference)? {
        crate::refs::refuse_member(project, task, name)?;
        if let Some(decl) = blob::effective_declaration(task, name)? {
            let allow_fetch = fetch == Fetch::Allowed;
            let mut obj = super::export::open_or_fetch_verified_blob(ctx, &decl, allow_fetch)?;
            validate_utf8_stream(&mut obj.file, name)?;
            return Ok(Body::Stream(obj));
        }
    }
    let body = if let Location::Attachment(name) = crate::refs::location(&entry.reference)?
        && matches!(
            crate::multipart::audit::declarations(task).get(name),
            Some(crate::multipart::audit::DeclState::Live(_))
        ) {
        String::from_utf8(crate::multipart::audit::rebuild(project, task, name, None)?)
            .map_err(|_| Error::RefNotText(format!("{name} is not UTF-8 text")))?
    } else if matches!(crate::refs::location(&entry.reference)?, Location::External) {
        resolver.read_external(&entry.reference)?.required()?.body
    } else {
        let path = match crate::refs::present(resolver, project, task, entry)? {
            Presence::Here(path) => path,
            Presence::Main { root, path } => {
                resolver.note_main_entry(handle, &entry.reference, &root);
                path
            }
            Presence::Blob { .. } => {
                unreachable!("live blob attachments are handled before refs::present")
            }
            Presence::Absent(_) => {
                return Err(Error::DocNotFound(format!(
                    "{} reference {handle} {} does not exist yet",
                    task.id, entry.reference
                )));
            }
            Presence::Special(path) => {
                crate::resolve::refuse_special(&path)?;
                path
            }
            Presence::Unsafe { detail, .. } => return Err(Error::AttachmentUnsafe(detail)),
        };
        if path.is_dir() {
            return Err(Error::RefNotText(format!(
                "{} is a directory",
                path.display()
            )));
        }
        String::from_utf8(std::fs::read(&path)?)
            .map_err(|_| Error::RefNotText(format!("{} is not UTF-8 text", path.display())))?
    };
    Ok(Body::Text(body))
}

/// Validates UTF-8 across chunk boundaries before emitting the first document byte,
/// then rewinds `file` to offset 0 for streaming output.
fn validate_utf8_stream(file: &mut std::fs::File, name: &str) -> Result<()> {
    file.seek(SeekFrom::Start(0))?;
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut carry: Vec<u8> = Vec::new();
    let mut combined: Vec<u8> = Vec::new();
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            if !carry.is_empty() {
                return Err(Error::RefNotText(format!("{name} is not UTF-8 text")));
            }
            break;
        }
        combined.clear();
        combined.extend_from_slice(&carry);
        combined.extend_from_slice(&buf[..n]);
        carry.clear();
        match std::str::from_utf8(&combined) {
            Ok(_) => {}
            Err(err) => {
                if err.error_len().is_some() {
                    return Err(Error::RefNotText(format!("{name} is not UTF-8 text")));
                }
                carry.extend_from_slice(&combined[err.valid_up_to()..]);
            }
        }
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(())
}
