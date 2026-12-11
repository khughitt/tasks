use super::{Ctx, apply_fields, id_out, load, save, transition};
use crate::attachments::parse_ledger_note;
use crate::cli::EditArgs;
use crate::error::{Error, Result};
use crate::format::parse_physical_admitting_titles;
use crate::model::{Note, Status, Task, TaskId};
use crate::output::Output;
use crate::pin::ValidityStatus;
use crate::resolve::{DocKind, Resolver};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

/// A transition into `doing` that takes a claim and clears the park passes the same two
/// gates `start` applies: the project's halts, and the pins of the park it would clear.
fn guard_new_start(ctx: &mut Ctx, task: &Task) -> Result<()> {
    let local = ctx.project.scan_mixed()?.tasks;
    let snapshot = crate::halt::snapshot(&ctx.project, &ctx.registry, &local)?;
    if !snapshot.allows(task) {
        let ids = snapshot
            .blocking(task)
            .iter()
            .map(|halt| halt.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error::Halted(format!(
            "{} is stopped by halt {ids}; override with `tasks start {} --force --reason \"...\"`",
            task.id, task.id
        )));
    }
    match ctx.park_pin_check(&task.id)? {
        Some(validity) if validity.status == ValidityStatus::Invalidated => {
            Err(super::ownership::park_invalidated(&task.id, &validity))
        }
        _ => Ok(()),
    }
}

pub fn check_invariants(original: &Task, edited: &Task) -> Result<()> {
    if edited.wake_on != original.wake_on {
        return Err(Error::Validation(format!(
            "wake_on is set by shelving; use `tasks shelve {}`",
            original.id
        )));
    }
    if original.status == Status::Shelved
        && edited.status == Status::Shelved
        && original.defer.is_some()
        && edited.defer.is_none()
    {
        return Err(Error::Validation(format!(
            "a shelf requires its checkpoint; use `tasks shelve {0}` to renew or `tasks unshelve {0}` to return to review",
            original.id
        )));
    }
    if edited.format != original.format {
        return Err(Error::Validation(
            "format is managed by tasks; it cannot be edited".into(),
        ));
    }
    if edited.open_decisions != original.open_decisions {
        return Err(Error::Validation(
            "open_decisions are managed by decision commands; they cannot be edited".into(),
        ));
    }
    if edited.entries != original.entries {
        return Err(Error::Validation(
            "Entries are immutable in the editor; use decision commands to update them".into(),
        ));
    }
    if edited.id != original.id {
        return Err(Error::Validation("id is immutable".into()));
    }
    if edited.created != original.created {
        return Err(Error::Validation("created is immutable".into()));
    }
    // Both stamps are written by `transition` and by nothing else. Unlike `last_done`,
    // no other field's edit needs to clear them, so clearing is refused as well.
    if edited.started != original.started {
        return Err(Error::Validation(
            "started is stamped by starting the task; it cannot be edited".into(),
        ));
    }
    if edited.completed != original.completed {
        return Err(Error::Validation(
            "completed is stamped by completing the task; it cannot be edited".into(),
        ));
    }
    if edited.closed != original.closed {
        return Err(Error::Validation(
            "closed is stamped by closing the task; it cannot be edited".into(),
        ));
    }
    if edited.reviewed_at != original.reviewed_at {
        return Err(Error::Validation(
            "reviewed_at is stamped by reviewing the idea; it cannot be edited".into(),
        ));
    }
    if edited.moved_to != original.moved_to || edited.moved_from != original.moved_from {
        return Err(Error::Validation(
            "moved_to and moved_from are set by `tasks move`; they cannot be edited".into(),
        ));
    }
    if !notes_unchanged_or_trimmed(&original.notes, &edited.notes) {
        return Err(Error::Validation(
            "notes are append-only; use `tasks note` (an edit may only remove a note's trailing spaces and tabs)"
                .into(),
        ));
    }
    let tagged = |task: &Task| task.tags.iter().any(|tag| tag == crate::decayed::TAG);
    if tagged(edited) && !tagged(original) {
        return Err(super::reserved_decayed_tag());
    }
    if crate::decayed::is_decayed(original) && (edited.status != original.status || !tagged(edited))
    {
        return Err(decayed_exit_refused(&original.id));
    }
    // The anchor is stamped by a completion and by nothing else. Clearing it is allowed,
    // because clearing the cadence has to clear it; setting or moving it would move the
    // schedule with no occurrence behind it.
    if edited.last_done != original.last_done && edited.last_done.is_some() {
        return Err(Error::Validation(
            "last_done is stamped by completing the task; it cannot be edited".into(),
        ));
    }
    Ok(())
}

/// A decayed record leaves that state only through `tasks revive`, or by `--rm-tag
/// decayed`, which confirms the drop (§3 of the task lifetimes design).
fn decayed_exit_refused(id: &TaskId) -> Error {
    Error::Validation(format!(
        "{id} is decayed; restore it with `tasks revive {id}`, or confirm the drop with \
         `tasks edit {id} --rm-tag decayed`"
    ))
}

/// Whether this flag edit confirms a decay. On a decayed record the status guard reads
/// the record as loaded, so `--status` (other than `dropped`) and `--no-tags` refuse, and
/// so does `--rm-tag decayed` combined with any `--status`.
fn confirms_decay(original: &Task, args: &EditArgs) -> Result<bool> {
    if !crate::decayed::is_decayed(original) {
        return Ok(false);
    }
    let status = args.status.as_deref().map(Status::parse).transpose()?;
    let confirms = args.rm_tags.iter().any(|tag| tag == crate::decayed::TAG);
    if status.is_some_and(|to| to != Status::Dropped)
        || args.no_tags
        || (confirms && status.is_some())
    {
        return Err(decayed_exit_refused(&original.id));
    }
    Ok(confirms)
}

/// Current contract (docs/task-model.md): the one change the editor may make to notes is removing trailing spaces and
/// tabs from existing texts. Count, order, stamps, authors, and provenance stay, and so
/// does every attachment-ledger entry a text records.
fn notes_unchanged_or_trimmed(original: &[Note], edited: &[Note]) -> bool {
    original.len() == edited.len()
        && original.iter().zip(edited).all(|(old, new)| {
            old.at == new.at
                && old.by == new.by
                && old.provenance == new.provenance
                && old.occurrence == new.occurrence
                && (new.text == old.text || new.text == old.text.trim_end_matches([' ', '\t']))
                && parse_ledger_note(&old.text) == parse_ledger_note(&new.text)
        })
}

pub fn run(mut ctx: Ctx, id: String, args: EditArgs) -> Result<Output> {
    // `--status` conflicts with `--need` at the CLI, so the two uses never meet.
    let adds_needs = !args.fields.needs.is_empty();
    if args.force && args.status.as_deref() != Some("done") && !adds_needs {
        return Err(Error::Validation(
            "--force requires --status done, or --need to add a need another session holds".into(),
        ));
    }
    if args.reason.is_some() && !(args.force && adds_needs) {
        return Err(Error::Validation(
            "--reason requires --force and --need".into(),
        ));
    }
    if let Some(reason) = args.reason.as_deref() {
        crate::format::validate_line("reason", reason)?;
    }
    let fields = &args.fields;
    let has_flags = args.title.is_some()
        || args.status.is_some()
        || fields.body.is_some()
        || fields.tldr.is_some()
        || fields.long_title.is_some()
        || args.no_tldr
        || !fields.refs.is_empty()
        || !args.rm_refs.is_empty()
        || args.no_refs
        || fields.priority.is_some()
        || fields.size.is_some()
        || fields.complexity.is_some()
        || args.no_complexity
        || fields.process.is_some()
        || args.no_process
        || fields.origin.is_some()
        || args.no_origin
        || fields.parallel
        || args.no_parallel
        || fields.lane
        || args.no_lane
        || args.reviewed
        || args.no_reviewed
        || args.awaiting_user
        || args.no_awaiting_user
        || fields.every.is_some()
        || args.no_every
        || fields.defer.is_some()
        || args.no_defer
        || !fields.tags.is_empty()
        || !fields.depends.is_empty()
        || fields.spec.is_some()
        || fields.plan.is_some()
        || fields.step.is_some()
        || args.no_spec
        || args.no_plan
        || args.no_step
        || fields.parent.is_some()
        || args.no_parent
        || fields.source.is_some()
        || args.no_source
        || fields.agent.is_some()
        || args.no_agent
        || args.model.is_some()
        || args.no_model
        || args.no_tags
        || args.no_depends
        || !fields.needs.is_empty()
        || !args.rm_needs.is_empty()
        || args.no_needs
        || !args.rm_tags.is_empty()
        || !fields.related.is_empty()
        || !args.rm_related.is_empty()
        || args.no_related
        || !fields.follows.is_empty()
        || !args.rm_follows.is_empty()
        || args.no_follows
        || !fields.pieces.is_empty()
        || !args.rm_pieces.is_empty()
        || args.no_pieces;
    if !has_flags {
        if !args.editor && !std::io::stdin().is_terminal() {
            return Err(Error::Editor(
                "a flagless edit opens $EDITOR, which needs a terminal; pass field flags \
                 (`tasks edit --help`), or --editor to open the editor anyway"
                    .into(),
            ));
        }
        return editor(ctx, id);
    }

    let mut task = load(&mut ctx, &id)?;
    let original = task.clone();
    let confirms_decay = confirms_decay(&original, &args)?;
    let original_needs = task.needs.clone();
    let was_lane = task.lane;
    if let Some(title) = args.title {
        task.title = title;
    }
    if args.no_parent {
        task.parent = None;
    }
    if args.no_parallel {
        task.parallel = false;
    }
    if args.no_lane {
        task.lane = false;
    }
    if args.no_every {
        task.every = None;
        task.last_done = None;
    }
    if args.no_defer {
        if original.status == Status::Shelved
            && args
                .status
                .as_deref()
                .is_none_or(|status| status == "shelved")
        {
            return Err(Error::Validation(format!(
                "a shelf requires its checkpoint; use `tasks shelve {0}` to renew or `tasks unshelve {0}` to return to review",
                task.id
            )));
        }
        task.defer = None;
    }
    if args.no_tldr {
        task.tldr = None;
    }
    if args.no_source {
        task.source = None;
    }
    if args.no_agent {
        task.agent = None;
    }
    if args.no_spec {
        task.spec = None;
    }
    if args.no_step {
        task.step = None;
    }
    if args.no_plan {
        if let Some(step) = &task.step {
            return Err(Error::Validation(format!(
                "{} links step {step:?} in its plan; clear it too with --no-step",
                task.id
            )));
        }
        task.plan = None;
    }
    if args.no_complexity {
        task.complexity = None;
    }
    if args.no_process {
        task.process = None;
    }
    if args.no_origin {
        task.origin = None;
    }
    if args.no_model {
        task.model = None;
    }
    if let Some(model) = &args.model {
        task.model = Some(model.clone());
    }
    // Clear, then remove, then let `apply_fields` append: `--no-tags --tag x` is the
    // wholesale replace `--tag` used to perform by itself, and `--no-depends --depends x`
    // the one `--depends` used to.
    if args.no_tags {
        task.tags.clear();
    }
    // Pieces are unmarked before `--no-depends` clears the list they must stay inside,
    // so `--no-depends --no-pieces` clears both.
    let piece_additions = args
        .fields
        .pieces
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    let piece_removals = args
        .rm_pieces
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    if let Some(both) = piece_additions
        .iter()
        .find(|id| piece_removals.contains(id))
    {
        return Err(Error::Validation(format!(
            "{both} is named by both --piece and --rm-piece"
        )));
    }
    if args.no_pieces {
        task.pieces.clear();
    }
    if !piece_removals.is_empty() {
        crate::pieces::remove(&ctx.registry, &mut task, &piece_removals)?;
    }
    if args.no_depends {
        task.depends.clear();
    }
    for tag in &args.rm_tags {
        let before = task.tags.len();
        task.tags.retain(|existing| existing != tag);
        if task.tags.len() == before {
            return Err(Error::Validation(format!(
                "{} is not tagged {tag:?}",
                task.id
            )));
        }
    }
    // Mirrors the tag flags: clear, then remove, then `apply_fields` appends.
    if args.no_needs {
        task.needs.clear();
    }
    for need in &args.rm_needs {
        let before = task.needs.len();
        task.needs.retain(|existing| existing != need);
        if task.needs.len() == before {
            return Err(Error::Validation(format!(
                "{} does not need {need:?}",
                task.id
            )));
        }
    }
    if args.no_refs {
        task.refs.clear();
    }
    for handle in &args.rm_refs {
        let before = task.refs.len();
        task.refs.retain(|entry| entry.handle != *handle);
        if task.refs.len() == before {
            return Err(Error::Validation(format!(
                "{} has no reference {handle}",
                task.id
            )));
        }
    }
    let follows_additions = args
        .fields
        .follows
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    let mut follows_removed = args
        .rm_follows
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    if let Some(both) = follows_additions
        .iter()
        .find(|id| follows_removed.contains(id))
    {
        return Err(Error::Validation(format!(
            "{both} is named by both --follows and --rm-follows"
        )));
    }
    if args.no_follows {
        follows_removed = task.follows.clone();
        task.follows.clear();
    }
    if !args.rm_follows.is_empty() {
        crate::follows::remove(&ctx.registry, &mut task, &follows_removed)?;
    }
    let related_additions = args
        .fields
        .related
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    let related_removals = args
        .rm_related
        .iter()
        .map(|value| super::parse_id(&ctx.registry, &ctx.shorthand, value))
        .collect::<Result<Vec<_>>>()?;
    if let Some(both) = related_additions
        .iter()
        .find(|id| related_removals.contains(id))
    {
        return Err(Error::Validation(format!(
            "{both} is named by both --related and --rm-related"
        )));
    }
    if args.no_related {
        task.related.clear();
    }
    if !args.rm_related.is_empty() {
        crate::related::remove_related(&ctx.registry, &mut task, &related_removals)?;
    }
    let related_before_adds = task.related.len();
    apply_fields(&mut ctx, &mut task, &args.fields, Some(&original))?;
    if args.no_depends || args.fields.lane || !args.fields.pieces.is_empty() {
        refuse_stranded_pieces(&ctx.registry, &task, args.no_depends)?;
        crate::pieces::validate_list(&ctx.registry, &task)?;
    }
    let related_change = crate::related::RelatedChange {
        added: task.related[related_before_adds..].to_vec(),
        follows_removed,
        removed: related_removals,
        cleared: args.no_related,
        editor_changed: false,
    };
    let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let cited = crate::related::new_citations(&ctx.registry, Some(&original.body), &task.body, &[]);
    let warnings = crate::related::link_citations(
        &ctx.project,
        &ctx.registry,
        &resolver,
        &mut task,
        &cited,
        &related_change,
    )?;
    ctx.warnings.extend(warnings);
    // Current contract (docs/user-guide.md): needs change under no live claim or the caller's own, and
    // under the caller's own the claim's holds follow in the same save.
    // The target's override notes are appended here and land with its save. The
    // holders' notes are held in `holder_notes` until that save has succeeded.
    let mut holder_notes = None;
    if task.needs != original_needs {
        ctx.refuse_foreign_live_claim(&task.id)?;
        ctx.need_reason = args.reason.clone();
        ctx.update_holds(&task, args.force)?;
        holder_notes = super::record_need_overrides(&mut ctx, &mut task)?;
    }
    if args.reason.is_some() && holder_notes.is_none() {
        ctx.warnings
            .push("--reason was unused because no held need was added".into());
    }
    if let Some(status) = args.status {
        let to = Status::parse(&status)?;
        if to == Status::Doing
            && let Some((entry, _)) = crate::decisions::holds_execution(&task)
        {
            return Err(Error::DecisionHeld(format!(
                "{} has open drop decision {}; answer or withdraw it before starting",
                task.id, entry.id
            )));
        }
        if to == task.status {
            ctx.refuse_foreign_claim(&task.id, to != Status::Doing)?;
            ctx.preserve_claim_store(&task.id);
        } else {
            if to == Status::Shelved {
                refuse_shelving(&task.id)?;
            }
            if to == Status::Doing {
                guard_new_start(&mut ctx, &task)?;
            }
            transition(&mut ctx, &mut task, to, args.force)?;
        }
    }
    // Current contract (docs/user-guide.md): after any status change, so `--status idea --reviewed`
    // sets it and `--status todo --reviewed` is refused.
    if args.reviewed || args.no_reviewed || args.awaiting_user || args.no_awaiting_user {
        crate::review::apply(
            &mut task,
            crate::review::Review::from_flags(args.reviewed, args.no_reviewed),
            crate::review::Awaiting::from_flags(args.awaiting_user, args.no_awaiting_user),
            &mut ctx.warnings,
        )?;
    }
    if args.fields.complexity.is_some() || args.no_complexity {
        // `task.complexity` already carries what was given: `--no-complexity` cleared it
        // above, `--complexity <level>` set it in `apply_fields`, and nothing since has
        // touched it.
        ctx.reassess(&task.id, task.complexity)?;
    }
    if let Some(warning) = pause_warning(&task, was_lane) {
        ctx.warnings.push(warning);
    }
    if confirms_decay {
        let owner = super::owner_name(&ctx.project)?;
        super::append_stamped_note(&mut ctx, &mut task, &owner, crate::decayed::CONFIRMED)?;
    }
    let explicit_ref_handles: Vec<String> = args
        .fields
        .refs
        .iter()
        .filter_map(|text| text.split_once(" (").map(|(handle, _)| handle.to_string()))
        .collect();
    super::record_new_local_doc_links(
        &ctx,
        &task,
        Some(&original),
        args.fields.spec.is_some(),
        args.fields.plan.is_some(),
        &explicit_ref_handles,
    )?;
    save(&mut ctx, &mut task)?;
    // Current contract (docs/user-guide.md): a holder learns of the override only once it has landed.
    // A save refused by its own validation (a parent cycle, say) writes no note anywhere.
    if let Some(notes) = holder_notes {
        super::note_need_holders(&mut ctx, notes);
    }
    super::follow_holder(&mut ctx, &task.id, None, "the edit landed");
    Ok(id_out(ctx, &task))
}

fn editor(mut ctx: Ctx, id: String) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let (original, original_raw) = super::load_with_raw(&mut ctx, &id)?;
    let editor = std::env::var("EDITOR")
        .ok()
        .filter(|editor| !editor.is_empty())
        .ok_or_else(|| Error::Editor("EDITOR is not set".into()))?;
    let tmp = create_edit_temp(
        &ctx.project.tasks_dir(),
        &original.id,
        &original_raw,
        || fastrand::u32(..0x100_0000),
    )?;
    if !original.note_archives.is_empty() {
        ctx.warnings.push(format!(
            "note archive descriptors are protected; full history is available through `tasks show {}`", original.id
        ));
    }
    let tmp_display = tmp.display().to_string();
    let suffix = format!(" (edit kept at {tmp_display})");
    let keep = |error: Error| error.with_suffix(&suffix);

    // The raw-content comparison below protects this unlocked editing window.
    let routing = ctx.routing.clone();
    let original_records = ctx.project.records.clone();
    ctx.lock = None;
    ctx.claims = None;
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("tasks-edit")
        .arg(&tmp)
        .status()
        .map_err(|error| keep(Error::Editor(format!("failed to run {editor}: {error}"))))?;
    if !status.success() {
        return Err(Error::Editor(format!(
            "{editor} exited with {status}; edit kept at {tmp_display}"
        )));
    }
    super::lock_and_revalidate(&mut ctx, &routing).map_err(keep)?;
    if ctx.project.prefix != original.id.prefix || ctx.project.records != original_records {
        return Err(keep(Error::ConcurrentModification(
            original.id.to_string(),
            "the project's identity changed while editing; retry".into(),
        )));
    }

    // Record ownership (docs/ownership.md): the lock was released while the editor was open, so another
    // checkout may have written since the first check.
    super::refuse_stale_copy(&mut ctx, &original, &original_raw, super::Writer::Command).map_err(
        |error| match error {
            Error::StaleCopy(detail) => Error::StaleCopy(format!(
                "A rerun opens a fresh editor on the newer copy, so copy your changes over \
                 from the kept file{suffix}. {detail}"
            )),
            error => keep(error),
        },
    )?;

    super::guard_write(&ctx.registry, &ctx.shorthand, &original).map_err(keep)?;

    let edited_raw = std::fs::read_to_string(&tmp).map_err(|error| keep(error.into()))?;
    // The editor admits `long_title` and `tldr` below the titles format; the save
    // promotes the record (check_invariants still sees the header's own format).
    let physical = parse_physical_admitting_titles(&edited_raw, &tmp_display).map_err(keep)?;
    if physical.archives != original.note_archives {
        return Err(keep(Error::Validation(format!(
            "note archive descriptors are protected; use `tasks show {}` for full history",
            original.id
        ))));
    }
    let mut edited = crate::history::load_logical(physical, |archive| {
        ctx.project.read_archive(&original.id, archive)
    })
    .map_err(keep)?;
    check_invariants(&original, &edited).map_err(keep)?;
    if edited.format < crate::entries::TITLES_FORMAT
        && (edited.long_title.is_some() || edited.tldr.is_some())
    {
        crate::entries::promote_for_titles(&mut edited).map_err(keep)?;
    }
    crate::review::stamp_edited(&original, &mut edited);
    // `save` overwrites `updated`, so restoring it changes nothing in the record -- but it
    // is also the baseline `save` compares other checkouts against, and a hand-edited stamp
    // must not be able to talk that check out of firing.
    edited.updated = original.updated.clone();

    let resolver = Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let plan_or_step_changed = edited.plan != original.plan || edited.step != original.step;
    for (kind, link, before) in [
        (DocKind::Spec, &mut edited.spec, &original.spec),
        (DocKind::Plan, &mut edited.plan, &original.plan),
    ] {
        if let Some(value) = link.as_ref()
            && (crate::format::external_doc(value).map_err(keep)?.is_none() || link != before)
        {
            *link = Some(resolver.resolve_doc(kind, value).map_err(keep)?);
        }
    }
    if let (Some(plan), Some(step)) = (&edited.plan, &edited.step)
        && (crate::format::external_doc(plan).map_err(keep)?.is_none() || plan_or_step_changed)
        && !resolver.step_exists(plan, step).map_err(keep)?
    {
        return Err(keep(Error::Validation(format!(
            "heading {step:?} not found in {plan}"
        ))));
    }
    for dependency in &edited.depends {
        let found = resolver
            .resolve_task(dependency)
            .map_err(keep)?
            .ok_or_else(|| {
                keep(Error::Validation(format!(
                    "dependency {dependency} is unreachable"
                )))
            })?;
        let canonical = ctx.registry.canonical_id(dependency);
        if !original
            .depends
            .iter()
            .any(|stored| ctx.registry.canonical_id(stored) == canonical)
        {
            crate::tombstone::refuse_reference(&found, "dependency").map_err(keep)?;
        }
    }
    crate::follows::validate_edit(&ctx.registry, &resolver, &original, &edited).map_err(keep)?;
    crate::pieces::validate_edit(&ctx.registry, &resolver, &original, &edited).map_err(keep)?;
    crate::related::validate_editor_related(&ctx.registry, &resolver, &original, &edited)
        .map_err(keep)?;
    let related_change = crate::related::RelatedChange {
        added: Vec::new(),
        follows_removed: original
            .follows
            .iter()
            .filter(|id| {
                !edited
                    .follows
                    .iter()
                    .any(|kept| ctx.registry.canonical_id(kept) == ctx.registry.canonical_id(id))
            })
            .cloned()
            .collect(),
        removed: Vec::new(),
        cleared: false,
        editor_changed: edited.related != original.related,
    };
    let cited =
        crate::related::new_citations(&ctx.registry, Some(&original.body), &edited.body, &[]);
    let warnings = crate::related::link_citations(
        &ctx.project,
        &ctx.registry,
        &resolver,
        &mut edited,
        &cited,
        &related_change,
    )
    .map_err(keep)?;
    ctx.warnings.extend(warnings);
    let from_main = resolver.take_warnings();
    ctx.warnings.extend(from_main);
    super::dep::ensure_acyclic(&ctx, &edited).map_err(keep)?;
    let status = edited.status;
    // Current contract (docs/task-model.md): a save may change the status or the date, never both, since the
    // transition below clears the date and would silently discard a new one.
    if status != original.status
        && edited.defer != original.defer
        && !(original.status == Status::Shelved && edited.defer.is_none())
    {
        return Err(keep(Error::Validation(
            "a save that changes the status cannot also change defer; change the status \
             first, then set the date"
                .into(),
        )));
    }
    // Current contract (docs/user-guide.md): status and needs change in separate operations, as status
    // and defer do, so every acquire reads the needs already on the record.
    if status != original.status && edited.needs != original.needs {
        return Err(keep(Error::Validation(
            "a save that changes the status cannot also change needs; change the status \
             first, then the needs"
                .into(),
        )));
    }
    // Current contract (docs/task-model.md): the status rule is the writers' to enforce. A status-changing save
    // reaches `transition`, which clears the field; an equal-status save must not leave
    // a deferral on a status that cannot carry one.
    if status == original.status && edited.defer.is_some() && !crate::defer::can_carry(status) {
        return Err(keep(Error::Validation(format!(
            "{} is {}; a deferral can only sit on an idea, todo, or blocked task",
            original.id,
            status.as_str()
        ))));
    }
    // Current contract (docs/user-guide.md): only names this save adds must be declared (the grammar
    // was checked by `parse_physical`); one the vocabulary has since dropped may stay or go.
    let added: Vec<String> = edited
        .needs
        .iter()
        .filter(|need| !original.needs.contains(*need))
        .cloned()
        .collect();
    crate::needs::require_declared(&ctx.project.needs, &added).map_err(keep)?;
    crate::refs::require_targets(&resolver, &ctx.project, &edited, Some(&original))
        .map_err(keep)?;
    if edited.body != original.body || edited.refs != original.refs {
        crate::refs::refuse_problems(&edited).map_err(keep)?;
    }
    ctx.warnings.extend(resolver.take_warnings());
    edited.status = original.status;
    if status == original.status {
        ctx.refuse_foreign_live_claim(&original.id).map_err(keep)?;
        ctx.preserve_claim_store(&original.id);
        // Current contract (docs/user-guide.md): no flags here, so a held need refuses and names
        // `tasks edit <id> --need <n> --force --reason`.
        if edited.needs != original.needs {
            ctx.update_holds(&edited, false).map_err(keep)?;
        }
    } else {
        if status == Status::Shelved {
            refuse_shelving(&original.id).map_err(keep)?;
        }
        if status == Status::Doing {
            guard_new_start(&mut ctx, &edited).map_err(keep)?;
        }
        transition(&mut ctx, &mut edited, status, false).map_err(keep)?;
    }

    match ctx.project.read_raw(&original.id) {
        Ok(current) if current == original_raw => {}
        Ok(_) | Err(Error::TaskNotFound(_)) => {
            return Err(Error::ConcurrentModification(
                original.id.to_string(),
                format!("your edit is kept at {tmp_display}"),
            ));
        }
        Err(error) => return Err(keep(error)),
    }
    if let Some(warning) = pause_warning(&edited, original.lane) {
        ctx.warnings.push(warning);
    }
    super::record_new_local_doc_links(&ctx, &edited, Some(&original), false, false, &[])
        .map_err(keep)?;
    save(&mut ctx, &mut edited).map_err(keep)?;
    super::follow_holder(&mut ctx, &edited.id, None, "the edit landed");
    if let Err(error) = std::fs::remove_file(&tmp) {
        ctx.warnings.push(format!(
            "edit saved, but could not remove {tmp_display}: {error}"
        ));
    }
    Ok(id_out(ctx, &edited))
}

/// `--no-depends` without naming the pieces again would leave them outside `depends`.
fn refuse_stranded_pieces(
    registry: &crate::registry::Registry,
    task: &Task,
    no_depends: bool,
) -> Result<()> {
    if !no_depends {
        return Ok(());
    }
    let stranded: Vec<String> = task
        .pieces
        .iter()
        .filter(|piece| {
            let piece = registry.canonical_id(piece);
            !task
                .depends
                .iter()
                .any(|dependency| registry.canonical_id(dependency) == piece)
        })
        .map(ToString::to_string)
        .collect();
    if stranded.is_empty() {
        return Ok(());
    }
    Err(Error::Validation(format!(
        "{} declares pieces ({}); --no-depends would leave them outside depends; name them \
         again with --depends, or clear them with --no-pieces or --rm-piece",
        task.id,
        stranded.join(", ")
    )))
}

/// Only `shelve` collects the wake condition required to enter the shelf.
fn refuse_shelving(id: &crate::model::TaskId) -> Result<()> {
    Err(Error::Validation(format!(
        "use `tasks shelve {id} \"<wake condition>\"` to shelve a task"
    )))
}

/// Current contract (docs/user-guide.md): marking a goal that is already `blocked` as a lane pauses it, which
/// hides its whole subtree from the pickers at once.
fn pause_warning(task: &Task, was_lane: bool) -> Option<String> {
    (task.lane && !was_lane && task.status == Status::Blocked).then(|| {
        format!(
            "{id} is blocked, so marking it a lane pauses it: its subtree leaves ready, \
             next, and prime's ready list until `tasks unblock {id}`",
            id = task.id
        )
    })
}

fn create_edit_temp(
    tasks_dir: &Path,
    id: &TaskId,
    raw: &str,
    mut candidate: impl FnMut() -> u32,
) -> Result<PathBuf> {
    for _ in 0..16 {
        let path = tasks_dir.join(format!(".{id}.{:06x}.edit.md", candidate()));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(raw.as_bytes())?;
                return Ok(path);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::Validation(
        "could not allocate an edit temp after 16 attempts".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_pointers_are_immutable_in_the_editor() {
        let record = |extra: &str| {
            crate::history::fixture(
                &format!(
                    "---\nid: wali-00000b\ntitle: T\nstatus: todo\npriority: 2\n\
    created: 2026-10-01T00:00:00Z\nupdated: 2026-10-02T00:00:00Z\ndepends: []\ntags: []\n{extra}---\n"
                ),
                "tasks/wali-00000b.md",
            )
            .unwrap()
        };
        let original = record("moved_from: dots-00000a\n");
        let mut retitled = original.clone();
        retitled.title = "U".into();
        assert!(
            check_invariants(&original, &retitled).is_ok(),
            "an ordinary edit keeps them"
        );
        assert!(check_invariants(&original, &record("")).is_err(), "removal");
        assert!(
            check_invariants(&original, &record("moved_from: dots-00000c\n")).is_err(),
            "replacement"
        );
        assert!(
            check_invariants(&record(""), &record("moved_from: dots-00000a\n")).is_err(),
            "addition"
        );
    }

    fn note(text: &str) -> Note {
        Note {
            at: "2026-09-30T00:00:00Z".into(),
            by: "tester".into(),
            text: text.into(),
            provenance: None,
            occurrence: Default::default(),
        }
    }

    #[test]
    fn a_trim_that_changes_a_ledger_entry_is_refused() {
        // Blank captions and reasons are refused at write time; a hand-written record can
        // still hold one, and trimming it would turn a ledger note into plain text.
        for text in ["attached: a.png (3 bytes): ", "detached: a.png:  "] {
            let trimmed = text.trim_end();
            assert!(parse_ledger_note(text).is_some(), "{text}");
            assert!(
                !notes_unchanged_or_trimmed(&[note(text)], &[note(trimmed)]),
                "{text}"
            );
        }
        assert!(notes_unchanged_or_trimmed(
            &[note("attached: a.png (3 bytes): shot \t")],
            &[note("attached: a.png (3 bytes): shot")],
        ));
    }

    #[test]
    fn a_change_to_occurrence_keys_is_refused() {
        use crate::model::{NoteOccurrence, Origin};
        let with = |occurrence: NoteOccurrence| Note {
            occurrence,
            ..note("created")
        };
        let origin = |origin| NoteOccurrence {
            origin: Some(origin),
            ..Default::default()
        };
        let base = with(origin(Origin::User));
        assert!(notes_unchanged_or_trimmed(
            std::slice::from_ref(&base),
            std::slice::from_ref(&base)
        ));
        for changed in [
            with(NoteOccurrence::default()),
            with(origin(Origin::Agent)),
            with(NoteOccurrence {
                origin_session: Some("codex:x".into()),
                ..origin(Origin::User)
            }),
            with(NoteOccurrence {
                root_session: Some("codex:r".into()),
                ..origin(Origin::User)
            }),
        ] {
            assert!(!notes_unchanged_or_trimmed(
                std::slice::from_ref(&base),
                &[changed]
            ));
        }
    }

    #[test]
    fn edit_temp_retries_without_following_existing_symlink() {
        let dir = tempfile::tempdir().unwrap();
        let tasks = dir.path().join("tasks");
        std::fs::create_dir(&tasks).unwrap();
        let id = TaskId::parse("sci-000001").unwrap();
        let target = dir.path().join("target");
        std::fs::write(&target, "original").unwrap();
        let existing = tasks.join(".sci-000001.000001.edit.md");
        std::os::unix::fs::symlink(&target, &existing).unwrap();

        let mut candidates = [1, 2].into_iter();
        let allocated =
            create_edit_temp(&tasks, &id, "edited", || candidates.next().unwrap()).unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "original");
        assert_eq!(std::fs::read_link(&existing).unwrap(), target);
        assert_eq!(allocated, tasks.join(".sci-000001.000002.edit.md"));
        assert_eq!(std::fs::read_to_string(allocated).unwrap(), "edited");
    }
}
