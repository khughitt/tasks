//! Explicit blob maintenance operations: check, repair, prune, gc (report-only), and migrate.

use super::{Ctx, Writer, append_note, load, owner_name};
use crate::attachments::blob::{
    self, BlobDeclaration,
    cache::{self, CacheError, StagedInput},
    reachability,
    remote::{RcloneClient, RemoteError},
};
use crate::attachments::{self, EntryState, Ledger};
use crate::error::{Error, Result};
use crate::multipart::{
    audit::DeclState, content::sha256_hex, git_objects::Revision, publication::Publication,
};
use crate::output::{BlobCheckOut, BlobGcOut, BlobMigrateOut, BlobPruneOut, BlobRepairOut, Output};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub fn check(ctx: Ctx, id: String, name: String) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let task = ctx.project.read_task(&id)?;
    let decl = blob::effective_declaration(&task, &name)?.ok_or_else(|| {
        Error::AttachmentMissing(format!("{id} has no live blob attachment {name}"))
    })?;
    let store = ctx.host.blob_store(&decl.store)?;
    store.validate_cache_outside(&ctx.project)?;

    let (local_state, local_detail) =
        match cache::open_verified_cached(&store.cache_dir, &decl.sha256) {
            Ok(obj) if obj.bytes == decl.bytes => ("verified", None),
            Ok(obj) => (
                "corrupt",
                Some(format!(
                    "local byte count {} does not match ledger {}",
                    obj.bytes, decl.bytes
                )),
            ),
            Err(CacheError::NotFound(_)) => ("absent", None),
            Err(CacheError::CorruptExisting { detail, .. }) => ("corrupt", Some(detail)),
            Err(other) => ("error", Some(other.to_string())),
        };

    let client = RcloneClient::default();
    let (remote_state, remote_candidates, ambiguous_names, remote_detail) =
        match client.list_candidates(&store.remote, &decl.sha256) {
            Ok(listing) => {
                let count = listing.unique_candidates.len();
                let st = if count > 0 {
                    "present_by_listing"
                } else if !listing.ambiguous_names.is_empty() {
                    "ambiguous"
                } else {
                    "missing"
                };
                (st, count, listing.ambiguous_names, None)
            }
            Err(RemoteError::Auth(d)) => ("auth_error", 0, Vec::new(), Some(d)),
            Err(other) => ("unknown", 0, Vec::new(), Some(other.to_string())),
        };

    let state = if local_state == "corrupt" {
        "corrupt"
    } else if local_state == "verified" {
        "present_local"
    } else if local_state == "absent" && remote_state == "present_by_listing" {
        "remote_present"
    } else if local_state == "absent" && remote_state == "missing" {
        "missing"
    } else {
        "unknown"
    };

    Ok(Output::BlobCheck(BlobCheckOut {
        id: id.to_string(),
        name: decl.name,
        store: decl.store,
        sha256: decl.sha256,
        bytes: decl.bytes,
        state,
        local_state,
        local_detail,
        remote_state,
        remote_candidates,
        ambiguous_names,
        remote_detail,
        warnings: ctx.warnings,
    }))
}

pub fn repair(ctx: Ctx, id: String, name: String) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let task = ctx.project.read_task(&id)?;
    let decl = blob::effective_declaration(&task, &name)?.ok_or_else(|| {
        Error::AttachmentMissing(format!("{id} has no live blob attachment {name}"))
    })?;
    let store = ctx.host.blob_store(&decl.store)?;
    store.validate_cache_outside(&ctx.project)?;

    let obj_path = cache::object_path(&store.cache_dir, &decl.sha256);
    let mut preserved_path: Option<String> = None;

    {
        let _excl = cache::try_acquire_exclusive_guard(&store.cache_dir, &decl.sha256)
            .map_err(Error::from)?;
        if obj_path.exists() {
            let quarantine_dir = store.cache_dir.join("quarantine");
            if !quarantine_dir.exists() {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&quarantine_dir)?;
            }
            let suspect = quarantine_dir.join(format!(
                "{}.suspect-{}-{:016x}",
                decl.sha256,
                std::process::id(),
                fastrand::u64(..)
            ));
            fs::rename(&obj_path, &suspect)?;
            preserved_path = Some(suspect.display().to_string());
        }
    }

    let cancel = AtomicBool::new(false);
    let verified = RcloneClient::default()
        .fetch_verified_to_cache(store, &decl.sha256, Some(decl.bytes), &cancel)
        .map_err(Error::from)?;

    Ok(Output::BlobRepair(BlobRepairOut {
        id: id.to_string(),
        name: decl.name,
        store: decl.store,
        sha256: verified.sha256,
        bytes: verified.bytes,
        repaired_path: verified.path.display().to_string(),
        preserved_path,
        warnings: ctx.warnings,
    }))
}

pub fn prune(ctx: Ctx, store_id: String, sha256: String, abandon: bool) -> Result<Output> {
    blob::validate_store_id(&store_id)?;
    if !blob::valid_sha256(&sha256) {
        return Err(Error::Validation(format!(
            "blob sha256 {sha256:?} must be 64 lowercase hex digits"
        )));
    }
    let store = ctx.host.blob_store(&store_id)?;
    store.validate_cache_outside(&ctx.project)?;

    // Acquire exclusive lock first so prune refuses immediately if any reader/uploader holds it.
    let _excl =
        cache::try_acquire_exclusive_guard(&store.cache_dir, &sha256).map_err(Error::from)?;
    let obj_path = cache::object_path(&store.cache_dir, &sha256);

    if abandon {
        let report = reachability::scan(&ctx.registry, &ctx.project, &store_id);
        if !report.complete {
            return Err(Error::Validation(format!(
                "refusing --abandon for {sha256}: reachability scan is incomplete ({})",
                report.gaps.join("; ")
            )));
        }
        if let Some(refs) = report.referenced_by.get(&sha256) {
            return Err(Error::Validation(format!(
                "refusing --abandon for {sha256}: digest is still referenced by {}",
                refs.join(", ")
            )));
        }
        let removed = if obj_path.exists() {
            fs::remove_file(&obj_path)?;
            true
        } else {
            false
        };
        return Ok(Output::BlobPrune(BlobPruneOut {
            store: store_id,
            sha256,
            mode: "abandon",
            removed,
            verified_remote_candidate: None,
            warnings: ctx.warnings,
        }));
    }

    // Normal prune requires proving an independent verified remote copy first.
    let client = RcloneClient::default();
    let listing = client
        .list_candidates(&store.remote, &sha256)
        .map_err(Error::from)?;
    let cancel = AtomicBool::new(false);
    let mut verified_candidate = None;
    for candidate in &listing.unique_candidates {
        if client
            .verify_candidate_stream(&store.remote, candidate, &sha256, None, &cancel)
            .is_ok()
        {
            verified_candidate = Some(candidate.clone());
            break;
        }
    }
    let Some(candidate) = verified_candidate else {
        return Err(Error::Validation(format!(
            "refusing prune for {sha256}: no independent verified remote copy found in {}; use --abandon only if deliberately discarding an unreferenced last local copy",
            store.remote
        )));
    };

    let removed = if obj_path.exists() {
        fs::remove_file(&obj_path)?;
        true
    } else {
        false
    };
    Ok(Output::BlobPrune(BlobPruneOut {
        store: store_id,
        sha256,
        mode: "prune",
        removed,
        verified_remote_candidate: Some(candidate),
        warnings: ctx.warnings,
    }))
}

pub fn gc(ctx: Ctx, store_id: String) -> Result<Output> {
    blob::validate_store_id(&store_id)?;
    let store = ctx.host.blob_store(&store_id)?;
    store.validate_cache_outside(&ctx.project)?;

    let report = reachability::scan(&ctx.registry, &ctx.project, &store_id);
    let entries = RcloneClient::default()
        .list_all_entries(&store.remote)
        .map_err(Error::from)?;

    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for entry in &entries {
        *counts.entry(entry.clone()).or_insert(0) += 1;
    }
    let mut ambiguous_names = Vec::new();
    let mut candidate_orphans = Vec::new();
    let mut seen_orphans = BTreeSet::new();

    for (entry, count) in counts {
        if count > 1 {
            ambiguous_names.push(entry.clone());
        }
        if let Some((digest, suffix)) = entry.split_once('.')
            && blob::valid_sha256(digest)
            && !suffix.is_empty()
            && !report.referenced_digests.contains(digest)
            && seen_orphans.insert(entry.clone())
        {
            candidate_orphans.push(entry);
        }
    }

    Ok(Output::BlobGc(BlobGcOut {
        store: store_id,
        complete: report.complete,
        bases: report.bases,
        gaps: report.gaps,
        referenced_digests: report.referenced_digests.into_iter().collect(),
        candidate_orphans,
        ambiguous_names,
        warnings: ctx.warnings,
    }))
}

pub fn migrate(mut ctx: Ctx, id: String, name: String, at: String) -> Result<Output> {
    attachments::validate_name(&name)?;
    let parsed_id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let store_id = ctx.project.attachments_store.clone().ok_or_else(|| {
        Error::Config("project [attachments].store must be configured before blob migrate".into())
    })?;
    let store_cfg = ctx.host.blob_store(&store_id)?.clone();
    store_cfg.validate_cache_outside(&ctx.project)?;

    // Phase 1 (unlocked): validate pinned revision, protect retained/archive/multipart,
    // stage pinned bytes, and verify remote upload without holding the commit lock.
    let preimage_task = ctx.project.read_task(&parsed_id)?;
    let preimage_rev = sha256_hex(ctx.project.read_raw(&parsed_id)?.as_bytes());
    protect_migration_target(&ctx.project, &preimage_task, &name)?;

    let pinned_rev = Revision::resolve(&ctx.project.records, &at)?;
    let pinned_commit = pinned_rev.commit().to_string();
    let pinned_task = pinned_rev
        .task_at(&ctx.project, &parsed_id)?
        .ok_or_else(|| Error::TaskNotFound(format!("{parsed_id} at {at}")))?;
    protect_migration_target(&ctx.project, &pinned_task, &name)?;
    if attachments::ledger(&pinned_task).get(&name) != Some(&Ledger::Attached) {
        return Err(Error::AttachmentMissing(format!(
            "{parsed_id} has no live ordinary attachment {name} at {pinned_commit}"
        )));
    }

    let toplevel = crate::record_commit::working_tree(&ctx.project.records)
        .map_err(Error::Validation)?
        .ok_or_else(|| Error::Validation("records are outside a Git work tree".into()))?;
    let rel_file = attachments::task_dir(&ctx.project, &parsed_id)
        .join(&name)
        .strip_prefix(&toplevel)
        .map_err(|e| Error::Validation(e.to_string()))?
        .to_path_buf();
    let pinned_bytes = pinned_rev
        .read(&rel_file, ctx.project.attachments_max_bytes)?
        .ok_or_else(|| {
            Error::AttachmentMissing(format!(
                "{} missing at commit {pinned_commit}",
                rel_file.display()
            ))
        })?;
    let pinned_sha = sha256_hex(&pinned_bytes);

    let cancel = AtomicBool::new(false);
    let mut staged = match cache::stage_reader_with(
        &store_cfg.cache_dir,
        &pinned_bytes[..],
        0,
        &cancel,
        cache::create_private_staging_file,
    )
    .map_err(Error::from)?
    {
        StagedInput::Blob(obj) => obj,
        StagedInput::Ordinary(_) => unreachable!("threshold=0 always stages as blob"),
    };
    RcloneClient::default()
        .ensure_remote_verified(&store_id, &store_cfg, &mut staged, &cancel)
        .map_err(Error::from)?;

    // Phase 2 (locked): acquire project mutation lock, recheck working preimage & file bytes,
    // atomically write record (detach + blob declaration) and remove working physical file.
    let routing = ctx.routing.clone();
    super::lock_and_revalidate(&mut ctx, &routing)?;
    let mut task = load(&mut ctx, &id)?;
    let owner = owner_name(&ctx.project)?;

    if sha256_hex(ctx.project.read_raw(&task.id)?.as_bytes()) != preimage_rev {
        return Err(Error::TaskRevisionMismatch(task.id.to_string()));
    }
    protect_migration_target(&ctx.project, &task, &name)?;
    if attachments::ledger(&task).get(&name) != Some(&Ledger::Attached) {
        return Err(Error::AttachmentMissing(format!(
            "{} no longer holds live ordinary attachment {name}",
            task.id
        )));
    }
    let working_file = attachments::task_dir(&ctx.project, &task.id).join(&name);
    match attachments::entry_state(&working_file)? {
        EntryState::File(_) => {
            let current_bytes = fs::read(&working_file)?;
            if sha256_hex(&current_bytes) != pinned_sha {
                return Err(Error::Validation(format!(
                    "working attachment {name} changed since pinned commit {pinned_commit}"
                )));
            }
        }
        EntryState::Absent => {
            return Err(Error::AttachmentMissing(format!(
                "working attachment {} is absent",
                working_file.display()
            )));
        }
        EntryState::Unsafe(detail) => return Err(Error::AttachmentUnsafe(detail)),
    }

    let decl = BlobDeclaration {
        name: name.clone(),
        bytes: staged.bytes,
        sha256: staged.sha256.clone(),
        store: store_id.clone(),
        caption: None,
    };
    let detach_note = attachments::detached_note(
        &name,
        &format!("migrated to blob store {store_id} from {pinned_commit}"),
    );
    let blob_note = decl.note();
    append_note(&mut task, &owner, &detach_note)?;
    append_note(&mut task, &owner, &blob_note)?;

    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    super::save_with(&mut ctx, &mut task, |ctx, task| {
        ctx.project.publish_validated_task(
            &ctx.registry,
            task,
            crate::retained::publish::WritePermission::BlobAttachment,
            |path, raw| attachments::transaction::publish(&ctx.project, &task.id, path, raw, &[]),
        )
    })?;

    // Remove working physical file and record its deletion for the scoped commit.
    fs::remove_file(&working_file)?;
    crate::written::record(&ctx.project.records, &working_file);
    if let Some(dir) = working_file.parent()
        && fs::read_dir(dir)?.next().is_none()
    {
        let _ = fs::remove_dir(dir);
    }
    super::follow_holder(&mut ctx, &task.id, Some(&me), "the blob migration landed");

    let commits = super::finish_report(&mut ctx);
    let publication = if let Some(cause) =
        crate::multipart::git_objects::commit_cause(ctx.project.commit_records, &ctx.warnings)
    {
        Publication::local(&task.id, &name, cause)
    } else if let Some(committed) = commits.into_iter().find(|commit| {
        commit
            .paths
            .contains(&ctx.project.records.join(format!("tasks/{}.md", task.id)))
            && ctx.project.records.starts_with(&commit.toplevel)
    }) {
        // Verify old pinned commit still exports original bytes AND new commit carries the blob!
        let new_rev = Revision::resolve(&ctx.project.records, &committed.commit)?;
        let new_task = new_rev
            .task_at(&ctx.project, &task.id)?
            .ok_or_else(|| Error::Validation("migrated task missing in commit".into()))?;
        let old_still = pinned_rev
            .read(&rel_file, ctx.project.attachments_max_bytes)?
            .is_some_and(|b| sha256_hex(&b) == pinned_sha);
        let new_file_gone = new_rev
            .read(&rel_file, ctx.project.attachments_max_bytes)?
            .is_none();
        let new_decl_ok = blob::effective_declaration(&new_task, &name)? == Some(decl.clone());
        if old_still && new_file_gone && new_decl_ok {
            Publication::published(committed.commit)
        } else {
            Publication::local(&task.id, &name, "verify_failed")
        }
    } else {
        Publication::local(&task.id, &name, "verify_failed")
    };

    let _ = Writer::Command;
    Ok(Output::BlobMigrate(BlobMigrateOut {
        id: task.id.to_string(),
        name,
        store: store_id,
        sha256: staged.sha256,
        bytes: staged.bytes,
        from_commit: pinned_commit,
        publication,
        warnings: ctx.warnings,
    }))
}

fn protect_migration_target(
    project: &crate::repo::Project,
    task: &crate::model::Task,
    name: &str,
) -> Result<()> {
    if crate::retained::publish::protected(name) {
        return Err(Error::RetainedHistoryBlocked(format!(
            "{name} is protected retained evidence and cannot be migrated"
        )));
    }
    if task
        .note_archives
        .iter()
        .any(|archive| archive.file_name() == name)
    {
        return Err(Error::Validation(format!(
            "{}: {name} is a protected note archive and cannot be migrated",
            task.id
        )));
    }
    if blob::live_declarations(task).contains_key(name) {
        return Err(Error::Validation(format!(
            "{}: {name} is already a live blob attachment",
            task.id
        )));
    }
    for (logical, state) in crate::multipart::audit::declarations(task) {
        if logical == name
            || (crate::multipart::audit::is_member(name, &logical)
                && matches!(state, DeclState::Live(_)))
        {
            return Err(Error::MultipartMember(format!(
                "{}: {name} belongs to multipart attachment {logical} and cannot be migrated",
                task.id
            )));
        }
    }
    let _ = project;
    Ok(())
}

#[allow(dead_code)]
fn _path_ref(_p: &Path) {}
