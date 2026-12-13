use super::{Attribution, Ctx};
use crate::config::HostConfig;
use crate::error::{Error, Result};
use crate::format::{validate_body, validate_line, validate_task};
use crate::model::{Origin, Status, Task, TaskId};
use crate::output::{FeedbackOut, Output};
use crate::registry::Registry;
use crate::repo::Project;
use crate::similarity::Match;
use std::sync::Arc;

pub const CATEGORIES: [&str; 4] = ["friction", "gap", "idea", "positive"];

/// The reporter of feedback filed outside every project (docs/project-operations.md).
/// Longer than any prefix may be, so it never names a project.
pub const UNREGISTERED: &str = "unregistered";

/// The context and reporter for `feedback`: the project the command stands in, or,
/// outside every project, the target alone with the reporter [`UNREGISTERED`]. Only *no
/// project* falls through; a checkout whose config cannot be read is still an error.
/// Acceptance is left to `run`, which checks it once for either path.
pub fn open(
    dir: Option<&std::path::Path>,
    target: &str,
    host: Arc<HostConfig>,
) -> Result<(Ctx, String)> {
    match super::open_ctx(dir, host.clone()) {
        Ok(ctx) => {
            let reporter = ctx.project.prefix.clone();
            Ok((ctx, reporter))
        }
        Err(Error::NoProject(_)) => {
            let registry = Registry::load()?;
            let shorthand = crate::shorthand::Shorthand::new(super::start_dir(dir)?);
            let project =
                crate::scope::open_registered(&registry, target, crate::scope::Origin::Prefix)?;
            let routing = super::Routing::Registered(target.to_string());
            Ok((
                Ctx::new(project, registry, routing, shorthand, host.clone()),
                UNREGISTERED.to_string(),
            ))
        }
        Err(error) => Err(error),
    }
}

/// Every registered, reachable, unretired project, with its declared `[feedback] scope`
/// when present, read from its config alone: a retired project refuses the report anyway.
/// Never a task file: a malformed task anywhere must not hide a target.
pub fn owners(registry: &Registry) -> Vec<(String, Option<String>)> {
    let mut found = Vec::new();
    let dirs = registry
        .projects
        .keys()
        .filter_map(|prefix| crate::scope::config_dir(registry, prefix).map(|dir| (prefix, dir)));
    for (prefix, dir) in dirs {
        if !crate::scope::is_reachable(registry, prefix).unwrap_or(false) {
            continue;
        }
        if let Ok(project) = Project::open(&dir)
            && project.retired.is_none()
        {
            found.push((prefix.clone(), project.feedback));
        }
    }
    found
}

/// The owner a report goes to: a registered project.
pub fn locate_target(registry: &Registry, prefix: &str) -> Result<Project> {
    crate::scope::open_registered(registry, prefix, crate::scope::Origin::Prefix)
}

pub const NOTE_AUTHOR: &str = "feedback";

pub fn is_open_feedback(task: &Task) -> bool {
    task.status.is_open() && task.tags.iter().any(|tag| tag == "feedback")
}

/// A feedback task that decayed: a recurrence revives it (docs/task-model.md).
fn is_decayed_feedback(task: &Task) -> bool {
    crate::decayed::is_decayed(task) && task.tags.iter().any(|tag| tag == "feedback")
}

/// The tags this command writes, which `check` holds as defined on feedback records in
/// every project whatever its dictionary says. `from:` is judged by syntax
/// alone: the registry is per host, so the source may be absent, unregistered, or renamed
/// where the record is checked.
pub fn writes_tag(task: &Task, tag: &str) -> bool {
    task.tags.iter().any(|existing| existing == "feedback")
        && (tag == "feedback"
            || CATEGORIES.contains(&tag)
            || tag
                .strip_prefix("from:")
                .is_some_and(|from| from == UNREGISTERED || crate::model::is_valid_prefix(from)))
}

/// The input checks, run before any project is opened so that a bad category, summary, or
/// body is reported the same way inside a project and outside every project.
pub fn validate(summary: &str, long_title: Option<&str>, category: &str, body: &str) -> Result<()> {
    if !CATEGORIES.contains(&category) {
        return Err(Error::Validation(format!(
            "category must be one of {}",
            CATEGORIES.join(", ")
        )));
    }
    validate_line("summary", summary)?;
    crate::format::validate_title_width(summary)?;
    if let Some(long_title) = long_title {
        validate_line("long_title", long_title)?;
    }
    if crate::similarity::tokens(summary).is_empty() {
        return Err(Error::Validation(
            "summary needs at least one word of three or more letters or digits".into(),
        ));
    }
    validate_body(body)
}

/// Files the report; `summary`, `category`, and `body` have passed [`validate`].
#[allow(clippy::too_many_arguments)]
pub fn run(
    mut ctx: Ctx,
    reporter: String,
    project: String,
    summary: String,
    category: String,
    body: String,
    tldr: Option<String>,
    long_title: Option<String>,
    recur: Option<String>,
    new: bool,
    attribution: Attribution<'_>,
    start: &std::path::Path,
) -> Result<Output> {
    let from = format!("from:{reporter}");
    let missing_tldr = tldr.is_none();
    ctx.project = locate_target(&ctx.registry, &project)?;
    // A recurrence on a decayed task revives it first, under the revive writer's own
    // locks, so the existing path below finds it open.
    if let Some(id) = decayed_match(&ctx, recur.as_deref(), new, &summary, long_title.as_deref())? {
        let outcome =
            super::revive::revive_ids(&ctx.registry, &ctx.host, start, std::slice::from_ref(&id))?;
        ctx.warnings.extend(outcome.warnings);
        let to = outcome
            .revived
            .iter()
            .find(|revived| revived.id == id)
            .map_or("open", |revived| revived.status.as_str());
        ctx.warnings.push(format!(
            "revived {id} to {to}: this report recurs on it, and it had decayed"
        ));
    }
    // Only the target is locked, even when the reporter shares its prefix. Routing by the
    // name asked for lets a rename during the wait resolve through its alias, as before.
    super::lock_and_revalidate(&mut ctx, &super::Routing::Registered(project.clone()))?;
    let owner = ctx.project.prefix.clone();
    let target = &ctx.project;

    // (id, automatic): an automatic match must still carry the same title when written.
    // Only the automatic branch scans the target; --recur reads one task and --new reads
    // none, so an unrelated malformed file there cannot block an explicit request.
    let existing: Option<(TaskId, bool)> = match (&recur, new) {
        (Some(id), _) => {
            let id = super::parse_id(&ctx.registry, &ctx.shorthand, id)?;
            let not_feedback =
                || Error::Validation(format!("{id} is not an open feedback task in {owner:?}"));
            let task = match target.read_task(&id) {
                Ok(task) => task,
                Err(Error::TaskNotFound(_)) => return Err(not_feedback()),
                Err(error) => return Err(error),
            };
            super::guard_write(&ctx.registry, &ctx.shorthand, &task)?;
            if !is_open_feedback(&task) {
                return Err(not_feedback());
            }
            Some((id, false))
        }
        (None, true) => None,
        (None, false) => {
            let candidates: Vec<Task> = target
                .scan()?
                .into_iter()
                .filter(is_open_feedback)
                .collect();
            let wanted = crate::similarity::title_tokens(&summary, long_title.as_deref());
            match crate::similarity::find(&wanted, &candidates) {
                Match::Exact(id) => Some((id, true)),
                Match::None => None,
                Match::Ambiguous(candidates) => {
                    let listed: Vec<String> = candidates
                        .iter()
                        .map(|(id, title)| format!("{id} ({title:?})"))
                        .collect();
                    return Err(Error::Ambiguous(format!(
                        "matching open feedback exists: {}; rerun with --recur <id> or --new",
                        listed.join(", ")
                    )));
                }
            }
        }
    };
    let (task, action, at) = match existing {
        Some((id, automatic)) => {
            let (task, at) = recur_into(
                &mut ctx,
                &id,
                automatic,
                &summary,
                long_title.as_deref(),
                &body,
                &category,
                &from,
                &reporter,
                attribution,
            )?;
            // Current contract (docs/project-operations.md): a holder's recurrence follows the owner's registered
            // root, where it landed. `recur_into` saved its own pruned store first.
            super::follow_holder(&mut ctx, &task.id, None, "the recurrence landed");
            if tldr.is_some() {
                ctx.warnings.push(format!(
                    "--tldr sets only a new task's tldr; {} recurred and keeps its own (`tasks edit {} --tldr` to change it)",
                    task.id, task.id
                ));
            }
            if long_title.is_some() {
                ctx.warnings.push(format!(
                    "--long-title sets only a new task's long title; {} recurred and keeps its own",
                    task.id
                ));
            }
            (task, "recurred", at)
        }
        None => {
            let stamp = super::occurrence_stamp(&mut ctx.warnings);
            let (task, commit_lock) = create(
                &ctx.project,
                &ctx.registry,
                summary,
                body,
                tldr,
                long_title,
                &category,
                &from,
                &stamp,
                attribution,
                &mut ctx.warnings,
            )?;
            ctx.commit_lock = commit_lock;
            let at = task.created.clone();
            (task, "created", at)
        }
    };
    let path = ctx.project.task_path(&task.id);
    let committed = super::finish(&mut ctx);
    ctx.warnings.push(if committed.contains(&path) {
        format!(
            "filed as {} in {} and committed there; a maintainer there triages it",
            path.display(),
            ctx.project.root.display()
        )
    } else {
        format!(
            "filed as uncommitted {} in {}; a maintainer there reviews and commits it",
            path.display(),
            ctx.project.root.display()
        )
    });
    super::add::warn_missing_tldr(missing_tldr, &mut ctx.warnings);
    Ok(Output::Feedback(FeedbackOut {
        id: task.id.to_string(),
        action: action.into(),
        path: path.display().to_string(),
        at: Some(at),
        warnings: ctx.warnings,
    }))
}

/// The decayed feedback task this report recurs on, read before any lock: the one
/// `--recur` names, or, when no open feedback matches, the one decayed feedback task
/// that does. Several decayed matches are ambiguous, as several open ones are.
fn decayed_match(
    ctx: &Ctx,
    recur: Option<&str>,
    new: bool,
    summary: &str,
    long_title: Option<&str>,
) -> Result<Option<TaskId>> {
    let target = &ctx.project;
    match (recur, new) {
        (Some(id), _) => {
            let id = super::parse_id(&ctx.registry, &ctx.shorthand, id)?;
            match target.read_task(&id) {
                Ok(task) if is_decayed_feedback(&task) => Ok(Some(id)),
                Ok(_) | Err(Error::TaskNotFound(_)) => Ok(None),
                Err(error) => Err(error),
            }
        }
        (None, true) => Ok(None),
        (None, false) => {
            let all = target.scan()?;
            let wanted = crate::similarity::title_tokens(summary, long_title);
            let open: Vec<Task> = all
                .iter()
                .filter(|t| is_open_feedback(t))
                .cloned()
                .collect();
            if !matches!(crate::similarity::find(&wanted, &open), Match::None) {
                return Ok(None);
            }
            let decayed: Vec<Task> = all.into_iter().filter(is_decayed_feedback).collect();
            match crate::similarity::find(&wanted, &decayed) {
                Match::Exact(id) => Ok(Some(id)),
                Match::None => Ok(None),
                Match::Ambiguous(candidates) => {
                    let listed: Vec<String> = candidates
                        .iter()
                        .map(|(id, title)| format!("{id} ({title:?})"))
                        .collect();
                    Err(Error::Ambiguous(format!(
                        "matching decayed feedback exists: {}; rerun with --recur <id> or --new",
                        listed.join(", ")
                    )))
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn create(
    target: &Project,
    registry: &Registry,
    summary: String,
    body: String,
    tldr: Option<String>,
    long_title: Option<String>,
    category: &str,
    from: &str,
    stamp: &super::Stamp,
    attribution: Attribution<'_>,
    warnings: &mut Vec<String>,
) -> Result<(Task, Option<crate::record_commit::CommitLock>)> {
    let agent = super::creation_agent(None, warnings)?;
    let mut task = super::add::blank(target, summary, Status::Idea, agent)?;
    task.tags = vec!["feedback".into(), category.into(), from.into()];
    task.body = body;
    if tldr.is_some() || long_title.is_some() {
        crate::entries::promote_for_titles(&mut task)?;
    }
    task.tldr = tldr;
    task.long_title = long_title;
    task.origin = attribution.origin;
    let at = task.created.clone();
    super::append_occurrence_note(
        &mut task,
        &at,
        NOTE_AUTHOR,
        "created",
        stamp,
        attribution.origin,
        attribution.session,
    )?;
    let ((), commit_lock) = super::create(target, registry, &mut task, |_| Ok(()))?;
    Ok((task, commit_lock))
}

#[allow(clippy::too_many_arguments)]
fn recur_into(
    ctx: &mut Ctx,
    id: &TaskId,
    automatic: bool,
    summary: &str,
    long_title: Option<&str>,
    body: &str,
    category: &str,
    from: &str,
    prefix: &str,
    attribution: Attribution<'_>,
) -> Result<(Task, String)> {
    if !body.is_empty() && body.contains(['\n', '\r']) {
        return Err(Error::Validation(
            "--body must be a single line: recurring feedback appends the body as a single-line detail note; provide one line"
                .into(),
        ));
    }
    // Current contract (docs/project-operations.md): under the target's lock, before anything is appended.
    let (loaded, raw) = ctx.project.read_task_with_raw(id)?;
    super::refuse_stale_copy(ctx, &loaded, &raw, super::Writer::Feedback)?;
    // The match was made against a snapshot. Every guarded read re-checks that the task
    // is still open feedback and, for an automatic match, still has the same title, so a
    // task that was closed, retagged, or renamed in between is never appended to.
    let wanted = automatic.then(|| crate::similarity::title_tokens(summary, long_title));
    let (registry, shorthand) = (&ctx.registry, &ctx.shorthand);
    let eligible = move |task: &Task| -> Result<()> {
        super::guard_write(registry, shorthand, task)?;
        if !is_open_feedback(task) {
            return Err(Error::Validation(format!(
                "{} is no longer open feedback; rerun to file afresh",
                task.id
            )));
        }
        if let Some(wanted) = &wanted
            && !crate::similarity::matches_title(wanted, task)
        {
            return Err(Error::Validation(format!(
                "{} was renamed since it matched; rerun",
                task.id
            )));
        }
        Ok(())
    };
    let stamp = super::occurrence_stamp(&mut ctx.warnings);
    let mut claims = crate::claims::ClaimStore::load(&ctx.project.prefix)?;
    let mut occurrence_at = String::new();
    // Pushed after the update, once, so a `guarded_update` retry cannot repeat it.
    let mut unchanged_for: Option<Origin> = None;
    // Fixed author: the reporter's TASKS_OWNER, branch, or user name must not leak into
    // the owner's public file. The reporting project is already in the note text.
    let task = guarded_update(&ctx.project, &ctx.registry, id, eligible, |task| {
        let at = crate::time::now();
        super::append_occurrence_note(
            task,
            &at,
            NOTE_AUTHOR,
            &format!("feedback from {prefix}: {summary}"),
            &stamp,
            attribution.origin,
            attribution.session,
        )?;
        let (origin, warn) = recur_origin(task.origin, attribution.origin);
        task.origin = origin;
        unchanged_for = attribution.origin.filter(|_| warn);
        occurrence_at = at;
        if !body.is_empty() {
            super::append_note_with_stamp(
                task,
                NOTE_AUTHOR,
                &format!("detail from {prefix}: {body}"),
                &stamp,
            )?;
        }
        for tag in [from, category] {
            if !task.tags.iter().any(|existing| existing == tag) {
                task.tags.push(tag.to_string());
            }
        }
        Ok(())
    })?;
    if let Some(said) = unchanged_for {
        ctx.warnings.push(format!(
            "origin unchanged: {id} has no recorded origin and this occurrence says {}; the owner's scope pass can set it with `tasks edit {id} --origin` once its occurrences are read",
            said.as_str()
        ));
    }
    claims.prune_dead();
    if let Err(error) = claims.save() {
        ctx.warnings.push(format!(
            "{} was saved, but stale claims could not be pruned ({error})",
            task.id
        ));
    }
    Ok((task, occurrence_at))
}

/// The record's origin after a recurrence labelled `occurrence`, and whether to warn that
/// an unknown origin was left unknown (docs/task-model.md). An absent label changes nothing, a
/// known field combines, and an absent field is never set from a label.
pub fn recur_origin(field: Option<Origin>, occurrence: Option<Origin>) -> (Option<Origin>, bool) {
    match (field, occurrence) {
        (field, None) => (field, false),
        (None, Some(_)) => (None, true),
        (Some(field), Some(said)) => (Some(field.combine(said)), false),
    }
}

/// Read, check `eligible`, mutate, and replace `id` in `target`, retrying from the read
/// when the file changed between the read and the moment before the replace. Gives up
/// after eight rounds with `concurrent_modification`. `eligible` runs on every read, so a
/// decision made on an earlier snapshot is re-validated against what is actually about
/// to be rewritten. The same checks as `save` run before the write: `validate_task`, the
/// project's doc roots, and, inside `write_task`, the parent.
pub fn guarded_update(
    target: &Project,
    registry: &Registry,
    id: &TaskId,
    eligible: impl Fn(&Task) -> Result<()>,
    mut mutate: impl FnMut(&mut Task) -> Result<()>,
) -> Result<Task> {
    for _ in 0..8 {
        let (mut task, raw) = target.read_task_with_raw(id)?;
        eligible(&task)?;
        mutate(&mut task)?;
        task.updated = crate::time::after(&task.updated)?;
        validate_task(&task)?;
        target.validate_docs(&task)?;
        if target.read_raw(id)? != raw {
            continue;
        }
        target.write_task(registry, &task)?;
        return Ok(task);
    }
    Err(Error::ConcurrentModification(
        id.to_string(),
        "another writer kept changing it; retry".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recur_origin_follows_the_table() {
        use Origin::{Agent, Mixed, User};
        assert_eq!(recur_origin(Some(User), None), (Some(User), false));
        assert_eq!(recur_origin(None, None), (None, false));
        assert_eq!(recur_origin(None, Some(User)), (None, true));
        assert_eq!(recur_origin(Some(User), Some(User)), (Some(User), false));
        assert_eq!(recur_origin(Some(Agent), Some(Agent)), (Some(Agent), false));
        assert_eq!(recur_origin(Some(User), Some(Agent)), (Some(Mixed), false));
        assert_eq!(recur_origin(Some(Mixed), Some(User)), (Some(Mixed), false));
        assert_eq!(recur_origin(Some(Mixed), Some(Agent)), (Some(Mixed), false));
    }

    #[test]
    fn guarded_update_retries_after_a_concurrent_write_and_gives_up_eventually() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::init(dir.path(), "tst", None).unwrap();
        let registry = Registry::default();
        let mut seed =
            super::super::add::blank(&project, "seed".into(), Status::Idea, None).unwrap();
        super::super::create(&project, &registry, &mut seed, |_| Ok(())).unwrap();
        assert!(seed.agent.is_none());
        let id = seed.id.clone();

        let always = |_: &Task| Ok(());
        let mut calls = 0;
        let task = guarded_update(&project, &registry, &id, always, |task| {
            calls += 1;
            if calls == 1 {
                seed.title = "changed underneath".into();
                project.write_task(&registry, &seed).unwrap();
            }
            task.tags.push(format!("round-{calls}"));
            Ok(())
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(task.title, "changed underneath");
        assert_eq!(task.tags.last().unwrap(), "round-2");
        assert_eq!(
            project.read_task(&id).unwrap().tags.last().unwrap(),
            "round-2"
        );

        // eligibility is judged on the fresh read, not on the snapshot the caller had
        seed.status = crate::model::Status::Done;
        project.write_task(&registry, &seed).unwrap();
        let before = project.read_raw(&id).unwrap();
        let error = guarded_update(
            &project,
            &registry,
            &id,
            |task| {
                if task.status.is_open() {
                    Ok(())
                } else {
                    Err(Error::Validation("closed".into()))
                }
            },
            |task| {
                task.tags.push("never".into());
                Ok(())
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), "validation");
        assert_eq!(project.read_raw(&id).unwrap(), before, "nothing written");
        seed.status = crate::model::Status::Idea;

        let mut rounds = 0;
        let error = guarded_update(&project, &registry, &id, always, |_| {
            rounds += 1;
            seed.priority = (rounds % 5) as u8;
            project.write_task(&registry, &seed).unwrap();
            Ok(())
        })
        .unwrap_err();
        assert_eq!(rounds, 8);
        assert_eq!(error.kind(), "concurrent_modification");
    }
}
