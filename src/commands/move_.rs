use super::{Ctx, open_id_ctx, parse_id};
use crate::claims::MutationLock;
use crate::config::HostConfig;
use crate::error::{Error, Result};
use crate::model::TaskId;
use crate::moving::classify::{self, Recovery};
use crate::moving::journal::Journal;
use crate::moving::{self, MoveCtx};
use crate::output::{MoveOut, Output};
use crate::registry::Registry;
use crate::rename::root_identity;
use crate::scope::{self, Origin};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn open(dir: Option<&Path>, spelling: &str, to: &str, host: Arc<HostConfig>) -> Result<MoveCtx> {
    let source = open_id_ctx(dir, spelling, host.clone())?;
    let source_id = parse_id(&source.registry, &source.shorthand, spelling)?;
    open_source(source, source_id, to)
}

fn open_source(source: Ctx, source_id: TaskId, to: &str) -> Result<MoveCtx> {
    let (target, registry) = open_destination(
        &source,
        &source_id.prefix,
        to,
        |registered, target| {
            format!(
                "{source_id} is moved from {}'s registered records directory, which foreign readers and check read; run `tasks -C {} move {source_id} --to {target}`",
                source_id.prefix,
                crate::stale::quote(&registered.display().to_string())
            )
        },
    )?;
    Ok(MoveCtx {
        source,
        target,
        registry,
        source_id,
    })
}

/// The checks `move` and `migrate` share before they touch a destination: it is
/// registered, reachable and not the source, and the source was opened from its registered
/// checkout. `from_elsewhere` words the refusal naming the registered checkout and the
/// destination's live prefix.
pub(crate) fn open_destination(
    source: &Ctx,
    source_prefix: &str,
    to: &str,
    from_elsewhere: impl FnOnce(&Path, &str) -> String,
) -> Result<(crate::repo::Project, Registry)> {
    let registry = Registry::load()?;
    let target_prefix = registry.canonical_prefix(to);
    if target_prefix == source_prefix {
        return Err(Error::Config(format!(
            "source and destination are both {target_prefix}; choose another project"
        )));
    }
    let root = registry.project_root(target_prefix).ok_or_else(|| {
        Error::Config(format!(
            "no project registered as {to:?}; register it or choose another project"
        ))
    })?;
    if !scope::is_reachable(&registry, target_prefix)? {
        // Current contract (docs/project-operations.md): a root that holds no config and is paired with no
        // records directory is `records_unpaired` here as from every other entry point.
        if let Err(error @ Error::RecordsUnpaired(_)) =
            scope::open_registered(&registry, target_prefix, Origin::Prefix)
        {
            return Err(error);
        }
        return Err(Error::Config(format!(
            "{target_prefix} at {} is unreachable; restore it or choose another project",
            root.display()
        )));
    }
    // The registered copy is decided by records location: two records worktrees of a
    // detached project share one code root.
    let registered = scope::config_dir(&registry, source_prefix)
        .ok_or_else(|| Error::Config(format!("no project registered as {source_prefix:?}")))?;
    if root_identity(&source.project.records)? != root_identity(&registered)? {
        return Err(Error::Validation(from_elsewhere(
            &registered,
            target_prefix,
        )));
    }
    let target = scope::open_registered(&registry, target_prefix, Origin::Prefix)?;
    Ok((target, registry))
}

fn identity(ctx: &MoveCtx) -> Result<(crate::model::TaskId, String, PathBuf, PathBuf)> {
    Ok((
        ctx.source_id.clone(),
        ctx.target.prefix.clone(),
        root_identity(&ctx.source.project.root)?,
        root_identity(&ctx.target.root)?,
    ))
}

pub fn run(
    dir: Option<&Path>,
    id: &str,
    to: &str,
    explain: bool,
    host: Arc<HostConfig>,
) -> Result<Output> {
    if explain {
        let mut from = id.to_string();
        let result = (|| {
            let source = open_id_ctx(dir, id, host.clone())?;
            let source_id = parse_id(&source.registry, &source.shorthand, id)?;
            from = source_id.to_string();
            let mut requested = open_source(source, source_id, to)?;
            decide(&mut requested, true)
        })();
        return Ok(Output::Move(match result {
            Ok(out) => out,
            Err(error) => empty_output(from, "refuse", vec![error.to_string()]),
        }));
    }
    let mut requested = open(dir, id, to, host.clone())?;
    for _ in 0..4 {
        let mut prefixes = [&requested.source_id.prefix, &requested.target.prefix];
        prefixes.sort();
        let _first = MutationLock::acquire_project(
            prefixes[0],
            Some(if prefixes[0] == &requested.source.project.prefix {
                &requested.source.project.records
            } else {
                &requested.target.records
            }),
        )?;
        let _second = MutationLock::acquire_project(
            prefixes[1],
            Some(if prefixes[1] == &requested.source.project.prefix {
                &requested.source.project.records
            } else {
                &requested.target.records
            }),
        )?;
        let _registry = Registry::lock()?;
        let mut refreshed = open(dir, id, to, host.clone())?;
        if identity(&refreshed)? == identity(&requested)? {
            let mut out = decide(&mut refreshed, false)?;
            crate::record_commit::commit_written(&mut out.warnings);
            return Ok(Output::Move(out));
        }
        requested = refreshed;
    }
    Err(Error::Io(
        "the projects' identities kept changing while acquiring move locks; retry".into(),
    ))
}

fn empty_output(from: String, recovery: &str, warnings: Vec<String>) -> MoveOut {
    MoveOut {
        id: String::new(),
        from,
        recovery: recovery.into(),
        attachments: Vec::new(),
        park: false,
        inbound: Vec::new(),
        paths: BTreeMap::new(),
        warnings,
    }
}

fn decide(ctx: &mut MoveCtx, explain: bool) -> Result<MoveOut> {
    let mut journal = None;
    let result = (|| {
        journal = Journal::load(&ctx.source_id)?;
        if let Some(journal) = &journal {
            resume(ctx, journal, explain)
        } else {
            fresh_or_complete(ctx, explain)
        }
    })();
    match result {
        Err(error) if explain => {
            let mut out = journal
                .as_ref()
                .map(|j| moving::output(ctx, j, "refuse"))
                .unwrap_or_else(|| {
                    empty_output(
                        ctx.source_id.to_string(),
                        "refuse",
                        ctx.source.warnings.clone(),
                    )
                });
            out.warnings.push(error.to_string());
            Ok(out)
        }
        other => other,
    }
}

fn fresh_or_complete(ctx: &mut MoveCtx, explain: bool) -> Result<MoveOut> {
    let journal = match moving::preflight::prepare(ctx) {
        Ok(journal) => Some(journal),
        Err(Error::Moved(_)) => None,
        Err(error) => return Err(error),
    };
    if journal.is_none() {
        let source = ctx.source.project.read_task(&ctx.source_id)?;
        let target = ctx
            .registry
            .canonical_id(source.moved_to.as_ref().expect("validated tombstone"));
        if target.prefix != ctx.target.prefix {
            super::guard_write(&ctx.registry, &ctx.source.shorthand, &source)?;
        }
        moving::reject_operations(ctx, None)?;
        let counterpart = crate::resolve::read_present(&ctx.target, &target)?;
        if !counterpart
            .as_ref()
            .and_then(|task| task.moved_from.as_ref())
            .is_some_and(|from| ctx.registry.canonical_id(from) == ctx.source_id)
        {
            return Err(Error::Validation(format!(
                "move_incomplete: {} and {target} do not point back to each other; run `tasks check` and finish the move on the host that started it",
                ctx.source_id
            )));
        }
        let mut out = empty_output(
            ctx.source_id.to_string(),
            "complete",
            ctx.source.warnings.clone(),
        );
        out.id = target.to_string();
        return Ok(out);
    }
    let journal = journal.expect("a live source prepared its journal");
    if explain {
        let mut out = moving::output(ctx, &journal, "fresh");
        moving::inbound(ctx, &mut out)?;
        return Ok(out);
    }
    moving::run(ctx, journal)
}

fn resume(ctx: &mut MoveCtx, journal: &Journal, explain: bool) -> Result<MoveOut> {
    moving::reject_operations(ctx, Some(journal))?;
    super::reject_retired(&ctx.registry, &ctx.source.project)?;
    super::reject_retired(&ctx.registry, &ctx.target)?;
    match classify::classify(&moving::snapshot(ctx, journal)?) {
        Recovery::Refuse(reason) => Err(Error::MovePending(reason)),
        Recovery::Resume if explain => {
            let mut out = moving::output(ctx, journal, "resume");
            moving::inbound(ctx, &mut out)?;
            Ok(out)
        }
        Recovery::Resume => moving::run(ctx, journal.clone()),
    }
}
