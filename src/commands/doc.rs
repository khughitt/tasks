use super::Ctx;
use crate::attachments::blob::{self, cache::CHUNK_BYTES};
use crate::error::{Error, Result};
use crate::output::{DocOut, Output, RawStreamOut};
use crate::refs::{Location, Presence};
use crate::resolve::{DocKind, Fetch, Resolver};
use std::io::{Read, Seek, SeekFrom};

pub enum DocTarget {
    Plan,
    Spec,
    Ref(String),
}

pub fn run(mut ctx: Ctx, id: String, target: DocTarget, fetch: Fetch) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let claims = crate::claims::ClaimSnapshot::load(std::iter::once(ctx.project.prefix.as_str()))?;
    let (recorded, task, _) = super::show::read_record(&mut ctx, &id, &claims)?;
    let project = recorded.as_ref().unwrap_or(&ctx.project);
    let mut resolver = Resolver::new(project, &ctx.registry, &ctx.host);
    resolver.set_fetch(fetch);
    let body = match target {
        DocTarget::Ref(handle) => {
            let entry = task
                .refs
                .iter()
                .find(|entry| entry.handle == handle)
                .ok_or_else(|| {
                    Error::DocNotFound(format!("{} has no reference {handle}", task.id))
                })?;
            if let Location::Attachment(name) = crate::refs::location(&entry.reference)? {
                crate::refs::refuse_member(project, &task, name)?;
                if let Some(decl) = blob::effective_declaration(&task, name)? {
                    let allow_fetch = fetch == Fetch::Allowed;
                    let mut obj =
                        super::export::open_or_fetch_verified_blob(&ctx, &decl, allow_fetch)?;
                    validate_utf8_stream(&mut obj.file, name)?;
                    ctx.warnings.extend(resolver.take_warnings());
                    return Ok(Output::RawStream(RawStreamOut {
                        obj,
                        warnings: ctx.warnings,
                    }));
                }
            }
            if let Location::Attachment(name) = crate::refs::location(&entry.reference)?
                && matches!(
                    crate::multipart::audit::declarations(&task).get(name),
                    Some(crate::multipart::audit::DeclState::Live(_))
                )
            {
                String::from_utf8(crate::multipart::audit::rebuild(
                    project, &task, name, None,
                )?)
                .map_err(|_| Error::RefNotText(format!("{name} is not UTF-8 text")))?
            } else if matches!(crate::refs::location(&entry.reference)?, Location::External) {
                resolver.read_external(&entry.reference)?.required()?.body
            } else {
                let path = match crate::refs::present(&resolver, project, &task, entry)? {
                    Presence::Here(path) => path,
                    Presence::Main { root, path } => {
                        resolver.note_main_entry(&handle, &entry.reference, &root);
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
                String::from_utf8(std::fs::read(&path)?).map_err(|_| {
                    Error::RefNotText(format!("{} is not UTF-8 text", path.display()))
                })?
            }
        }
        DocTarget::Plan | DocTarget::Spec => {
            let kind = if matches!(target, DocTarget::Plan) {
                DocKind::Plan
            } else {
                DocKind::Spec
            };
            let value = match kind {
                DocKind::Plan => task.plan.as_deref(),
                DocKind::Spec => task.spec.as_deref(),
            }
            .ok_or_else(|| {
                Error::DocNotFound(format!("{} has no {} link", task.id, kind.name()))
            })?;
            resolver.read(kind, value)?.required()?.body
        }
    };
    ctx.warnings.extend(resolver.take_warnings());
    Ok(Output::Doc(DocOut {
        body,
        warnings: ctx.warnings,
    }))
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
