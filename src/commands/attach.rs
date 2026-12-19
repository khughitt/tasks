use super::{Ctx, Writer, append_note, load, load_at_revision, owner_name, save};
use crate::attachments::blob::{
    self, BlobDeclaration,
    cache::{self, StagedBlobPending, UnlockedStagedInput, VerifiedCacheObject},
    remote::RcloneClient,
};
use crate::attachments::{self, EntryState, Ledger};
use crate::error::{Error, Result};
use crate::multipart::{
    self,
    audit::DeclState,
    catalog::{Catalog, CatalogPart},
    content::sha256_hex,
    declaration::Declaration,
    git_objects::Revision,
    publication::{self, Publication},
};
use crate::output::{AttachOut, BlobInfo, DetachOut, FileInfo, MultipartOut, Output};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

enum Source {
    Paths(Vec<PathBuf>),
    Stdin,
    Clipboard,
}

impl Source {
    fn from_args(sources: Vec<String>, clipboard: bool) -> Result<Source> {
        match (sources.as_slice(), clipboard) {
            ([], true) => Ok(Source::Clipboard),
            ([source], false) if source == "-" => Ok(Source::Stdin),
            (paths, false) if !paths.is_empty() && paths.iter().all(|path| path != "-") => {
                Ok(Source::Paths(paths.iter().map(PathBuf::from).collect()))
            }
            _ => Err(Error::Validation(
                "give one or more paths, a single `-`, or --clipboard".into(),
            )),
        }
    }
}

/// A blank caption would strip to a ledger note with a trailing colon and nothing
/// after it, so it is rejected the way `detach`'s empty `why` already is.
fn validate_caption(caption: &str) -> Result<()> {
    if caption.trim().is_empty() {
        return Err(Error::Validation(
            "attachment caption must not be blank".into(),
        ));
    }
    crate::format::validate_line("attachment caption", caption)
}

fn basename(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(String::from)
        .ok_or_else(|| {
            Error::InvalidAttachmentName(format!(
                "{} has no usable file name; pass --name",
                path.display()
            ))
        })
}

pub fn attach(mut ctx: Ctx, id: String, args: crate::cli::AttachArgs) -> Result<Output> {
    let crate::cli::AttachArgs {
        source,
        clipboard,
        multipart,
        name,
        caption,
        notes,
        stamp,
        revisions,
    } = args;
    let source = Source::from_args(source, clipboard)?;
    let blob_eligible = !multipart
        && !matches!(&source, Source::Clipboard)
        && ctx.project.attachments_store.is_some();
    if blob_eligible {
        return attach_with_blob_support(ctx, id, source, name, caption, notes, stamp, revisions);
    }
    let routing = ctx.routing.clone();
    super::lock_and_revalidate(&mut ctx, &routing)?;
    let mut task = load_at_revision(&mut ctx, &id, Writer::Command, &revisions)?;
    let owner = owner_name(&ctx.project)?;
    let max = if multipart {
        ctx.project
            .multipart
            .max_bytes
            .min(multipart::RECOVERY_MAX_BYTES)
    } else {
        ctx.project.attachments_max_bytes
    };
    if multipart
        && (matches!(&source, Source::Clipboard)
            || matches!(&source, Source::Paths(paths) if paths.len() != 1))
    {
        return Err(Error::Validation(
            "--multipart needs one path or a single - with --name".into(),
        ));
    }
    if multipart && (max == 0 || ctx.project.multipart.max_parts == 0) {
        return Err(Error::MultipartTooLarge(
            "multipart admissions disabled by multipart_max_bytes or multipart_max_parts".into(),
        ));
    }
    // Storage safety comes before any read of the source.
    attachments::check_storage(&ctx.project, &task.id)?;
    // A given --name and the caption are validated before any source read, so a bad
    // one fails without running wl-paste or consuming stdin.
    if let Some(name) = &name {
        attachments::validate_name(name)?;
    }
    if let Some(caption) = &caption {
        validate_caption(caption)?;
    }
    let notes = notes
        .iter()
        .enumerate()
        .map(|(index, note)| {
            super::status::validate_note_line(note, &format!("--note {}", index + 1))
        })
        .collect::<Result<Vec<_>>>()?;
    let sources = match source {
        Source::Paths(paths) => {
            if paths.len() > 1 && name.is_some() {
                return Err(Error::Validation("--name needs a single source".into()));
            }
            let mut sources = Vec::new();
            let mut names = std::collections::HashSet::new();
            for path in paths {
                let name = match &name {
                    Some(name) => name.clone(),
                    None => basename(&path)?,
                };
                attachments::validate_name(&name)?;
                if !names.insert(name.clone()) {
                    return Err(Error::AttachmentExists(format!(
                        "more than one source would be stored as {name}"
                    )));
                }
                let file = std::fs::File::open(&path)
                    .map_err(|error| Error::Io(format!("{}: {error}", path.display())))?;
                let bytes = read_source(file, max, &path.display().to_string(), multipart)
                    .map_err(|error| match error {
                        Error::Io(detail) => Error::Io(format!("{}: {detail}", path.display())),
                        other => other,
                    })?;
                sources.push((name, bytes));
            }
            sources
        }
        Source::Stdin => {
            let name = name.ok_or_else(|| {
                Error::InvalidAttachmentName("an attachment from stdin needs --name".into())
            })?;
            vec![(
                name,
                read_source(std::io::stdin().lock(), max, "stdin", multipart)?,
            )]
        }
        Source::Clipboard => {
            let image = crate::clipboard::read(max)?;
            let name = name.unwrap_or_else(|| {
                crate::clipboard::default_name(&crate::time::now(), image.extension)
            });
            attachments::validate_name(&name)?;
            vec![(name, image.bytes)]
        }
    };
    let (sources, declaration, mut validation) = if multipart {
        let (name, bytes) = sources.into_iter().next().expect("one source checked");
        multipart::names::validate_logical_name(&name)?;
        attachments::refuse_reserved(&ctx.project, &task, &name)?;
        if attachments::ledger(&task).get(&name) == Some(&Ledger::Attached) {
            return Err(Error::AttachmentExists(format!(
                "{} already has {name}",
                task.id
            )));
        }
        let logical_path = attachments::task_dir(&ctx.project, &task.id).join(&name);
        match attachments::entry_state(&logical_path)? {
            EntryState::Absent => {}
            EntryState::File(_) => {
                return Err(Error::AttachmentExists(format!(
                    "{} already holds {name}; detach it or choose another --name",
                    task.id
                )));
            }
            EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        }
        multipart::content::builtin(&name, &bytes)?;
        let validation = publication::validate(&ctx.project, &name, &bytes)?;
        if !validation.passed {
            return Err(Error::MultipartInvalidContent(format!(
                "multipart whole-document validation {}: {}",
                publication::validation_cause(&validation),
                serde_json::to_string(&validation).expect("validation serializes")
            )));
        }
        let ranges = multipart::cut::cut(&bytes, ctx.project.attachments_max_bytes)?;
        let limit = ctx
            .project
            .multipart
            .max_parts
            .min(multipart::RECOVERY_MAX_PARTS);
        if ranges.len() > limit {
            return Err(Error::MultipartTooLarge(format!(
                "{} parts exceeds [attachments] multipart_max_parts = {limit}",
                ranges.len()
            )));
        }
        let parts: Vec<_> = ranges
            .iter()
            .enumerate()
            .map(|(index, range)| CatalogPart {
                name: multipart::names::part_name(&name, index + 1),
                bytes: range.len() as u64,
                sha256: sha256_hex(&bytes[range.clone()]),
            })
            .collect();
        let catalog = Catalog {
            name: name.clone(),
            bytes: bytes.len() as u64,
            sha256: sha256_hex(&bytes),
            parts,
        };
        let catalog_bytes = catalog.to_bytes();
        if catalog_bytes.len() as u64 > ctx.project.attachments_max_bytes {
            return Err(Error::AttachmentTooLarge(format!(
                "multipart catalog exceeds [attachments] max_bytes = {}",
                ctx.project.attachments_max_bytes
            )));
        }
        let declaration = Declaration {
            name: name.clone(),
            bytes: bytes.len() as u64,
            parts: ranges.len(),
            sha256: catalog.sha256,
            catalog_sha256: sha256_hex(&catalog_bytes),
            caption: caption.clone(),
        };
        let expected = multipart::names::member_names(&name, ranges.len());
        for (member, state) in attachments::ledger(&task) {
            if state == Ledger::Attached {
                refuse_extra_member(&name, &expected, &member)?;
            }
        }
        if attachments::check_storage(&ctx.project, &task.id)? {
            for entry in std::fs::read_dir(attachments::task_dir(&ctx.project, &task.id))? {
                if let Some(member) = entry?.file_name().to_str() {
                    refuse_extra_member(&name, &expected, member)?;
                }
            }
        }
        let mut sources: Vec<_> = ranges
            .iter()
            .enumerate()
            .map(|(index, range)| {
                (
                    multipart::names::part_name(&name, index + 1),
                    bytes[range.clone()].to_vec(),
                    Some(format!("part {}/{} of {name}", index + 1, ranges.len())),
                )
            })
            .collect();
        sources.push((
            multipart::names::catalog_name(&name),
            catalog_bytes,
            Some(format!("catalog of {name}")),
        ));
        (sources, Some(declaration), Some(validation))
    } else {
        (
            sources
                .into_iter()
                .map(|(name, bytes)| (name, bytes, caption.clone()))
                .collect(),
            None,
            None,
        )
    };
    let prepared = prepare_ordinary(&ctx, &mut task, &owner, sources)?;
    if let Some(declaration) = &declaration {
        append_note(&mut task, &owner, &declaration.note())?;
        crate::refs::refuse_members(&ctx.project, &task)?;
    }
    if !notes.is_empty() {
        super::status::append_caller_notes(&mut ctx, &mut task, &owner, &notes, stamp)?;
    }
    let files = publish_ordinary(&mut ctx, &mut task, prepared)?;
    let publication = if let Some(declaration) = &declaration {
        let commits = super::finish_report(&mut ctx);
        if let Some(cause) =
            multipart::git_objects::commit_cause(ctx.project.commit_records, &ctx.warnings)
        {
            Some(Publication::local(&task.id, &declaration.name, cause))
        } else if let Some(committed) = commits.into_iter().find(|commit| {
            commit
                .paths
                .contains(&ctx.project.records.join(format!("tasks/{}.md", task.id)))
                && ctx.project.records.starts_with(&commit.toplevel)
        }) {
            let (result, report) = publication::report(
                &ctx.project,
                &task.id,
                &declaration.name,
                committed.commit,
                &mut ctx.warnings,
            );
            validation = report;
            Some(result)
        } else {
            Some(Publication::local(
                &task.id,
                &declaration.name,
                "verify_failed",
            ))
        }
    } else {
        super::finish(&mut ctx);
        None
    };
    let multipart = declaration.as_ref().map(MultipartOut::from);
    Ok(Output::Attach(AttachOut {
        id: task.id.to_string(),
        files,
        blobs: Vec::new(),
        multipart,
        publication,
        validation,
        warnings: ctx.warnings,
    }))
}

pub(super) struct Ordinary {
    pending: Vec<(String, Vec<u8>)>,
    files: Vec<FileInfo>,
}

pub(super) fn prepare_ordinary(
    ctx: &Ctx,
    task: &mut crate::model::Task,
    owner: &str,
    sources: Vec<(String, Vec<u8>, Option<String>)>,
) -> Result<Ordinary> {
    let ledger = attachments::ledger(task);
    let mut pending = Vec::new();
    let mut files = Vec::new();
    for (name, bytes, caption) in sources {
        attachments::refuse_reserved(&ctx.project, task, &name)?;
        let note = attachments::attached_note(&name, bytes.len() as u64, caption.as_deref());
        crate::format::validate_note_text(&note)?;
        let target = attachments::task_dir(&ctx.project, &task.id).join(&name);
        let live = ledger.get(&name) == Some(&Ledger::Attached);
        if live {
            return Err(Error::AttachmentExists(format!(
                "{} already has {name}",
                task.id
            )));
        }
        let write = match attachments::entry_state(&target)? {
            EntryState::Absent => true,
            EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
            EntryState::File(size) => {
                if size != bytes.len() as u64 || std::fs::read(&target)? != bytes {
                    return Err(Error::AttachmentExists(format!(
                        "{} holds an unrecorded {name} with different bytes; detach it or choose another --name",
                        task.id
                    )));
                }
                false // Matching unrecorded bytes from an earlier writer are already in place.
            }
        };
        let size = bytes.len() as u64;
        if write {
            pending.push((name.clone(), bytes));
        }
        files.push(FileInfo {
            name,
            path: target.display().to_string(),
            bytes: size,
            member_of: None,
        });
        append_note(task, owner, &note)?;
    }

    Ok(Ordinary { pending, files })
}

pub(super) fn publish_ordinary(
    ctx: &mut Ctx,
    task: &mut crate::model::Task,
    prepared: Ordinary,
) -> Result<Vec<FileInfo>> {
    let Ordinary { pending, files } = prepared;
    // Identity and the claim store resolve before any write, as for `note`.
    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    super::save_with(ctx, task, |ctx, task| {
        ctx.project.publish_validated_task(
            &ctx.registry,
            task,
            crate::retained::publish::WritePermission::Ordinary,
            |path, raw| {
                attachments::transaction::publish(&ctx.project, &task.id, path, raw, &pending)
            },
        )
    })?;
    for file in &files {
        crate::written::record(&ctx.project.records, Path::new(&file.path));
    }
    super::follow_holder(ctx, &task.id, Some(&me), "the attachments landed");
    Ok(files)
}

enum StagedBatchItem {
    Ordinary { name: String, bytes: Vec<u8> },
    Blob { name: String, sha256: String },
}

fn staged_recovery_summary(
    id: &crate::model::TaskId,
    items: &[StagedBatchItem],
    verified_blobs: &std::collections::BTreeMap<String, VerifiedCacheObject>,
) -> String {
    let mut parts = Vec::new();
    for item in items {
        if let StagedBatchItem::Blob { name, sha256 } = item
            && let Some(obj) = verified_blobs.get(sha256)
        {
            parts.push(format!(
                "{name} ({} bytes, sha256 {}, cache {}); retry: tasks attach {id} {} --name {name}",
                obj.bytes,
                obj.sha256,
                obj.path.display(),
                obj.path.display()
            ));
        }
    }
    parts.join("; ")
}

fn verify_blob_commit(
    project: &crate::repo::Project,
    id: &crate::model::TaskId,
    commit: &str,
    expected_blobs: &[BlobDeclaration],
    expected_files: &[FileInfo],
    expected_notes: &[&str],
) -> Result<()> {
    let revision = Revision::resolve(&project.records, commit)?;
    let published = revision
        .task_at(project, id)?
        .ok_or_else(|| Error::Validation(format!("task {id} missing at commit {commit}")))?;
    let live_blobs = blob::live_declarations(&published);
    for expected in expected_blobs {
        match live_blobs.get(&expected.name) {
            Some(actual) if actual == expected => {}
            _ => {
                return Err(Error::Validation(format!(
                    "committed record at {commit} does not carry expected blob declaration for {}",
                    expected.name
                )));
            }
        }
    }
    let toplevel = crate::record_commit::working_tree(&project.records)
        .map_err(Error::Validation)?
        .ok_or_else(|| Error::Validation("records are outside a Git work tree".into()))?;
    let dir = attachments::task_dir(project, id);
    let relative = dir
        .strip_prefix(toplevel)
        .map_err(|error| Error::Validation(error.to_string()))?;
    for file in expected_files {
        if revision
            .read(&relative.join(&file.name), project.attachments_max_bytes)?
            .is_none()
        {
            return Err(Error::Validation(format!(
                "committed tree at {commit} is missing ordinary attachment {}",
                file.name
            )));
        }
    }
    for note in expected_notes {
        if !published.notes.iter().any(|n| n.text == *note) {
            return Err(Error::Validation(format!(
                "committed record at {commit} is missing caller note {note:?}"
            )));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn attach_with_blob_support(
    mut ctx: Ctx,
    id: String,
    source: Source,
    name: Option<String>,
    caption: Option<String>,
    raw_notes: Vec<String>,
    stamp: bool,
    revisions: crate::cli::WriteRevisions,
) -> Result<Output> {
    // Phase 1 (unlocked): prevalidate, capture preimage, stage inputs, and run remote I/O
    // without holding the records commit/mutation lock.
    super::context::reject_retired(&ctx.registry, &ctx.project)?;
    let preimage_task = load_at_revision(&mut ctx, &id, Writer::Command, &revisions)?;
    let preimage_rev = sha256_hex(ctx.project.read_raw(&preimage_task.id)?.as_bytes());
    let preimage_store = ctx.project.attachments_store.clone();
    let store_id = preimage_store
        .clone()
        .expect("attach_with_blob_support called only when attachments_store is configured");
    let max = ctx.project.attachments_max_bytes;

    attachments::check_storage(&ctx.project, &preimage_task.id)?;
    if let Some(name) = &name {
        attachments::validate_name(name)?;
    }
    if let Some(caption) = &caption {
        validate_caption(caption)?;
    }
    let notes = raw_notes
        .iter()
        .enumerate()
        .map(|(index, note)| {
            super::status::validate_note_line(note, &format!("--note {}", index + 1))
        })
        .collect::<Result<Vec<_>>>()?;

    // Prevalidate names and preimage collisions before staging or remote I/O.
    enum InputPlan {
        Path { name: String, path: PathBuf },
        Stdin { name: String },
    }
    let input_plans = match source {
        Source::Paths(paths) => {
            if paths.len() > 1 && name.is_some() {
                return Err(Error::Validation("--name needs a single source".into()));
            }
            let mut plans = Vec::with_capacity(paths.len());
            let mut seen = std::collections::HashSet::new();
            for path in paths {
                let logical = match &name {
                    Some(n) => n.clone(),
                    None => basename(&path)?,
                };
                attachments::validate_name(&logical)?;
                if !seen.insert(logical.clone()) {
                    return Err(Error::AttachmentExists(format!(
                        "more than one source would be stored as {logical}"
                    )));
                }
                plans.push(InputPlan::Path {
                    name: logical,
                    path,
                });
            }
            plans
        }
        Source::Stdin => {
            let logical = name.ok_or_else(|| {
                Error::InvalidAttachmentName("an attachment from stdin needs --name".into())
            })?;
            attachments::validate_name(&logical)?;
            vec![InputPlan::Stdin { name: logical }]
        }
        Source::Clipboard => unreachable!("clipboard uses ordinary attach path"),
    };

    let preimage_ledger = attachments::ledger(&preimage_task);
    for plan in &input_plans {
        let logical = match plan {
            InputPlan::Path { name, .. } | InputPlan::Stdin { name } => name.as_str(),
        };
        attachments::refuse_reserved(&ctx.project, &preimage_task, logical)?;
        if preimage_ledger.get(logical) == Some(&Ledger::Attached) {
            return Err(Error::AttachmentExists(format!(
                "{} already has {logical}",
                preimage_task.id
            )));
        }
    }

    let host_store_res = ctx.host.blob_store(&store_id).cloned().and_then(|cfg| {
        cfg.validate_cache_outside(&ctx.project)?;
        Ok(cfg)
    });
    let cancel = AtomicBool::new(false);
    let mut staged_items = Vec::with_capacity(input_plans.len());
    // Stage 1a: stage every input without holding any per-digest lock so concurrent multi-blob
    // batches can never hold a lock on one digest while waiting for another in opposite order.
    let mut pending_blobs = std::collections::BTreeMap::<String, StagedBlobPending>::new();

    for plan in input_plans {
        match plan {
            InputPlan::Path { name, path } => match &host_store_res {
                Ok(store_cfg) => {
                    let staged = cache::stage_path_unlocked(
                        &store_cfg.cache_dir,
                        &path,
                        max,
                        &cancel,
                        cache::create_private_staging_file,
                    )
                    .map_err(Error::from)?;
                    match staged {
                        UnlockedStagedInput::Ordinary(bytes) => {
                            staged_items.push(StagedBatchItem::Ordinary { name, bytes });
                        }
                        UnlockedStagedInput::Blob(pending) => {
                            let sha256 = pending.sha256().to_owned();
                            pending_blobs.entry(sha256.clone()).or_insert(pending);
                            staged_items.push(StagedBatchItem::Blob { name, sha256 });
                        }
                    }
                }
                Err(_) => {
                    let file = std::fs::File::open(&path)
                        .map_err(|error| Error::Io(format!("{}: {error}", path.display())))?;
                    match attachments::read_capped(file, max, &path.display().to_string()) {
                        Ok(bytes) => staged_items.push(StagedBatchItem::Ordinary { name, bytes }),
                        Err(Error::AttachmentTooLarge(_)) => {
                            return Err(host_store_res.expect_err("entered Err branch"));
                        }
                        Err(other) => return Err(other),
                    }
                }
            },
            InputPlan::Stdin { name } => match &host_store_res {
                Ok(store_cfg) => {
                    let staged = cache::stage_reader_unlocked(
                        &store_cfg.cache_dir,
                        std::io::stdin().lock(),
                        max,
                        &cancel,
                        cache::create_private_staging_file,
                    )
                    .map_err(Error::from)?;
                    match staged {
                        UnlockedStagedInput::Ordinary(bytes) => {
                            staged_items.push(StagedBatchItem::Ordinary { name, bytes });
                        }
                        UnlockedStagedInput::Blob(pending) => {
                            let sha256 = pending.sha256().to_owned();
                            pending_blobs.entry(sha256.clone()).or_insert(pending);
                            staged_items.push(StagedBatchItem::Blob { name, sha256 });
                        }
                    }
                }
                Err(_) => match attachments::read_capped(std::io::stdin().lock(), max, "stdin") {
                    Ok(bytes) => staged_items.push(StagedBatchItem::Ordinary { name, bytes }),
                    Err(Error::AttachmentTooLarge(_)) => {
                        return Err(host_store_res.expect_err("entered Err branch"));
                    }
                    Err(other) => return Err(other),
                },
            },
        }
    }

    let has_blobs = !pending_blobs.is_empty();
    // Stage 1b: acquire per-digest locks and install/open every unique blob in canonical ascending
    // digest order (BTreeMap iteration order).
    let mut verified_blobs = std::collections::BTreeMap::<String, VerifiedCacheObject>::new();
    if has_blobs {
        let store_cfg = host_store_res?;
        for (sha256, pending) in pending_blobs {
            let verified =
                cache::install_pending_blob(&store_cfg.cache_dir, pending).map_err(Error::from)?;
            verified_blobs.insert(sha256, verified);
        }
        let client = RcloneClient::default();
        for obj in verified_blobs.values_mut() {
            if let Err(err) = client.ensure_remote_verified(&store_id, &store_cfg, obj, &cancel) {
                let summary =
                    staged_recovery_summary(&preimage_task.id, &staged_items, &verified_blobs);
                return Err(Error::Io(format!(
                    "stage=remote_verify_failed; working_record=unchanged; {err}; staged: {summary}"
                )));
            }
        }
    }

    // Phase 2 (locked): acquire project mutation lock, reload and recheck preimage,
    // then publish atomically through the single existing transaction path.
    let phase2_suffix = |id: &crate::model::TaskId| -> String {
        if !has_blobs {
            return String::new();
        }
        format!(
            "; stage=publish; working_record=unchanged; staged: {}",
            staged_recovery_summary(id, &staged_items, &verified_blobs)
        )
    };
    let routing = ctx.routing.clone();
    super::lock_and_revalidate(&mut ctx, &routing)?;
    let mut task = load_at_revision(&mut ctx, &id, Writer::Command, &revisions).map_err(|err| {
        if has_blobs {
            match err {
                Error::TaskRevisionMismatch(tid) => Error::TaskRevisionMismatch(format!(
                    "{tid}{}",
                    phase2_suffix(&preimage_task.id)
                )),
                other => Error::Io(format!("{other}{}", phase2_suffix(&preimage_task.id))),
            }
        } else {
            err
        }
    })?;
    let owner = owner_name(&ctx.project)?;

    if ctx.project.attachments_store != preimage_store {
        let summary = staged_recovery_summary(&task.id, &staged_items, &verified_blobs);
        return Err(Error::Config(format!(
            "project [attachments].store changed while uploading; working_record=unchanged; staged: {summary}"
        )));
    }
    if sha256_hex(ctx.project.read_raw(&task.id)?.as_bytes()) != preimage_rev {
        return Err(Error::TaskRevisionMismatch(format!(
            "{}{}",
            task.id,
            phase2_suffix(&task.id)
        )));
    }

    let ledger = attachments::ledger(&task);
    let mut pending = Vec::new();
    let mut files = Vec::new();
    let mut blobs = Vec::new();
    let mut declarations = Vec::new();

    for item in &staged_items {
        match item {
            StagedBatchItem::Ordinary { name, bytes } => {
                attachments::refuse_reserved(&ctx.project, &task, name)?;
                let note = attachments::attached_note(name, bytes.len() as u64, caption.as_deref());
                crate::format::validate_note_text(&note)?;
                let target = attachments::task_dir(&ctx.project, &task.id).join(name);
                if ledger.get(name) == Some(&Ledger::Attached) {
                    return Err(Error::AttachmentExists(format!(
                        "{} already has {name}{}",
                        task.id,
                        phase2_suffix(&task.id)
                    )));
                }
                let write = match attachments::entry_state(&target)? {
                    EntryState::Absent => true,
                    EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
                    EntryState::File(size) => {
                        if size != bytes.len() as u64 || std::fs::read(&target)? != *bytes {
                            return Err(Error::AttachmentExists(format!(
                                "{} holds an unrecorded {name} with different bytes; detach it or choose another --name{}",
                                task.id,
                                phase2_suffix(&task.id)
                            )));
                        }
                        false
                    }
                };
                if write {
                    pending.push((name.clone(), bytes.clone()));
                }
                files.push(FileInfo {
                    name: name.clone(),
                    path: target.display().to_string(),
                    bytes: bytes.len() as u64,
                    member_of: None,
                });
                append_note(&mut task, &owner, &note)?;
            }
            StagedBatchItem::Blob { name, sha256 } => {
                let obj = verified_blobs
                    .get(sha256)
                    .expect("verified blob present for staged digest");
                attachments::refuse_reserved(&ctx.project, &task, name)?;
                if ledger.get(name) == Some(&Ledger::Attached) {
                    return Err(Error::AttachmentExists(format!(
                        "{} already has {name}{}",
                        task.id,
                        phase2_suffix(&task.id)
                    )));
                }
                let target = attachments::task_dir(&ctx.project, &task.id).join(name);
                match attachments::entry_state(&target)? {
                    EntryState::Absent => {}
                    EntryState::File(_) => {
                        return Err(Error::AttachmentExists(format!(
                            "{} already holds physical file {name}; detach it or choose another --name{}",
                            task.id,
                            phase2_suffix(&task.id)
                        )));
                    }
                    EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
                }
                let decl = BlobDeclaration {
                    name: name.clone(),
                    bytes: obj.bytes,
                    sha256: obj.sha256.clone(),
                    store: store_id.clone(),
                    caption: caption.clone(),
                };
                let note = decl.note();
                crate::format::validate_note_text(&note)?;
                append_note(&mut task, &owner, &note)?;
                blobs.push(BlobInfo {
                    name: decl.name.clone(),
                    bytes: decl.bytes,
                    sha256: decl.sha256.clone(),
                    store: decl.store.clone(),
                    caption: decl.caption.clone(),
                    cached: None,
                });
                declarations.push(decl);
            }
        }
    }

    if !notes.is_empty() {
        super::status::append_caller_notes(&mut ctx, &mut task, &owner, &notes, stamp)?;
    }

    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    let permission = if has_blobs {
        crate::retained::publish::WritePermission::BlobAttachment
    } else {
        crate::retained::publish::WritePermission::Ordinary
    };
    super::save_with(&mut ctx, &mut task, |ctx, task| {
        ctx.project
            .publish_validated_task(&ctx.registry, task, permission, |path, raw| {
                attachments::transaction::publish(&ctx.project, &task.id, path, raw, &pending)
            })
    })
    .map_err(|err| {
        if has_blobs {
            Error::Io(format!("{err}{}", phase2_suffix(&task.id)))
        } else {
            err
        }
    })?;
    for file in &files {
        crate::written::record(&ctx.project.records, Path::new(&file.path));
    }
    super::follow_holder(&mut ctx, &task.id, Some(&me), "the attachments landed");

    let publication = if has_blobs {
        let first_name = blobs[0].name.clone();
        let commits = super::finish_report(&mut ctx);
        if let Some(cause) =
            multipart::git_objects::commit_cause(ctx.project.commit_records, &ctx.warnings)
        {
            Some(Publication::local(&task.id, &first_name, cause))
        } else if let Some(committed) = commits.into_iter().find(|commit| {
            commit
                .paths
                .contains(&ctx.project.records.join(format!("tasks/{}.md", task.id)))
                && ctx.project.records.starts_with(&commit.toplevel)
        }) {
            match verify_blob_commit(
                &ctx.project,
                &task.id,
                &committed.commit,
                &declarations,
                &files,
                &notes,
            ) {
                Ok(()) => Some(Publication::published(committed.commit)),
                Err(error) => {
                    ctx.warnings
                        .push(format!("blob publication verification failed: {error}"));
                    Some(Publication::local(&task.id, &first_name, "verify_failed"))
                }
            }
        } else {
            Some(Publication::local(&task.id, &first_name, "verify_failed"))
        }
    } else {
        super::finish(&mut ctx);
        None
    };

    Ok(Output::Attach(AttachOut {
        id: task.id.to_string(),
        files,
        blobs,
        multipart: None,
        publication,
        validation: None,
        warnings: ctx.warnings,
    }))
}

fn read_source(
    reader: impl std::io::Read,
    max: u64,
    what: &str,
    multipart: bool,
) -> Result<Vec<u8>> {
    attachments::read_capped(reader, max, what).map_err(|error| match error {
        Error::AttachmentTooLarge(_) if multipart => Error::MultipartTooLarge(format!(
            "{what} exceeds [attachments] multipart_max_bytes = {max}"
        )),
        Error::AttachmentTooLarge(_) => {
            error.with_suffix("; use --multipart for one oversized UTF-8 text source")
        }
        other => other,
    })
}

fn refuse_extra_member(logical: &str, expected: &[String], member: &str) -> Result<()> {
    if multipart::audit::is_member(member, logical) && !expected.iter().any(|name| name == member) {
        return Err(Error::AttachmentExists(format!(
            "{member} conflicts with multipart attachment {logical}; detach it or choose another --name"
        )));
    }
    Ok(())
}

/// Spec, "detach": the ledger is written before the file is deleted, and a rerun
/// finishes an interrupted detach without a second note.
pub fn detach(mut ctx: Ctx, id: String, name: String, why: String) -> Result<Output> {
    let mut task = load(&mut ctx, &id)?;
    crate::retained::publish::permission(
        &ctx.project,
        &task,
        crate::retained::publish::WriteAction::Detach(&name),
    )?;
    let owner = owner_name(&ctx.project)?;
    attachments::validate_name(&name)?;
    if task
        .note_archives
        .iter()
        .any(|archive| archive.file_name() == name)
    {
        return Err(Error::Validation(format!(
            "{}: {name} is protected immutable note history and cannot be detached",
            task.id
        )));
    }
    if let Some(entry) = task
        .refs
        .iter()
        .find(|entry| entry.reference == format!("files:{name}"))
    {
        return Err(Error::RefCitesAttachment(format!(
            "{} reference {} names {name}; remove it first with `tasks edit {} --rm-ref {}`",
            task.id, entry.handle, task.id, entry.handle
        )));
    }
    if why.trim().is_empty() {
        return Err(Error::Validation("detach needs a reason".into()));
    }
    let note = attachments::detached_note(&name, &why);
    crate::format::validate_note_text(&note)?;
    let states = multipart::audit::declarations(&task);
    if let Some(state) = states.get(&name) {
        match state {
            DeclState::Live(decl) => {
                let decl = decl.clone();
                return detach_multipart(ctx, task, &owner, decl, true, &why);
            }
            DeclState::Closed(decl) if !multipart::audit::later_owned(&task, &name, &name) => {
                let decl = decl.clone();
                return detach_multipart(ctx, task, &owner, decl, false, &why);
            }
            _ => {}
        }
    }
    for (logical, state) in states {
        if multipart::audit::is_member(&name, &logical)
            && (matches!(state, DeclState::Live(_))
                || !multipart::audit::later_owned(&task, &logical, &name))
        {
            return Err(Error::MultipartMember(format!(
                "{name} is a member of multipart attachment {logical}; use its logical name"
            )));
        }
    }
    if blob::live_declarations(&task).contains_key(&name) {
        let me = ctx.resolve_for_guard()?;
        ctx.claims_mut()?;
        append_note(&mut task, &owner, &note)?;
        save(&mut ctx, &mut task)?;
        super::follow_holder(&mut ctx, &task.id, Some(&me), "the detach landed");
        super::finish(&mut ctx);
        return Ok(Output::Detach(DetachOut {
            id: task.id.to_string(),
            name,
            path: String::new(),
            removed: false,
            publication: None,
            warnings: ctx.warnings,
        }));
    }
    let dir_exists = attachments::check_storage(&ctx.project, &task.id)?;
    let target = attachments::task_dir(&ctx.project, &task.id).join(&name);
    let present = dir_exists
        && match attachments::entry_state(&target)? {
            EntryState::File(_) => true,
            EntryState::Absent => false,
            EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        };
    let recorded = attachments::ledger(&task).get(&name).copied();
    if !present && recorded != Some(Ledger::Attached) {
        return Err(Error::AttachmentMissing(format!(
            "{} has no attachment {name}",
            task.id
        )));
    }
    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    if recorded != Some(Ledger::Detached) {
        append_note(&mut task, &owner, &note)?;
        save(&mut ctx, &mut task)?;
        super::follow_holder(&mut ctx, &task.id, Some(&me), "the detach landed");
    }
    if present {
        std::fs::remove_file(&target)?;
        crate::written::record(&ctx.project.records, &target);
        let dir = target.parent().expect("attachment has a directory");
        if std::fs::read_dir(dir)?.next().is_none() {
            std::fs::remove_dir(dir)?;
        }
    }
    super::finish(&mut ctx);
    Ok(Output::Detach(DetachOut {
        id: task.id.to_string(),
        name,
        path: target.display().to_string(),
        removed: present,
        publication: None,
        warnings: ctx.warnings,
    }))
}

fn detach_multipart(
    mut ctx: Ctx,
    mut task: crate::model::Task,
    owner: &str,
    decl: Declaration,
    live: bool,
    why: &str,
) -> Result<Output> {
    use multipart::audit::{self, RemovalState};
    // Bound derived allocation even when a declaration was entered manually.
    audit::recovery_bounds(&decl)?;
    attachments::check_storage(&ctx.project, &task.id)?;
    let dir = attachments::task_dir(&ctx.project, &task.id);
    if !live {
        match audit::removal_state(&ctx.project, &task, &decl) {
            Ok(RemovalState::Complete { commit }) => {
                return Ok(Output::Detach(DetachOut {
                    id: task.id.to_string(),
                    path: dir.join(&decl.name).display().to_string(),
                    name: decl.name,
                    removed: false,
                    publication: Some(Publication::published(commit)),
                    warnings: ctx.warnings,
                }));
            }
            Err(error) => ctx
                .warnings
                .push(format!("removal verification failed: {error}")),
            _ => {}
        }
    }
    let members = if live {
        multipart::names::member_names(&decl.name, decl.parts)
    } else {
        audit::removal_members(&task, &decl)?
    };
    let mut targets = Vec::new();
    for member in &members {
        let path = dir.join(member);
        let present = match attachments::entry_state(&path)? {
            EntryState::File(_) => true,
            EntryState::Absent => false,
            EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
        };
        targets.push((path, present));
    }
    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    if live {
        for member in &members {
            append_note(
                &mut task,
                owner,
                &attachments::detached_note(member, &format!("part of {}", decl.name)),
            )?;
        }
        append_note(
            &mut task,
            owner,
            &attachments::detached_note(&decl.name, why),
        )?;
        save(&mut ctx, &mut task)?;
        super::follow_holder(&mut ctx, &task.id, Some(&me), "the detach landed");
    }
    let record = ctx.project.records.join(format!("tasks/{}.md", task.id));
    crate::written::record(&ctx.project.records, &record);
    for (path, _) in &targets {
        crate::written::record(&ctx.project.records, path);
    }
    let mut removed = false;
    for (path, present) in targets {
        if present {
            std::fs::remove_file(path)?;
            removed = true;
        }
    }
    if attachments::dir_state(&dir)? == attachments::DirState::Directory
        && std::fs::read_dir(&dir)?.next().is_none()
    {
        std::fs::remove_dir(&dir)?;
    }
    let commits = super::finish_report(&mut ctx);
    let mut publication = if let Some(cause) =
        multipart::git_objects::commit_cause(ctx.project.commit_records, &ctx.warnings)
    {
        removal_local(&ctx.project, &task, &decl, cause)
    } else if let Some(committed) = commits.into_iter().find(|commit| {
        commit.paths.contains(&record) && ctx.project.records.starts_with(&commit.toplevel)
    }) {
        match audit::removal_at(&ctx.project, &task, &decl, &committed.commit) {
            Ok(Some(commit)) => Publication::published(commit),
            result => {
                if let Err(error) = result {
                    ctx.warnings
                        .push(format!("removal verification failed: {error}"));
                }
                removal_local(&ctx.project, &task, &decl, "verify_failed")
            }
        }
    } else if !live {
        match audit::removal_state(&ctx.project, &task, &decl) {
            Ok(RemovalState::Complete { commit }) => Publication::published(commit),
            _ => removal_local(&ctx.project, &task, &decl, "verify_failed"),
        }
    } else {
        removal_local(&ctx.project, &task, &decl, "verify_failed")
    };
    if publication.state == "published"
        && !matches!(
            audit::removal_state(&ctx.project, &task, &decl),
            Ok(RemovalState::Complete { .. })
        )
    {
        publication.reuse = Some("blocked");
        publication.next = Some(audit::removal_next(&ctx.project, &task, &decl));
    }
    Ok(Output::Detach(DetachOut {
        id: task.id.to_string(),
        path: dir.join(&decl.name).display().to_string(),
        name: decl.name,
        removed,
        publication: Some(publication),
        warnings: ctx.warnings,
    }))
}

fn removal_local(
    project: &crate::repo::Project,
    task: &crate::model::Task,
    decl: &Declaration,
    cause: &'static str,
) -> Publication {
    let mut publication = Publication::local(&task.id, &decl.name, cause);
    publication.next = Some(multipart::audit::removal_next(project, task, decl));
    publication.reuse = Some("blocked");
    publication
}
