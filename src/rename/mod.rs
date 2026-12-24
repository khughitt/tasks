pub mod adopt;
pub mod classify;
mod handoff;
pub(crate) use handoff::check_handoff_bound;
pub mod inventory;
pub mod rewrite;
pub mod snapshot;

use crate::claims::ClaimStore;
use crate::commands::Ctx;
use crate::error::{Error, Result};
use crate::output::RenameOut;
use crate::registry::Registry;
use crate::repo::{CONFIG_REL, Project, atomic_write};
use classify::{Recovery, classify};
use inventory::{Inventory, InventoryEntry, digest};
use snapshot::{Invocation, observe};

/// Existing roots compare by filesystem identity. An absent root keeps its spelling so
/// explain can classify and report the broken registry state; every other error surfaces.
pub(crate) fn root_identity(root: &std::path::Path) -> Result<std::path::PathBuf> {
    match root.canonicalize() {
        Ok(root) => Ok(root),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(root.to_path_buf()),
        Err(error) => Err(error.into()),
    }
}

/// A records directory compared by identity. One that does not exist (the side of a
/// detached rename's move that is gone) compares by its parent's identity and its name,
/// so it still matches the spelling the inventory or the registry recorded.
pub(crate) fn dir_identity(path: &std::path::Path) -> Result<std::path::PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            match (path.parent(), path.file_name()) {
                (Some(parent), Some(name)) => Ok(root_identity(parent)?.join(name)),
                _ => Ok(path.to_path_buf()),
            }
        }
        Err(error) => Err(error.into()),
    }
}

/// The directory a rename of the project at `records` to `target` moves its records to:
/// the target's name under the records root (the records directory's parent). A records
/// directory with no parent (the filesystem root) is a `Config` error naming it, never a
/// silent same-directory fallback: the inventory, the snapshot, the classifier and
/// `--adopt`'s lookup all derive the destination this one way.
pub(crate) fn target_records_dir(
    records: &std::path::Path,
    target: &str,
) -> Result<std::path::PathBuf> {
    let parent = records.parent().ok_or_else(|| {
        Error::Config(format!(
            "records directory {} has no parent",
            records.display()
        ))
    })?;
    Ok(parent.join(target))
}

/// The command holds both prefix locks and the registry lock for mutating calls.
/// Observation is repeated here after lock acquisition; explain needs none of the locks.
pub fn run(
    registry: &mut Registry,
    invocation: &Invocation,
    explain: bool,
    host: &crate::config::HostConfig,
) -> Result<RenameOut> {
    if invocation.records.join(CONFIG_REL).exists()
        && Project::open(&invocation.records)?
            .retention_recovery
            .is_some()
    {
        return Err(Error::Config(
            "rename cannot coexist with retention recovery".into(),
        ));
    }
    let snapshot = observe(registry, invocation, Inventory::load(&invocation.source)?)?;
    let source = registry.canonical_prefix(&invocation.source).to_string();
    let target = registry.canonical_prefix(&invocation.target).to_string();
    let pending = match crate::moving::journal::Journal::pending()?
        .into_iter()
        .find(|journal| journal.names_prefix(&source) || journal.names_prefix(&target))
    {
        Some(journal) => Some(journal.pending_error()),
        None => crate::migrating::journal::pending_naming(&source, None)?
            .or(crate::migrating::journal::pending_naming(&target, None)?)
            .map(|journal| journal.pending_error()),
    };
    let (handoff, handoff_error) =
        match handoff::validate(registry, invocation, snapshot.inventory.as_ref()) {
            Ok(handoff) => (handoff, None),
            Err(error) => (None, Some(error)),
        };
    let bound_error = if snapshot.inventory.is_none()
        && snapshot.records == snapshot::RecordsDir::Old
        && classify::registry_old(&snapshot)
    {
        Project::open(&invocation.records)
            .and_then(|project| check_handoff_bound(registry, &project))
            .err()
    } else {
        None
    };
    let admission_error = if snapshot.registry.old_key.is_some() {
        handoff.as_ref().and_then(|h| {
            let mut proposed = registry.clone();
            proposed
                .rename_with_predecessor(
                    &invocation.source,
                    &invocation.target,
                    Some(h.predecessor(&invocation.source)),
                )
                .err()
        })
    } else {
        None
    };
    let pending = pending
        .or(handoff_error)
        .or(bound_error)
        .or(admission_error);
    let recovery = if let Some(error) = pending {
        if !explain {
            return Err(error);
        }
        Recovery::Refuse(error.to_string())
    } else {
        classify(&snapshot)?
    };
    let mut warnings = Vec::new();
    let verdict = match &recovery {
        Recovery::Fresh => "fresh",
        Recovery::ResumeFiles => "resume_files",
        Recovery::ResumeRegistry => "resume_registry",
        Recovery::ResumeCleanup => "resume_cleanup",
        Recovery::Complete => "complete",
        Recovery::Refuse(reason) => {
            if !explain {
                return Err(
                    if registry.aliases.contains_key(&invocation.target)
                        || registry.groups.contains_key(&invocation.target)
                        || !(classify::registry_old(&snapshot) || classify::registry_new(&snapshot))
                    {
                        Error::Config(reason.clone())
                    } else {
                        Error::Validation(reason.clone())
                    },
                );
            }
            warnings.push(reason.clone());
            "refuse"
        }
    };
    let source_store = ClaimStore::load(&invocation.source)?;
    let source_parks = source_store.parks().count();
    let source_escalations = source_store.escalations().count();
    let (parks, escalations) = if source_parks == 0
        && source_escalations == 0
        && (snapshot
            .inventory
            .as_ref()
            .is_some_and(|inventory| inventory.parks_store.is_some())
            || recovery == Recovery::Complete)
    {
        let target_store = ClaimStore::load(&invocation.target)?;
        (
            target_store.parks().count(),
            target_store.escalations().count(),
        )
    } else {
        (source_parks, source_escalations)
    };
    let mut out = RenameOut {
        mode: None,
        prefix: invocation.target.clone(),
        previous: invocation.source.clone(),
        root: invocation.root.display().to_string(),
        tasks: 0,
        parks,
        escalations,
        aliases: Vec::new(),
        recovery: verdict.into(),
        warnings,
    };
    out.aliases = registry
        .aliases
        .iter()
        .filter(|(_, live)| *live == &invocation.source || *live == &invocation.target)
        .map(|(alias, _)| alias.clone())
        .collect();
    if !out.aliases.contains(&invocation.source) {
        out.aliases.push(invocation.source.clone());
        out.aliases.sort();
    }
    if explain || recovery == Recovery::Complete {
        return Ok(out);
    }

    for pending in Inventory::pending()? {
        if pending.source == invocation.source {
            continue;
        }
        if pending.source == invocation.target || pending.target == invocation.target {
            return Err(Error::Config(format!(
                "prefix {:?} is reserved by unfinished rename {} -> {}",
                invocation.target, pending.source, pending.target
            )));
        }
        if root_identity(&pending.root)? == invocation.root || pending.target == invocation.source {
            return Err(Error::Validation(format!(
                "an unfinished rename {} -> {} already names this project; finish it first",
                pending.source, pending.target
            )));
        }
    }
    // The files are in the current records directory; `root` is only the identity.
    let project = Project::open(&invocation.records)?;
    authorize(&project, invocation, host, &mut out.warnings)?;
    if recovery != Recovery::Fresh {
        // Resumed records may already use the target prefix and skip the file-write pass.
        for path in inventory::task_paths(&project.tasks_dir())? {
            let text = std::fs::read_to_string(&path)?;
            let physical = crate::format::parse_physical(&text, &path.display().to_string())?;
            let inventory = snapshot
                .inventory
                .as_ref()
                .expect("validated recovery inventory");
            let entry = inventory
                .entries
                .iter()
                .find(|entry| entry.hex == physical.id().hex)
                .ok_or_else(|| {
                    Error::Validation("record is absent from the rename inventory".into())
                })?;
            let owner = archive_owner(&project, invocation, entry)?;
            inventory::validate_task_file(&path, &text, &owner)?;
        }
    }
    let inventory = if recovery == Recovery::Fresh {
        crate::retained::publish::project_permission(&project, false)?;
        crate::commands::reject_pending_operations(Some(&project.root), &invocation.source)?;
        crate::commands::reject_pending_operations(None, &invocation.target)?;
        if registry.is_taken(&invocation.target) && handoff.is_none() {
            return Err(Error::Config(format!(
                "prefix {:?} is already taken",
                invocation.target
            )));
        }
        let target_store = ClaimStore::load(&invocation.target)?;
        let target_parks: Vec<String> = target_store.parks().map(|(id, _)| id.clone()).collect();
        let target_escalations: Vec<String> = target_store
            .escalations()
            .map(|(id, _)| id.clone())
            .collect();
        if !target_parks.is_empty() || !target_escalations.is_empty() {
            let mut ids = target_parks.clone();
            ids.extend(target_escalations.clone());
            return Err(Error::Validation(format!(
                "target store holds {} parked task(s) and {} escalation(s) ({}); remove or resume them before renaming",
                target_parks.len(),
                target_escalations.len(),
                ids.join(", ")
            )));
        }
        if let Some(dirty) = project.uncommitted_task_files()?
            && !dirty.is_empty()
        {
            return Err(Error::Validation(format!(
                "tasks/ has uncommitted changes: {}",
                dirty.join(", ")
            )));
        }
        let inventory =
            Inventory::build(&project, &invocation.target)?.with_handoff(&project, handoff)?;
        inventory.save()?; // P2 is the first project/state mutation.
        if stop_after("inventory") {
            return Ok(out);
        }
        inventory
    } else {
        snapshot
            .inventory
            .expect("mutating recovery has an inventory")
    };

    if recovery != Recovery::Fresh
        && let Some(payload) = &inventory.config_payload
    {
        let config: toml::Value =
            toml::from_str(payload).map_err(|e| Error::Config(e.to_string()))?;
        let edges: Vec<crate::retained::lineage::RenameEdge> = config
            .get("retention_lineage")
            .map(|value| value.clone().try_into())
            .transpose()
            .map_err(|e: toml::de::Error| Error::Config(e.to_string()))?
            .unwrap_or_default();
        // Inventory validation checks proof completeness. A handoff-only payload may
        // have no lineage or an explicit empty list; only an actual edge is staged.
        if let Some(edge) = edges.last() {
            let ids = inventory
                .entries
                .iter()
                .map(|e| crate::model::TaskId::parse(&format!("{}-{}", inventory.source, e.hex)))
                .collect::<Result<Vec<_>>>()?;
            crate::retained::lineage::check_staged(&project, edge, &ids)?;
        }
    }
    if matches!(recovery, Recovery::Fresh | Recovery::ResumeFiles) {
        for entry in &inventory.entries {
            let source = project
                .tasks_dir()
                .join(format!("{}-{}.md", invocation.source, entry.hex));
            let dest = project
                .tasks_dir()
                .join(format!("{}-{}.md", invocation.target, entry.hex));
            let text = match std::fs::read_to_string(&source) {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    verify_bytes(&dest, &entry.to)?;
                    finish_attachment_move(&project, invocation, entry)?;
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            if digest(text.as_bytes()) != entry.from {
                return Err(Error::Validation(format!(
                    "{} changed during rename",
                    source.display()
                )));
            }
            let owner = archive_owner(&project, invocation, entry)?;
            inventory::validate_task_file(&source, &text, &owner)?;
            let rewritten = rewrite::rewrite_prefix(&text, &invocation.source, &invocation.target)?;
            if digest(rewritten.as_bytes()) != entry.to {
                return Err(Error::Validation(format!(
                    "{} transformation disagrees with inventory",
                    source.display()
                )));
            }
            match std::fs::read(&dest) {
                Ok(bytes) if digest(&bytes) == entry.to => {}
                Ok(_) => {
                    return Err(Error::Validation(format!(
                        "{} conflicts with inventory",
                        dest.display()
                    )));
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    atomic_write(&dest, rewritten.as_bytes())?;
                    out.tasks += 1;
                    if stop_after(&format!("file:{}", out.tasks - 1)) {
                        return Ok(out);
                    }
                }
                Err(error) => return Err(error.into()),
            }
            finish_attachment_move(&project, invocation, entry)?;
            if stop_after(&format!("attachments:{}", entry.hex)) {
                return Ok(out);
            }
            // A digest never authorizes deleting the only surviving unverified copy.
            verify_bytes(&source, &entry.from)?;
            verify_bytes(&dest, &entry.to)?;
            std::fs::remove_file(source)?;
        }
        if stop_after("files") {
            return Ok(out);
        }
        let config = project.records.join(CONFIG_REL);
        verify_bytes(&config, &inventory.config_from)?;
        let rewritten = inventory.target_config(&std::fs::read_to_string(&config)?)?;
        if digest(rewritten.as_bytes()) != inventory.config_to {
            return Err(Error::Validation(format!(
                "{} transformation disagrees with inventory",
                config.display()
            )));
        }
        atomic_write(&config, rewritten.as_bytes())?;
    }
    // Both config writes are digest-guarded and replayable if interrupted between them.
    if let Some(handoff) = &inventory.predecessor_handoff {
        let current = digest(&std::fs::read(&handoff.config_path)?);
        if current == handoff.config_from {
            atomic_write(&handoff.config_path, handoff.config_payload.as_bytes())?;
        } else if current != handoff.config_to {
            return Err(Error::Validation(
                "predecessor config changed during handoff".into(),
            ));
        }
    }
    if stop_after("config") {
        return Ok(out);
    }
    // The `records` stage (docs/project-operations.md): a plain rename, as every other stage is; git
    // records it at the user's commit. From here on nothing opens `records_from`.
    if recovery != Recovery::ResumeCleanup
        && let (Some(from), Some(to)) = (&inventory.records_from, &inventory.records_to)
    {
        match (snapshot::present(from)?, snapshot::present(to)?) {
            (true, false) => {
                std::fs::rename(from, to)?;
                if stop_after("records") {
                    return Ok(out);
                }
            }
            (false, true) => {}
            (from_present, to_present) => {
                return Err(Error::Validation(format!(
                    "records directories disagree with the inventory: {} {}, {} {}",
                    from.display(),
                    if from_present { "exists" } else { "is missing" },
                    to.display(),
                    if to_present { "exists" } else { "is missing" },
                )));
            }
        }
    }
    if recovery != Recovery::ResumeCleanup {
        let pred = inventory
            .predecessor_handoff
            .as_ref()
            .map(|h| h.predecessor(&inventory.source))
            .or_else(|| project.predecessor.clone());
        match pred {
            Some(pred) => registry.rename_with_predecessor(
                &invocation.source,
                &invocation.target,
                Some(pred),
            )?,
            None => registry.rename(&invocation.source, &invocation.target)?,
        }
        // The key moved with `rename`; the value follows the directory, in the same save.
        if let Some(to) = &inventory.records_to {
            registry.pair_records(&invocation.target, to)?;
        }
        let today = crate::time::day(&crate::time::now()).to_string();
        out.warnings
            .extend(registry.note_root_change(&invocation.target, None, &today)?);
        registry.save()?;
        if stop_after("registry") {
            return Ok(out);
        }
    }
    if let (Some(text), Some(expected)) = (&inventory.parks_store, &inventory.store_to) {
        let dest = ClaimStore::path_for(&invocation.target)?;
        match std::fs::read(&dest) {
            Ok(bytes) if digest(&bytes) == *expected => {}
            Ok(_) => {
                if !ClaimStore::load_from(&dest)?.carries_nothing() {
                    return Err(Error::Validation(format!(
                        "{} disagrees with inventory",
                        dest.display()
                    )));
                }
                atomic_write(&dest, text.as_bytes())?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                atomic_write(&dest, text.as_bytes())?;
            }
            Err(error) => return Err(error.into()),
        }
        verify_bytes(&dest, expected)?;
        let dest_store = ClaimStore::load_from(&dest)?;
        out.parks = dest_store.parks().count();
        out.escalations = dest_store.escalations().count();
        if stop_after("store") {
            return Ok(out);
        }
    }
    // Keep the .lock inode: other processes can already be waiting on it.
    match std::fs::remove_file(ClaimStore::path_for(&invocation.source)?) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if stop_after("claims") {
        return Ok(out);
    }
    inventory.save_commit_receipt()?;
    inventory.remove()?;
    Ok(out)
}

fn authorize(
    project: &Project,
    invocation: &Invocation,
    host: &crate::config::HostConfig,
    warnings: &mut Vec<String>,
) -> Result<()> {
    for prefix in [&invocation.source, &invocation.target] {
        for (id, claim) in ClaimStore::load(prefix)?.iter() {
            let live = crate::claims::liveness(claim);
            if !live.is_stale() {
                // Only the source's records live in this checkout; a claim in the target's
                // store has no record here to note, so it gets no hint.
                let hint = match live {
                    crate::claims::Liveness::Unverifiable(_) if prefix == &invocation.source => {
                        let me = crate::claims::resolve_identity(host, &mut Vec::new());
                        crate::commands::release::hint_if_foreign(id, claim, &me, host)
                    }
                    _ => String::new(),
                };
                return Err(Error::Claimed(
                    id.clone(),
                    Ctx::describe_claim(claim, &live) + &hint,
                ));
            }
        }
    }
    match project.worktree_count()? {
        Some(count) if count > 1 => return Err(Error::Validation(format!("repository has {count} git worktrees; remove other worktrees before renaming"))),
        None => warnings.push("project is outside git; rollback is unavailable after source removal, use forward recovery".into()),
        _ => {}
    }
    Ok(())
}

fn verify_bytes(path: &std::path::Path, expected: &str) -> Result<()> {
    if digest(&std::fs::read(path)?) != expected {
        return Err(Error::Validation(format!(
            "{} disagrees with inventory",
            path.display()
        )));
    }
    Ok(())
}

// An interrupted rename may leave a record filename and its pinned attachment owner different.
fn archive_owner(
    project: &Project,
    invocation: &Invocation,
    entry: &InventoryEntry,
) -> Result<crate::model::TaskId> {
    let source = crate::model::TaskId::parse(&format!("{}-{}", invocation.source, entry.hex))?;
    let target = crate::model::TaskId::parse(&format!("{}-{}", invocation.target, entry.hex))?;
    if !entry.attachments {
        return Ok(source);
    }
    use crate::attachments::{DirState, dir_state, task_dir};
    match (
        dir_state(&task_dir(project, &source))?,
        dir_state(&task_dir(project, &target))?,
    ) {
        (DirState::Directory, DirState::Absent) => Ok(source),
        (DirState::Absent, DirState::Directory) => Ok(target),
        _ => Err(Error::Validation(
            "archive storage disagrees with the pinned rename inventory".into(),
        )),
    }
}

/// Moves `tasks/files/<source>-<hex>` to the target name when the baseline says it
/// exists and the move is pending; a settled pair is left alone. Any other state
/// disagrees with the inventory, which classification already refused.
fn finish_attachment_move(
    project: &Project,
    invocation: &Invocation,
    entry: &InventoryEntry,
) -> Result<()> {
    let root = crate::attachments::files_root(project);
    let source = root.join(format!("{}-{}", invocation.source, entry.hex));
    let dest = root.join(format!("{}-{}", invocation.target, entry.hex));
    let present = |path: &std::path::Path| -> Result<bool> {
        match crate::attachments::dir_state(path)? {
            crate::attachments::DirState::Absent => Ok(false),
            crate::attachments::DirState::Directory => Ok(true),
            crate::attachments::DirState::Unsafe(detail) => Err(Error::AttachmentUnsafe(detail)),
        }
    };
    match (entry.attachments, present(&source)?, present(&dest)?) {
        (false, false, false) | (true, false, true) => Ok(()),
        (true, true, false) => Ok(std::fs::rename(&source, &dest)?),
        (baseline, source, dest) => Err(Error::Validation(format!(
            "attachment directories for {} disagree with the inventory: baseline {baseline}, source {source}, destination {dest}",
            entry.hex
        ))),
    }
}

fn stop_after(boundary: &str) -> bool {
    std::env::var("TASKS_RENAME_STOP_AFTER").is_ok_and(|value| value == boundary)
}
