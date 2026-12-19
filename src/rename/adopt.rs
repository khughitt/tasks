use crate::claims::{ClaimStore, Liveness};
use crate::commands::Ctx;
use crate::error::{Error, Result};
use crate::model::TaskId;
use crate::output::RenameOut;
use crate::registry::Registry;
use crate::rename::{inventory, root_identity};
use crate::repo::{Project, atomic_write};
use std::collections::BTreeSet;
use std::io::ErrorKind;

enum Stage {
    Fresh(String),
    ResumeRegistry,
    ResumeCleanup,
    Complete,
    Refuse(String),
}

pub fn run(
    registry: &mut Registry,
    project: &Project,
    old: &str,
    new: &str,
    explain: bool,
    host: &crate::config::HostConfig,
) -> Result<RenameOut> {
    if !project.retention_lineage.is_empty() {
        crate::retained::lineage::check_live(project, &project.scan()?)?;
    }
    let source = ClaimStore::load(old)?;
    let target = ClaimStore::load(new)?;
    let old_path = ClaimStore::path_for(old)?;
    let target_path = ClaimStore::path_for(new)?;
    let old_exists = exists(&old_path)?;
    let target_exists = exists(&target_path)?;
    let mut warnings = Vec::new();
    let mut tasks = BTreeSet::new();
    let mut stage = if let Err(error) = crate::commands::reject_pending_operations(
        Some(&project.root),
        registry.canonical_prefix(old),
    )
    .and_then(|()| {
        crate::commands::reject_pending_operations(
            Some(&project.root),
            registry.canonical_prefix(new),
        )
    }) {
        if !explain && matches!(error, Error::MovePending(_)) {
            return Err(error);
        }
        Stage::Refuse(error.to_string())
    } else {
        classify_registry(registry, project, old, new)?
    };

    if !matches!(stage, Stage::Refuse(_)) {
        for path in inventory::task_paths(&project.tasks_dir())? {
            let text = std::fs::read_to_string(&path)?;
            let task = crate::format::parse_physical(&text, &path.display().to_string()).and_then(
                |physical| {
                    inventory::validate_task_file(&path, &text, physical.id())?;
                    Ok(physical)
                },
            );
            match task {
                Ok(task) if task.id().prefix == new => {
                    tasks.insert(task.id().to_string());
                }
                Ok(task) => {
                    stage =
                        Stage::Refuse(format!("task {} does not use prefix {new:?}", task.id()));
                    break;
                }
                Err(error) => {
                    stage = Stage::Refuse(error.to_string());
                    break;
                }
            }
        }
    }

    if !matches!(stage, Stage::Refuse(_)) {
        for id in source
            .parks()
            .map(|(id, _)| id)
            .chain(source.escalations().map(|(id, _)| id))
        {
            let parsed = TaskId::parse(id)?;
            if parsed.prefix != old {
                stage = Stage::Refuse(format!("state entry {id} does not belong to {old:?}"));
                break;
            }
            let renamed = format!("{new}-{}", parsed.hex);
            if !tasks.contains(&renamed) {
                warnings.push(format!("carried state for absent task {renamed}"));
            }
        }
    }

    stage = match stage {
        Stage::Fresh(_) => match source.adoption_target_text(old, new, &target) {
            Ok(Some(text)) => Stage::Fresh(text),
            Ok(None) if source.carries_nothing() => Stage::Fresh(String::new()),
            Ok(None) => Stage::ResumeRegistry,
            Err(error) => Stage::Refuse(error.to_string()),
        },
        Stage::ResumeCleanup if !source.carries_nothing() && !target_exists => {
            Stage::Refuse(format!(
                "{} is missing after registry adoption",
                target_path.display()
            ))
        }
        other => other,
    };

    let recovery = match &stage {
        Stage::Fresh(_) => "fresh",
        Stage::ResumeRegistry => "resume_registry",
        Stage::ResumeCleanup => "resume_cleanup",
        Stage::Complete => "complete",
        Stage::Refuse(reason) => {
            if !explain {
                return Err(Error::Validation(reason.clone()));
            }
            warnings.push(reason.clone());
            "refuse"
        }
    };
    let mut aliases: Vec<String> = registry
        .aliases
        .iter()
        .filter(|(_, live)| *live == old || *live == new)
        .map(|(alias, _)| alias.clone())
        .collect();
    if !aliases.iter().any(|alias| alias == old) {
        aliases.push(old.into());
        aliases.sort();
    }
    let (parks, escalations) = if matches!(stage, Stage::Fresh(_)) {
        (source.parks().count(), source.escalations().count())
    } else {
        (target.parks().count(), target.escalations().count())
    };
    let mut out = RenameOut {
        mode: Some("adopt".into()),
        prefix: new.into(),
        previous: old.into(),
        root: project.root.display().to_string(),
        tasks: 0,
        parks,
        escalations,
        aliases,
        recovery: recovery.into(),
        warnings,
    };
    if explain || matches!(stage, Stage::Complete | Stage::Refuse(_)) {
        return Ok(out);
    }

    if matches!(stage, Stage::Fresh(_) | Stage::ResumeRegistry) {
        // An old-store claim's record is now `<new>-<hex>` here, so its release needs
        // `--adopting`; a new-store claim's record routes as usual.
        for (id, claim) in source.iter() {
            let live = crate::claims::liveness(claim);
            if !live.is_stale() {
                let hint = match live {
                    Liveness::Unverifiable(_) => TaskId::parse(id)
                        .ok()
                        .map(|parsed| {
                            let me = crate::claims::resolve_identity(host, &mut Vec::new());
                            crate::commands::release::adopting_hint_if_foreign(
                                &format!("{new}-{}", parsed.hex),
                                claim,
                                old,
                                &me,
                                host,
                            )
                        })
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                return Err(Error::Claimed(
                    id.clone(),
                    Ctx::describe_claim(claim, &live) + &hint,
                ));
            }
        }
        for (id, claim) in target.iter() {
            let live = crate::claims::liveness(claim);
            if !live.is_stale() {
                let hint = match live {
                    Liveness::Unverifiable(_) => {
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
    if let Stage::Fresh(text) = stage
        && !text.is_empty()
    {
        atomic_write(&target_path, text.as_bytes())?;
        if std::fs::read(&target_path)? != text.as_bytes() {
            return Err(Error::Validation(format!(
                "{} changed during adoption",
                target_path.display()
            )));
        }
        if super::stop_after("store") {
            return Ok(out);
        }
    }
    if recovery == "fresh" || recovery == "resume_registry" {
        let displaced = registry.adopt(old, new, &project.root, project.predecessor.clone())?;
        // `adopt` moved the `[records]` key with its old value; a detached project's
        // records arrived under the new name, and the pairing follows them.
        if project.kind == crate::repo::Kind::Detached {
            registry.pair_records(new, &project.records)?;
        }
        let today = crate::time::day(&crate::time::now()).to_string();
        out.warnings
            .extend(registry.note_root_change(new, Some(displaced), &today)?);
        registry.save()?;
        if super::stop_after("registry") {
            return Ok(out);
        }
    }
    if old_exists {
        std::fs::remove_file(old_path)?;
    }
    if super::stop_after("claims") {
        return Ok(out);
    }
    Ok(out)
}

fn classify_registry(
    registry: &Registry,
    project: &Project,
    old: &str,
    new: &str,
) -> Result<Stage> {
    if registry.projects.contains_key(old)
        && let Err(error) = registry.check_rename_bound(old)
    {
        return Ok(Stage::Refuse(error.to_string()));
    }
    if project.prefix != new || old == new {
        return Ok(Stage::Refuse(format!(
            "checkout prefix must be {new:?}, and source must differ"
        )));
    }
    if project.kind == crate::repo::Kind::Detached
        && !crate::registry::records_dir_matches_prefix(&project.records, new)
    {
        return Ok(Stage::Refuse(format!(
            "records directory {} is not named {new:?}; a pairing is <records-root>/<prefix>",
            project.records.display()
        )));
    }
    if let Some(live) = registry.aliases.get(old)
        && live != new
    {
        return Ok(Stage::Refuse(format!(
            "{old:?} is an alias of {live:?}; use the live key"
        )));
    }
    if let Some(pred) = &project.predecessor
        && registry.projects.contains_key(new)
        && registry.projects.contains_key(old)
    {
        return Ok(Stage::Refuse(format!(
            "predecessor rename {new} -> {} has not been adopted on this host; run `tasks rename {new} {} --adopt` first",
            pred.prefix, pred.prefix
        )));
    }
    if registry.aliases.contains_key(new)
        && !project
            .predecessor
            .as_ref()
            .is_some_and(|p| registry.aliases.get(new) == Some(&p.prefix))
    {
        return Ok(Stage::Refuse(format!("target prefix {new:?} is retired")));
    }
    if registry.groups.contains_key(new) {
        return Ok(Stage::Refuse(format!(
            "target prefix {new:?} is the name of a group; remove it with `tasks group rm {new}` first"
        )));
    }
    let root = root_identity(&project.root)?;
    let source = registry.project_root(old);
    let target = registry.project_root(new);
    // The old registration still holding a tasks project is a refusal whatever the
    // project's shape: for a detached project the config lives in the old records
    // directory (`scope::config_dir`), not the code root, so the check reads the
    // registration's config directory and compares it with this project's records.
    // Late adoption of a completed two-step prefix handoff is the one exception:
    // the successor has already moved into `old_dir` naming `new` as its predecessor.
    if let Some(old_dir) = crate::scope::config_dir(registry, old)
        && crate::rename::dir_identity(&old_dir)? != project.records
        && old_dir.join(crate::repo::CONFIG_REL).is_file()
        && !is_reclaimed_successor(&old_dir, project, &root, old, new)
    {
        return Ok(Stage::Refuse(format!(
            "old registration {} still holds a tasks project",
            old_dir.display()
        )));
    }
    if let Some(target_root) = target
        && root_identity(target_root)? != root
    {
        return Ok(Stage::Refuse(format!(
            "target {new:?} is registered at {}",
            target_root.display()
        )));
    }
    for (prefix, registered) in &registry.projects {
        if prefix != old && prefix != new && root_identity(registered)? == root {
            return Ok(Stage::Refuse(format!(
                "project {prefix:?} already names this root"
            )));
        }
    }
    if source.is_some() && !registry.aliases.contains_key(old) {
        let mut proposed = registry.clone();
        if let Err(error) = proposed.adopt(old, new, &project.root, project.predecessor.clone()) {
            return Ok(Stage::Refuse(error.to_string()));
        }
        Ok(Stage::Fresh(String::new()))
    } else if source.is_none()
        && target.is_some()
        && registry.aliases.get(old).is_some_and(|live| live == new)
    {
        let old_path = ClaimStore::path_for(old)?;
        if exists(&old_path)? {
            Ok(Stage::ResumeCleanup)
        } else {
            Ok(Stage::Complete)
        }
    } else {
        Ok(Stage::Refuse(format!(
            "registry cannot adopt {old:?} as {new:?}"
        )))
    }
}

/// Whether adoption would take `old` as this checkout's predecessor: `None` when it would
/// (the stage in which it checks the old store's claims), else why not. `release
/// --adopting` asks this, so it never reaches a store adoption would not
/// (docs/ownership.md).
pub(crate) fn accepts(registry: &Registry, project: &Project, old: &str) -> Result<Option<String>> {
    Ok(
        match classify_registry(registry, project, old, &project.prefix)? {
            Stage::Fresh(_) => None,
            Stage::Refuse(reason) => Some(reason),
            Stage::ResumeRegistry | Stage::ResumeCleanup | Stage::Complete => {
                Some(format!("this host has already adopted {old:?}"))
            }
        },
    )
}

/// Whether `old_dir` holds the successor project that reclaimed `old` after `project`
/// was retired and renamed to `new` (late adoption of a two-step prefix handoff).
fn is_reclaimed_successor(
    old_dir: &std::path::Path,
    project: &Project,
    root: &std::path::Path,
    old: &str,
    new: &str,
) -> bool {
    if project.predecessor.is_some()
        || project
            .retired
            .as_ref()
            .and_then(|r| r.successor.as_deref())
            != Some(old)
    {
        return false;
    }
    let Ok(records) = old_dir.canonicalize() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(records.join(crate::repo::CONFIG_REL)) else {
        return false;
    };
    let Ok(occupant) = Project::from_config(records, &text) else {
        return false;
    };
    occupant.prefix == old
        && occupant
            .predecessor
            .as_ref()
            .is_some_and(|pred| pred.prefix == new)
        && root_identity(&occupant.root).is_ok_and(|occupant_root| occupant_root != root)
}

fn exists(path: &std::path::Path) -> Result<bool> {
    match std::fs::metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}
