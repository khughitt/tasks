use super::{Ctx, apply_fields, create};
use crate::cli::FieldArgs;
use crate::error::{Error, Result};
use crate::format::validate_line;
use crate::model::{Status, Task};
use crate::output::{AddOut, Output};
use crate::repo::Project;

/// A new task in `project` with a fresh id, timestamps of now, and every other field at
/// its default. The single constructor behind `add` and `feedback`, so a file created
/// in another project is shaped exactly as one created locally. `agent` is the resolved
/// creation stamp (`creation_agent`), passed in so both creators share one rule.
pub fn blank(
    project: &Project,
    title: String,
    status: Status,
    agent: Option<String>,
) -> Result<Task> {
    let now = crate::time::now();
    Ok(Task {
        format: 1,
        open_decisions: Vec::new(),
        entries: Vec::new(),
        note_archives: Vec::new(),
        wake_on: Vec::new(),
        id: project.new_id()?,
        title,
        long_title: None,
        tldr: None,
        status,
        priority: 2,
        size: None,
        complexity: None,
        process: None,
        parallel: false,
        lane: false,
        reviewed: false,
        awaiting_user: false,
        reviewed_at: None,
        closed: None,
        needs: vec![],
        every: None,
        defer: None,
        owner: None,
        created: now.clone(),
        updated: now,
        started: None,
        completed: None,
        last_done: None,
        depends: vec![],
        related: vec![],
        follows: vec![],
        pieces: vec![],
        parent: None,
        tags: vec![],
        source: None,
        model: None,
        agent,
        origin: None,
        spec: None,
        plan: None,
        step: None,
        moved_to: None,
        moved_from: None,
        body: String::new(),
        refs: vec![],
        notes: vec![],
    })
}

/// Tasks in `project` already carrying exactly this `source` and a matching title, lowest
/// id first. A task matches when the set {given title, given long_title} meets the set
/// {its title, its long_title}, so a record whose title was shortened (the old sentence
/// kept as `long_title`) still matches a refiling of that sentence. Every status counts:
/// refiling something already done or dropped is precisely the duplicate this exists to
/// catch. Equality is exact, because the key has to be something a caller can reproduce
/// byte for byte, not something that merely looks alike.
fn duplicates_of(
    project: &Project,
    source: &str,
    title: &str,
    long_title: Option<&str>,
) -> Result<Vec<Task>> {
    let given = |text: &str| text == title || long_title == Some(text);
    let mut found: Vec<Task> = project
        .scan()?
        .into_iter()
        .filter(|task| {
            task.source.as_deref() == Some(source)
                && (given(&task.title) || task.long_title.as_deref().is_some_and(given))
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

pub fn run(
    mut ctx: Ctx,
    title: String,
    status: String,
    origin_session: Option<String>,
    mut fields: FieldArgs,
) -> Result<Output> {
    // Validated before anything is read or written.
    let origin = fields.origin.take();
    let attribution = super::Attribution::parse(origin.as_deref(), origin_session.as_deref())?;
    let status = Status::parse(&status)?;
    if !matches!(status, Status::Idea | Status::Todo) {
        return Err(Error::Validation(
            "add accepts --status idea or todo".into(),
        ));
    }
    // The context's lock keeps the duplicate check and create in one critical section.
    if let Some(source) = &fields.source {
        validate_line("source", source)?;
        let existing = duplicates_of(&ctx.project, source, &title, fields.long_title.as_deref())?;
        if let Some(task) = existing.first() {
            ctx.warnings.push(format!(
                "{} already carries this source and title; reused it, wrote nothing",
                task.id
            ));
            if existing.len() > 1 {
                let rest: Vec<String> = existing[1..]
                    .iter()
                    .map(|task| task.id.to_string())
                    .collect();
                ctx.warnings.push(format!(
                    "{} other task(s) carry the same source and title: {}",
                    rest.len(),
                    rest.join(", ")
                ));
            }
            super::finish(&mut ctx);
            warn_missing_tldr(fields.tldr.is_none(), &mut ctx.warnings);
            return Ok(Output::Add(AddOut {
                id: task.id.to_string(),
                action: "reused".into(),
                at: None,
                warnings: ctx.warnings,
            }));
        }
    }
    let agent = super::creation_agent(fields.agent.as_deref(), &mut ctx.warnings)?;
    let mut task = blank(&ctx.project, title, status, agent)?;
    task.origin = attribution.origin;
    apply_fields(&mut ctx, &mut task, &fields, None)?;
    let related_change = crate::related::RelatedChange {
        added: task.related.clone(),
        follows_removed: Vec::new(),
        removed: Vec::new(),
        cleared: false,
        editor_changed: false,
    };
    let resolver = crate::resolve::Resolver::new(&ctx.project, &ctx.registry, &ctx.host);
    let cited = crate::related::new_citations(&ctx.registry, None, &task.body, &[]);
    let mut stamp_warnings = Vec::new();
    let stamp = super::occurrence_stamp(&mut stamp_warnings);
    let at = task.created.clone();
    super::append_occurrence_note(
        &mut task,
        &at,
        "add",
        "created",
        &stamp,
        attribution.origin,
        attribution.session,
    )?;
    super::record_new_local_doc_links(&ctx, &task, None, false, false, &[])?;
    let (warnings, commit_lock) = create(&ctx.project, &ctx.registry, &mut task, |draft| {
        crate::related::link_citations(
            &ctx.project,
            &ctx.registry,
            &resolver,
            draft,
            &cited,
            &related_change,
        )
    })?;
    ctx.commit_lock = commit_lock;
    ctx.warnings.extend(warnings);
    ctx.warnings.extend(stamp_warnings);
    super::finish(&mut ctx);
    warn_missing_tldr(fields.tldr.is_none(), &mut ctx.warnings);
    Ok(Output::Add(AddOut {
        id: task.id.to_string(),
        action: "created".into(),
        at: Some(at),
        warnings: ctx.warnings,
    }))
}

pub(super) fn warn_missing_tldr(missing: bool, warnings: &mut Vec<String>) {
    if missing {
        warnings.push(format!("tldr_missing: {}", crate::format::TLDR_MISSING));
    }
}
