use super::{
    ClaimIntent, Ctx, append_note, append_stamped_note, follow_holder, id_out, load, owner_name,
    save, transition,
};
use crate::error::{Error, Result};
use crate::model::{Status, Task, TaskId};
use crate::output::Output;
use crate::pin::ValidityStatus;

pub fn start(
    mut ctx: Ctx,
    id: String,
    force: bool,
    reason: Option<String>,
    fence: Option<crate::claims::fence::Binding>,
) -> Result<Output> {
    let mut task = if let Some(binding) = &fence {
        let task_id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
        let (task, raw) = super::load_with_raw(&mut ctx, &task_id)?;
        binding.check_source(&task.id.to_string(), &ctx.project.task_path(&task.id), &raw)?;
        task
    } else {
        load(&mut ctx, &id)?
    };
    if let Some((entry, _)) = crate::decisions::holds_execution(&task) {
        return Err(Error::DecisionHeld(format!(
            "{} has open drop decision {}; answer or withdraw it before starting",
            task.id, entry.id
        )));
    }
    if task.status == Status::Shelved {
        return Err(Error::InvalidTransition(
            "shelved".into(),
            format!("doing (`tasks unshelve {id}` first)"),
        ));
    }
    // A closed task reopens only to todo; a closed recurrence reopens straight to doing.
    let reopens_to_todo = match task.status {
        Status::Done => task.every.is_none(),
        Status::Dropped => true,
        _ => false,
    };
    if reopens_to_todo {
        return Err(Error::InvalidTransition(
            task.status.as_str().into(),
            format!("doing (`tasks edit {id} --status todo` first)"),
        ));
    }
    if reason.is_some() && !force {
        return Err(Error::Validation("--reason requires --force".into()));
    }
    if let Some(reason) = reason.as_deref() {
        crate::format::validate_line("reason", reason)?;
    }
    let mixed = ctx.project.scan_mixed()?;
    for future in mixed.unsupported {
        let warning = future.warning();
        if !ctx.warnings.contains(&warning) {
            ctx.warnings.push(warning);
        }
    }
    let local = mixed.tasks;
    let snapshot = crate::halt::snapshot(&ctx.project, &ctx.registry, &local)?;
    if force
        && !snapshot.halts().is_empty()
        && reason
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
    {
        return Err(Error::Validation(
            "--force under a halt requires --reason".into(),
        ));
    }
    let blockers = snapshot.blocking(&task);
    let overriding_halt = !blockers.is_empty();
    if !force && !blockers.is_empty() {
        let ids = blockers
            .iter()
            .map(|halt| halt.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error::Halted(format!(
            "{id} is stopped by halt {ids}; override with `tasks start {id} --force --reason \"...\"`"
        )));
    }
    // The park this start clears: pins that no longer hold refuse it, `--force --reason`
    // starts it anyway, and pins that cannot be checked only warn.
    let pin_check = ctx.park_pin_check(&task.id)?;
    let stale_pins = pin_check
        .as_ref()
        .filter(|check| check.status == ValidityStatus::Invalidated);
    if let Some(stale) = stale_pins {
        if !force {
            return Err(super::ownership::park_invalidated(&task.id, stale));
        }
        if reason
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err(Error::Validation(
                "--force past an invalidated park pin requires --reason".into(),
            ));
        }
    }
    if let Some(unknown) = pin_check
        .as_ref()
        .filter(|check| check.status == ValidityStatus::Unknown)
    {
        ctx.warnings.push(format!(
            "{}: park pin could not be verified ({}); starting anyway",
            task.id,
            unknown.describe_with(ValidityStatus::Unknown)
        ));
    }
    let pin_override = stale_pins.map(|stale| stale.describe_with(ValidityStatus::Invalidated));
    // Current contract (docs/user-guide.md): the same reason lets --force past a held need.
    ctx.need_reason = reason.clone();
    transition(&mut ctx, &mut task, Status::Doing, force)?;
    let owner = owner_name(&ctx.project)?;
    task.owner = Some(owner.clone());
    crate::format::validate_task(&task)?;
    ctx.project.validate_docs(&task)?;
    crate::hierarchy::validate_parent(&ctx.project, &ctx.registry, &task)?;
    crate::hierarchy::validate_periodic(&ctx.project, &ctx.registry, &task)?;
    crate::hierarchy::validate_defer(&ctx.project, &ctx.registry, &task)?;
    crate::hierarchy::validate_lanes(&ctx.project, &ctx.registry, &task)?;
    let session = match &ctx.pending_claim {
        Some((_, ClaimIntent::Acquire(claim))) => claim.session.clone(),
        _ => unreachable!("start prepared an acquire claim"),
    };
    if fence
        .as_ref()
        .is_some_and(|binding| binding.session != session)
    {
        return Err(Error::Validation(
            "claim fence acquired session mismatch".into(),
        ));
    }
    let mut halt_notes = Vec::new();
    if !blockers.is_empty() {
        let reason = reason.as_deref().expect("override reason was validated");
        let ids = blockers
            .iter()
            .map(|halt| halt.id.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let target_note = format!("halt override: started past {ids} by {session}: {reason}");
        crate::format::validate_note_text(&target_note)?;
        for mut halt in blockers.into_iter().cloned() {
            super::guard_write(&ctx.registry, &ctx.shorthand, &halt)?;
            append_note(
                &mut halt,
                &owner,
                &format!(
                    "halt override: attempted {} by {session}: {reason}",
                    task.id
                ),
            )?;
            halt.updated = crate::time::after(&halt.updated)?;
            crate::format::validate_task(&halt)?;
            snapshot.authority().validate_docs(&halt)?;
            halt_notes.push(halt);
        }
        append_note(&mut task, &owner, &target_note)?;
    }
    if let Some(pins) = &pin_override {
        let reason = reason.as_deref().expect("override reason was validated");
        let note = format!(
            "park pin override: started past invalidated pin {pins} by {session}: {reason}"
        );
        crate::format::validate_note_text(&note)?;
        append_note(&mut task, &owner, &note)?;
    }
    let holder_notes = super::record_need_overrides(&mut ctx, &mut task)?;
    let overriding_need = holder_notes.is_some();
    // Persist the redacted takeover summary, adding the reason when supplied.
    let mut reason_used = false;
    if let Some(takeover) = ctx.takeover.take() {
        let note = if let Some(reason) = reason.as_deref() {
            reason_used = true;
            format!("{takeover}; reason: {reason}")
        } else {
            takeover
        };
        append_note(&mut task, &owner, &note)?;
    }
    if reason.is_some()
        && !reason_used
        && !overriding_halt
        && !overriding_need
        && pin_override.is_none()
    {
        ctx.warnings
            .push("--reason was unused because no override or takeover was needed".into());
    }
    let authority = snapshot.authority();
    let separate_audit = !halt_notes.is_empty() && separate_halt_commit(&ctx.project, authority)?;
    super::mutate::save_before(
        &mut ctx,
        &mut task,
        |ctx| {
            if separate_audit {
                commit_halt_attempt(ctx, authority, &halt_notes)?;
            }
            Ok(())
        },
        |ctx| {
            if !separate_audit {
                write_halt_attempts(ctx, authority, &halt_notes)?;
            }
            Ok(())
        },
    )?;
    // Only now that the acquire has landed may a holder be told it happened.
    if let Some(notes) = holder_notes {
        super::note_need_holders(&mut ctx, notes);
    }
    let publications = super::finish_report(&mut ctx);
    warn_if_uncommitted_with_worktrees(&mut ctx, &task);
    if crate::hierarchy::descendants(&local, &task.id, &ctx.registry)
        .iter()
        .any(|child| matches!(child.status, Status::Todo | Status::Blocked | Status::Doing))
    {
        ctx.warnings.push(format!(
            "goal {} has open local work. Run `tasks ready --under {}` to find eligible descendants",
            task.id, task.id
        ));
    }
    let claim_fence_v1 = fence.map(|binding| {
        use crate::claims::fence::Publication;
        match publications
            .into_iter()
            .find(|result| result.paths.contains(&binding.record))
        {
            Some(result)
                if ctx.warnings.is_empty()
                    && crate::claims::fence::matches_authored_record(
                        &result,
                        &binding,
                        &ctx.project,
                        &task,
                    ) =>
            {
                Publication::Committed {
                    binding,
                    commit: result.commit,
                }
            }
            _ => Publication::Unknown { binding },
        }
    });
    Ok(Output::Id(crate::output::IdOut {
        id: task.id.to_string(),
        warnings: ctx.warnings,
        claim_fence_v1,
    }))
}

fn warn_if_uncommitted_with_worktrees(ctx: &mut Ctx, task: &Task) {
    let files = match ctx.project.uncommitted_task_files() {
        Ok(Some(files)) => files,
        Ok(None) => return,
        Err(error) => {
            ctx.warnings.push(format!(
                "task {} was started, but git could not inspect its uncommitted file ({error})",
                task.id
            ));
            return;
        }
    };
    let file = format!("tasks/{}.md", task.id);
    if !files.contains(&file) {
        return;
    }
    // A worktree branched after the record was committed holds it already: the change is
    // this start's own, and there is nothing left to commit before branching.
    match ctx.project.linked_worktree_head_has(&file) {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => {
            ctx.warnings.push(format!(
                "task {} was started, but git could not inspect its worktree's HEAD ({error})",
                task.id
            ));
            return;
        }
    }
    let listed = match crate::git::at(&ctx.project.records)
        .args(["worktree", "list", "--porcelain"])
        .output()
    {
        Ok(listed) => listed,
        Err(error) => {
            ctx.warnings.push(format!(
                "task {} was started, but git could not list worktrees ({error})",
                task.id
            ));
            return;
        }
    };
    if !listed.status.success() {
        ctx.warnings.push(format!(
            "task {} was started, but git worktree list failed ({}): {}",
            task.id,
            listed.status,
            String::from_utf8_lossy(&listed.stderr).trim()
        ));
        return;
    }
    let count = String::from_utf8_lossy(&listed.stdout)
        .lines()
        .filter(|line| line.starts_with("worktree "))
        .count();
    if count > 1 {
        ctx.warnings.push(format!(
            "{file} is uncommitted and this repo has {count} worktrees; commit it before branching or the copies diverge"
        ));
    }
}

pub(super) fn validate_note_line<'a>(line: &'a str, source: &str) -> Result<&'a str> {
    let text = crate::format::normalize_note_text(line)
        .map_err(|error| Error::Validation(format!("{source}: {error}")))?;
    refuse_reserved_note(text, source)?;
    if let Some(detail) = crate::step_owner::malformed(text) {
        return Err(Error::Validation(format!("{source}: {detail}")));
    }
    crate::retained::publish::validate_appended_note_syntax(text)
        .map_err(|error| Error::RetainedInput(format!("{source}: {error}")))?;
    Ok(text)
}

/// Refuses a caller's note text that, as stored, would read as a decay event: a receipt
/// (`decayed: …`), `revived`, `decay confirmed` or `reopened` (§3 of the task lifetimes
/// design). Only the tracker's own transitions write those, through the shared appender,
/// so the check sits at each entry point that takes text from a caller. Storage trims
/// trailing spaces and tabs, so the test does too; the appender still validates the rest
/// and keeps its own remedies (a multi-line message points to `tasks attach`).
pub(super) fn refuse_reserved_note(text: &str, source: &str) -> Result<()> {
    let stored = text.trim_end_matches([' ', '\t']);
    if crate::decayed::is_reserved_note(stored) {
        return Err(Error::ReservedNote(format!(
            "{source}: {stored:?} is reserved for the tracker's decay records; \
             reword the note"
        )));
    }
    if stored.starts_with(crate::quiet_job::NOTE_PREFIX) {
        return Err(Error::ReservedNote(format!(
            "{source}: {stored:?} is reserved for a quiet job's binding; bind a declaration \
             with `tasks park <id> \"<next step>\" --reason quiet --declaration <file>`"
        )));
    }
    Ok(())
}

fn separate_halt_commit(
    target: &crate::repo::Project,
    authority: &crate::repo::Project,
) -> Result<bool> {
    if !authority.commit_records || target.records == authority.records {
        return Ok(false);
    }
    let Some(authority_common) =
        crate::record_commit::git_common_dir(&authority.records).map_err(Error::Io)?
    else {
        return Ok(false);
    };
    if !target.commit_records {
        return Ok(true);
    }
    let target_common = crate::record_commit::git_common_dir(&target.records).map_err(Error::Io)?;
    Ok(target_common.as_ref() != Some(&authority_common))
}

fn write_halt_attempts(ctx: &Ctx, authority: &crate::repo::Project, notes: &[Task]) -> Result<()> {
    for halt in notes {
        // Append-only audit note in the authority checkout, under the project prefix lock.
        authority.write_task(&ctx.registry, halt)?;
    }
    Ok(())
}

fn commit_halt_attempt(
    ctx: &mut Ctx,
    authority: &crate::repo::Project,
    notes: &[Task],
) -> Result<()> {
    // The attempted override belongs to the authority before the target can start.
    // Close this repository's write and commit phase before waiting on the target.
    let lock = authority.lock_record_commit()?.ok_or_else(|| {
        Error::Io("the halt authority no longer has a records commit lock".into())
    })?;
    let written = write_halt_attempts(ctx, authority, notes);
    let first_warning = ctx.warnings.len();
    let (_, committed) = crate::record_commit::commit_written_result(&mut ctx.warnings, Some(lock));
    written?;
    if notes
        .iter()
        .any(|halt| !committed.contains(&authority.task_path(&halt.id)))
    {
        return Err(Error::Io(format!(
            "could not commit the halt override before starting in {}: {}",
            ctx.project.records.display(),
            ctx.warnings[first_warning..].join("; ")
        )));
    }
    Ok(())
}

pub fn read_notes(reader: impl std::io::BufRead) -> Result<Vec<String>> {
    let mut texts = Vec::new();
    for (index, line) in reader.lines().enumerate() {
        let line = line.map_err(|error| {
            Error::Validation(format!(
                "stdin line {}: cannot read note: {error}",
                index + 1
            ))
        })?;
        let text = validate_note_line(&line, &format!("stdin line {}", index + 1))?;
        texts.push(text.to_string());
    }
    if texts.is_empty() {
        return Err(Error::Validation(
            "stdin is empty; expected at least one note".into(),
        ));
    }
    Ok(texts)
}

pub(super) fn append_caller_notes(
    ctx: &mut Ctx,
    task: &mut Task,
    owner: &str,
    texts: &[&str],
    stamp: bool,
) -> Result<()> {
    let at = crate::time::now();
    let mut duplicates = Vec::new();
    for &text in texts {
        let duplicate = crate::growth::first_duplicate(&task.notes, text);
        if stamp {
            append_stamped_note(ctx, task, owner, text)?;
        } else {
            append_note(task, owner, text)?;
        }
        let note = task.notes.last_mut().expect("note appended");
        note.at.clone_from(&at);
        if let Some(index) = duplicate {
            let bytes = note.text.len();
            duplicates.push(format!(
                "the note landed; its {bytes} bytes duplicate prior logical note {}; link bulky detail in an attachment or records document, or use the approved checkpoint procedure",
                index + 1,
            ));
        }
    }
    let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let cited = crate::related::new_citations(&ctx.registry, Some(&task.body), &task.body, texts);
    let change = crate::related::RelatedChange::default();
    let link_warnings = crate::related::link_citations(
        &ctx.project,
        &ctx.registry,
        &resolver,
        task,
        &cited,
        &change,
    )?;
    ctx.warnings.extend(link_warnings);
    ctx.warnings.extend(duplicates);
    Ok(())
}

pub fn note(
    mut ctx: Ctx,
    id: String,
    read_texts: impl FnOnce() -> Result<Vec<String>>,
    stamp: bool,
    revisions: &crate::cli::NoteRevisions,
    review: crate::review::Review,
    awaiting: crate::review::Awaiting,
) -> Result<Output> {
    let mut task = super::load_at_revision(&mut ctx, &id, super::Writer::Note, &revisions.task)?;
    if let Some(expected) = &revisions.expect_task_parent_revision {
        super::check_parent_revision(&mut ctx, &task, expected)?;
    }
    let texts = read_texts()?;
    for text in &texts {
        refuse_reserved_note(text, "note")?;
    }
    crate::review::apply(&mut task, review, awaiting, &mut ctx.warnings)?;
    let owner = owner_name(&ctx.project)?;
    let note_refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    append_caller_notes(&mut ctx, &mut task, &owner, &note_refs, stamp)?;
    // Identity and the store are resolved *before* the file write. Doing it afterwards
    // means a corrupt store returns an error after the note has already landed, and the
    // obvious retry then duplicates it.
    //
    // `resolve_for_guard` is what keeps the two failure kinds apart, and is why `note`
    // needs no special case of its own: with relay off it raises exactly where `identity`
    // raised before, so an unresolvable native identity is still fatal and the note still
    // does not land; with relay on it carries the failure, and the note lands.
    let me = ctx.resolve_for_guard()?;
    ctx.claims_mut()?;
    save(&mut ctx, &mut task)?;

    // Use the pruned store so a note cannot revive a stale claim.
    let existing = ctx.claims_mut()?.get(&task.id).cloned();
    let mine = match &existing {
        Some(claim) => {
            crate::commands::ownership(claim, &me, &ctx.host) != crate::commands::Ownership::Foreign
        }
        None => false,
    };

    // The note has landed. If a claim exists that we could not establish ownership of
    // *because our own identity did not resolve*, say so: silence here would look
    // identical to an ordinary foreign note, which is a different situation entirely.
    if let Some(claim) = &existing
        && !mine
        && me.identity().is_none()
    {
        ctx.warnings.push(format!(
            "the note landed, but the claim heartbeat on {} was not refreshed (this \
             session's identity could not be resolved, so ownership of the claim held by \
             {} could not be established); the claim may look stale to other sessions",
            task.id, claim.session
        ));
    }
    // Refresh only our live claim, and move it to this checkout (docs/project-operations.md).
    follow_holder(&mut ctx, &task.id, Some(&me), "the note landed");
    Ok(id_out(ctx, &task))
}

pub fn close(
    mut ctx: Ctx,
    id: String,
    to: Status,
    message: Option<String>,
    force: bool,
) -> Result<Output> {
    if let Some(message) = &message {
        refuse_reserved_note(message, "message")?;
    }
    let mut task = load(&mut ctx, &id)?;
    transition(&mut ctx, &mut task, to, force)?;
    if let Some(message) = &message
        && !ctx.recovered
    {
        let owner = owner_name(&ctx.project)?;
        append_stamped_note(&mut ctx, &mut task, &owner, message)?;
    }
    if let Some(message) = &message {
        let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
        let cited = crate::related::new_citations(
            &ctx.registry,
            Some(&task.body),
            &task.body,
            &[message.as_str()],
        );
        let change = crate::related::RelatedChange::default();
        let link_warnings = crate::related::link_citations(
            &ctx.project,
            &ctx.registry,
            &resolver,
            &mut task,
            &cited,
            &change,
        )?;
        ctx.warnings.extend(link_warnings);
    }
    save(&mut ctx, &mut task)?;
    Ok(id_out(ctx, &task))
}

pub fn block(ctx: Ctx, id: String, message: Option<String>) -> Result<Output> {
    close(ctx, id, Status::Blocked, message, false)
}

pub fn unblock(mut ctx: Ctx, id: String) -> Result<Output> {
    let mut task = load(&mut ctx, &id)?;
    if task.status != Status::Blocked {
        return Err(Error::InvalidTransition(
            task.status.as_str().into(),
            "todo (unblock requires blocked)".into(),
        ));
    }
    transition(&mut ctx, &mut task, Status::Todo, false)?;
    save(&mut ctx, &mut task)?;
    Ok(id_out(ctx, &task))
}

/// A goal is shelved only after its open descendants are; `ready` reads each child's own
/// status, so shelving the goal alone would hide it while its children stayed eligible.
pub fn shelve(
    mut ctx: Ctx,
    id: String,
    wake: String,
    wake_on: Vec<String>,
    defer: String,
) -> Result<Output> {
    let mut task = load(&mut ctx, &id)?;
    crate::format::validate_line("wake condition", &wake)?;
    let checkpoint =
        crate::defer::Defer::resolve(&defer, crate::time::parse(&crate::time::now())?.date())?;
    let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let mut targets = Vec::new();
    for value in wake_on {
        let given = super::parse_id(&ctx.registry, &ctx.shorthand, &value)?;
        let found = crate::dependency::resolve_canonical(&ctx.registry, &given, |id| {
            resolver.resolve_canonical_task(id)
        })?
        .ok_or_else(|| Error::UnresolvableId(given.to_string()))?;
        let target = ctx.registry.canonical_id(&found.id);
        if target == task.id {
            return Err(Error::Validation(format!(
                "{} cannot wake on itself",
                task.id
            )));
        }
        if targets.contains(&target) {
            continue;
        }
        // A decayed target wakes nothing, so the shelf is not eligible yet.
        if !found.status.is_open() && !crate::decayed::is_decayed(&found) {
            ctx.warnings.push(format!(
                "{target} is already closed; the shelf is immediately eligible for review"
            ));
        }
        targets.push(target);
    }
    let all = ctx.project.scan()?;
    let unshelved: Vec<String> = crate::hierarchy::open_descendants(&all, &task.id, &ctx.registry)
        .iter()
        .filter(|descendant| descendant.status != Status::Shelved)
        .map(|descendant| descendant.id.to_string())
        .collect();
    if !unshelved.is_empty() {
        return Err(Error::OpenDescendants(
            task.id.to_string(),
            format!("{} (shelve or close them first)", unshelved.join(", ")),
        ));
    }
    transition(&mut ctx, &mut task, Status::Shelved, false)?;
    task.defer = Some(checkpoint);
    let dropped: Vec<TaskId> = task
        .wake_on
        .iter()
        .filter(|old| {
            let old_canonical = ctx.registry.canonical_id(old);
            !targets
                .iter()
                .any(|new| ctx.registry.canonical_id(new) == old_canonical)
        })
        .cloned()
        .collect();
    crate::related::carry_wake_targets(&ctx.registry, &mut task, dropped);
    task.wake_on = targets;
    let owner = owner_name(&ctx.project)?;
    append_note(&mut task, &owner, &format!("shelved: {wake}"))?;
    let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let cited =
        crate::related::new_citations(&ctx.registry, Some(&task.body), &task.body, &[&wake]);
    let change = crate::related::RelatedChange::default();
    let link_warnings = crate::related::link_citations(
        &ctx.project,
        &ctx.registry,
        &resolver,
        &mut task,
        &cited,
        &change,
    )?;
    ctx.warnings.extend(link_warnings);
    save(&mut ctx, &mut task)?;
    Ok(id_out(ctx, &task))
}

pub fn unshelve(mut ctx: Ctx, id: String) -> Result<Output> {
    let mut task = load(&mut ctx, &id)?;
    if task.status != Status::Shelved {
        return Err(Error::InvalidTransition(
            task.status.as_str().into(),
            "idea (unshelve requires shelved)".into(),
        ));
    }
    transition(&mut ctx, &mut task, Status::Idea, false)?;
    let owner = owner_name(&ctx.project)?;
    append_note(&mut task, &owner, "unshelved")?;
    save(&mut ctx, &mut task)?;
    Ok(id_out(ctx, &task))
}
