//! Guard writes on both sides of stdin and foreign project reads.
use super::{Ctx, Writer, attach, load_at_revision, open_id_write_ctx, owner_name, start_dir};
use crate::{
    attachments::{self, EntryState},
    cli::WriteRevisions,
    config::HostConfig,
    error::{Error, Result},
    intent::{
        Failure, RecordRequest,
        admission::prepare,
        capture::{self, Resolved},
        history::Local,
    },
    model::{HarnessProvenance, Task},
    scope::Scope,
};
use serde_json::{Value, json};
use std::{io::Read, path::Path, sync::Arc};

const REQUEST_LIMIT: u64 = 2 * 1024 * 1024;
fn input(reader: impl Read) -> Result<Vec<u8>> {
    attachments::read_capped(reader, REQUEST_LIMIT, "intent request")
        .map_err(|_| Failure::Input.into())
}
fn native() -> Result<HarnessProvenance> {
    let stamp = crate::provenance::resolve_from(|name| std::env::var_os(name))
        .ok()
        .flatten()
        .ok_or(Failure::Author)?;
    crate::provenance::validate(&stamp).map_err(|_| Failure::Author)?;
    Ok(stamp)
}
fn locked(
    dir: Option<&Path>,
    host: Arc<HostConfig>,
    id: &str,
    revisions: &WriteRevisions,
) -> Result<(Ctx, Task, HarnessProvenance)> {
    let mut ctx = open_id_write_ctx(dir, id, host)?;
    super::reject_pending_operations(Some(&ctx.project.records), &ctx.project.prefix)?;
    let t = load_at_revision(&mut ctx, id, Writer::Command, revisions)?;
    attachments::check_storage(&ctx.project, &t.id)?;
    Ok((ctx, t, native()?))
}

pub(super) fn record(
    dir: Option<&Path>,
    host: Arc<HostConfig>,
    id: &str,
    revision: String,
    terminal: bool,
    reader: impl Read,
) -> Result<Value> {
    if terminal {
        return Err(Failure::Input.into());
    }
    let revisions = WriteRevisions {
        expect_task_revision: Some(revision.clone()),
        ..Default::default()
    };
    let (first, t, author) = locked(dir, host.clone(), id, &revisions)?;
    let owner = t.id;
    let records = first.project.records;
    let registry = first.registry;
    drop(first.lock);
    drop(first.commit_lock);
    let request = RecordRequest::parse(&input(reader)?)?;
    let links = request.needs_references();
    // A hash has no project hint. Freeze foreign inputs without any owner lock.
    let mut snapshots = vec![];
    if links {
        let (wide, _) = Scope::open_all_with_retired(&registry, &start_dir(dir)?)?;
        for project in wide.projects() {
            if project.prefix != owner.prefix {
                snapshots.push(capture::capture(project)?);
            }
        }
    }
    let (mut ctx, mut task, now) = locked(dir, host, id, &revisions)?;
    if now != author {
        return Err(Failure::Author.into());
    }
    if task.id != owner || ctx.project.records != records {
        return Err(Failure::Subject.into());
    }
    let refs = if links {
        if registry.projects != ctx.registry.projects
            || registry.records != ctx.registry.records
            || registry.aliases != ctx.registry.aliases
            || registry.displaced != ctx.registry.displaced
        {
            return Err(Failure::Snapshot.into());
        }
        snapshots.push(capture::capture(&ctx.project)?);
        capture::finalize(snapshots, &registry)?
    } else {
        Resolved::default()
    };
    let raw = ctx.project.read_raw(&owner)?;
    if crate::history::sha256(raw.as_bytes()) != revision {
        return Err(Error::TaskRevisionMismatch(owner.to_string()));
    }
    let pin = Local::open(&ctx.project)
        .ok_or(Failure::Subject)?
        .pin(&owner, &raw)?;
    let prepared = prepare(request, &task, pin, &author.harness_session, &refs)?;
    if prepared.bytes.len() as u64 > ctx.project.attachments_max_bytes {
        return Err(Error::AttachmentTooLarge(
            "Citation exceeds ordinary attachment cap".into(),
        ));
    }
    let by = owner_name(&ctx.project)?;
    let name = prepared.file;
    attachments::validate_name(&name)?;
    let path = attachments::task_dir(&ctx.project, &owner).join(&name);
    match attachments::entry_state(&path)? {
        EntryState::Absent => (),
        EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        EntryState::File(_) => {
            return Err(Error::AttachmentExists(format!(
                "{owner} already has {name}"
            )));
        }
    }
    let ordinary = attach::prepare_ordinary(
        &ctx,
        &mut task,
        &by,
        vec![(name.clone(), prepared.bytes, None)],
    )?;
    super::append_stamped_note(&mut ctx, &mut task, &by, &prepared.hash)?;
    if task.notes.last().and_then(|n| n.provenance.as_ref()) != Some(&author) {
        return Err(Failure::Author.into());
    }
    attach::publish_ordinary(&mut ctx, &mut task, ordinary)?;
    super::finish(&mut ctx);
    Ok(
        json!({"statement_hash":prepared.hash,"subject":prepared.subject,"file":name,"warnings":ctx.warnings}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Never;
    impl Read for Never {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("consumed terminal")
        }
    }
    #[test]
    fn intent_write_terminal_and_limit() {
        let err = record(
            None,
            Arc::default(),
            "demo-000001",
            "0".repeat(64),
            true,
            Never,
        )
        .unwrap_err();
        assert_eq!(err.kind(), "intent_input");
        let mut bytes = std::io::repeat(b'x').take(REQUEST_LIMIT + 2);
        assert_eq!(input(&mut bytes).unwrap_err().kind(), "intent_input");
        assert_eq!(bytes.limit(), 1);
        assert_eq!(input(bytes).unwrap(), b"x");
    }
}
