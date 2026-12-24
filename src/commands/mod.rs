mod actions;
pub mod add;
pub mod archive_notes;
pub mod attach;
pub mod attachments;
pub mod blob;
pub mod blockers;
pub mod check;
pub mod claims;
pub mod commit;
mod context;
mod decay;
pub mod decision;
pub mod dep;
pub mod doc;
pub mod docs;
pub mod edit;
pub mod export;
pub mod feedback;
mod frontier;
pub mod goals;
pub mod graph;
pub mod group;
pub(crate) mod hooks;
pub mod identity;
pub mod init;
pub(crate) mod intent;
pub mod lanes;
pub mod list;
mod migrate;
pub(crate) mod move_;
mod mutate;
pub(crate) mod next;
mod occupants;
mod ownership;
pub mod park;
pub mod parked;
pub(crate) mod prime;
pub mod projects;
pub mod quiet;
mod quiet_check;
pub(crate) mod ready;
mod recent;
mod records;
mod recovery;
pub mod register;
pub mod release;
pub mod rename;
mod resolver;
pub mod retained;
pub mod retire;
pub(crate) mod revive;
pub mod root;
pub mod sample;
pub(crate) mod select;
pub mod show;
pub mod status;
pub mod tags;
pub mod tree;
pub mod unregister;
pub mod where_;

pub use context::*;
pub use mutate::*;
pub use occupants::*;
pub use ownership::*;

use crate::cli::{Cli, Command, GroupAction, ScopeArgs};
use crate::config::HostConfig;
use crate::error::{Error, Result};
use crate::filter::{TextMatch, TextQuery};
use crate::model::Status;
use crate::output::Output;
use std::path::Path;
use std::sync::Arc;

/// The `--no-fetch` switch of the read commands that may consult a document provider.
fn fetch(no_fetch: bool) -> crate::resolve::Fetch {
    if no_fetch {
        crate::resolve::Fetch::Disabled
    } else {
        crate::resolve::Fetch::Allowed
    }
}

fn dispatch(
    cli: Cli,
    host: Option<Arc<HostConfig>>,
    format: crate::output::Format,
    paint_tags: bool,
) -> Result<Output> {
    if let Command::Attachments { paths } = cli.command {
        return attachments::run(cli.dir.as_deref(), paths);
    }
    if let Command::Records { action } = &cli.command {
        return records::run(cli.dir.as_deref(), action);
    }
    let host =
        host.ok_or_else(|| Error::Config("ordinary invocation has no host configuration".into()))?;
    let dir = cli.dir.as_deref();
    match cli.command {
        Command::Hook { .. } => Err(Error::Config(
            "hook invocation missed protocol entry".into(),
        )),
        Command::Records { action } => records::run(dir, &action),
        Command::Retained { action } => retained::dispatch(dir, action, host.clone()),
        Command::Decision { action } => decision::dispatch(dir, action, host.clone()),
        Command::Intent { action } => intent::dispatch(dir, action, host),
        Command::Attachments { paths } => attachments::run(dir, paths),
        Command::Init {
            prefix,
            checkout,
            records,
            force,
        } => init::run(dir, prefix, checkout, records, force),
        Command::Where { path } => where_::run(path, dir),
        Command::Rename {
            old,
            new,
            explain,
            adopt,
        } => rename::run(dir, old, new, explain, adopt, &host),
        Command::Move { id, to, explain } => move_::run(dir, &id, &to, explain, host.clone()),
        Command::Migrate {
            list,
            to,
            draft,
            explain,
        } => migrate::run(dir, list, to, draft, explain, host.clone()),
        Command::Register { prefixes, explain } => register::run(prefixes, explain),
        Command::Notices => register::notices(),
        Command::Unregister { prefix } => unregister::run(prefix),
        Command::Retire { successor, reason } => {
            let project = open_ctx(dir, host.clone())?.project;
            let prefix = project.prefix.clone();
            let retired = retire::retire(project, successor, reason, &host)?;
            Ok(Output::Retire(crate::output::RetireOut {
                prefix,
                retired: Some(retired),
                warnings: Vec::new(),
            }))
        }
        Command::Unretire => {
            let project = open_ctx(dir, host.clone())?.project;
            let prefix = project.prefix.clone();
            retire::unretire(project)?;
            Ok(Output::Retire(crate::output::RetireOut {
                prefix,
                retired: None,
                warnings: Vec::new(),
            }))
        }
        Command::Projects {
            sort,
            reverse,
            limit,
            closed,
            paths,
        } => projects::run(dir, &sort, reverse, limit, closed, paths),
        Command::Group { action } => match action {
            GroupAction::Set { name, prefixes } => group::set(name, prefixes),
            GroupAction::Rm { name } => group::rm(name),
        },
        Command::Groups => group::list(dir),
        Command::Root { id } => root::run(id, dir),
        Command::Resolve {
            inputs,
            stdin,
            all,
            freshness,
        } => resolver::run(inputs, stdin, all, freshness, dir),
        Command::Identity { action } => match action {
            crate::cli::IdentityAction::Refresh {
                prefixes,
                all,
                from,
            } => identity::run(prefixes, all, from.as_deref(), dir),
        },
        Command::Add {
            title,
            status,
            project,
            origin_session,
            fields,
        } => {
            // An explicit target replaces the lookup, and `add` validates
            // every field against whichever project it is handed.
            crate::format::validate_title_width(&title)?;
            let ctx = open_project_write_ctx(dir, project, host.clone())?;
            add::run(ctx, title, status, origin_session, fields)
        }
        Command::Show {
            id,
            no_fetch,
            all_projects,
            summary,
        } => {
            let mut out = show::run(
                open_id_ctx(dir, &id, host.clone())?,
                &id,
                fetch(no_fetch),
                all_projects,
                paint_tags,
            )?;
            if summary {
                show::summary::apply(&mut out, dir, &id, no_fetch, all_projects)?;
            }
            Ok(Output::Show(Box::new(out)))
        }
        Command::Doc {
            id,
            plan,
            spec,
            target,
            no_fetch,
        } => doc::run(
            open_id_ctx(dir, &id, host.clone())?,
            id,
            match target {
                Some(name) => doc::DocTarget::parse(name),
                None if plan => doc::DocTarget::Plan,
                None if spec => doc::DocTarget::Spec,
                None => doc::DocTarget::List,
            },
            fetch(no_fetch),
        ),
        Command::Export {
            id,
            name,
            at,
            output,
            verify: _,
        } => export::run(
            open_id_ctx(dir, &id, host.clone())?,
            id,
            name,
            at,
            match output {
                Some(path) if path == Path::new("-") => export::ExportTarget::Stdout,
                Some(path) => export::ExportTarget::Path(path),
                None => export::ExportTarget::Verify,
            },
        ),
        Command::Docs {
            kinds,
            search,
            scope,
        } => {
            // Validated before the scan, so an empty phrase never reads a project.
            let text = search
                .as_deref()
                .map(|query| TextQuery::parse(query, TextMatch::Substring))
                .transpose()?;
            docs::run(open_read_ctx(dir, &scope, host.clone())?, &kinds, text)
        }
        Command::List { list: args } => list::list(
            open_filtered_read_ctx(
                dir,
                &args.scope,
                args.filter.parent.as_deref(),
                args.filter.under.as_deref(),
                host.clone(),
            )?,
            args,
            None,
            paint_tags,
        ),
        Command::Search {
            query,
            word,
            ranked,
            projects,
            list: args,
        } => {
            // Validated before the scan, so an empty query never reads a project.
            let mode = if word {
                TextMatch::WholeWord
            } else {
                TextMatch::Substring
            };
            let text = TextQuery::parse(&query, mode)?;
            let ctx = match projects.as_deref() {
                Some(prefixes) => open_selected_read_ctx(dir, prefixes, host.clone()),
                None => open_filtered_read_ctx(
                    dir,
                    &args.scope,
                    args.filter.parent.as_deref(),
                    args.filter.under.as_deref(),
                    host.clone(),
                ),
            }?;
            let search = if ranked {
                list::Search::Ranked(query)
            } else {
                list::Search::Literal(text)
            };
            list::list(ctx, args, Some(search), paint_tags)
        }
        Command::Ready {
            filter,
            limit,
            max_complexity,
            without,
            scope,
        } => ready::ready(
            open_filtered_read_ctx(
                dir,
                &scope,
                filter.parent.as_deref(),
                filter.under.as_deref(),
                host.clone(),
            )?,
            filter,
            limit,
            max_complexity,
            without.without,
            paint_tags,
        ),
        Command::Next {
            max_complexity,
            without,
            under,
            no_fetch,
            scope,
        } => next::next(
            open_filtered_read_ctx(dir, &scope, None, under.as_deref(), host.clone())?,
            max_complexity,
            without.without,
            under,
            fetch(no_fetch),
        ),
        Command::Recent(args) => recent::run(
            open_read_ctx(dir, &args.scope, host.clone())?,
            args.since,
            args.limit,
            format,
        ),
        Command::Sample {
            limit,
            older_than,
            seed,
            scope,
        } => sample::sample(
            open_read_ctx(dir, &scope, host.clone())?,
            limit,
            older_than,
            seed,
        ),
        Command::Edit { id, args } => {
            if let Some(title) = &args.title {
                crate::format::validate_title_width(title)?;
            }
            edit::run(open_id_write_ctx(dir, &id, host.clone())?, id, args)
        }
        Command::Prime {
            scope,
            closed,
            summary,
            without,
        } => {
            let full = if summary {
                Some(crate::prime_summary::full_argv(
                    &std::env::current_exe()?,
                    &std::path::absolute(start_dir(dir)?)?,
                    &scope,
                    closed,
                    &without.without,
                )?)
            } else {
                None
            };
            prime::prime(
                open_read_ctx(dir, &scope, host.clone())?,
                closed,
                without.without,
                full,
                format,
                paint_tags,
            )
        }
        Command::Revive { ids } => revive::run(dir, host.clone(), &ids),
        Command::Decay {
            scope,
            lifetime,
            apply,
        } => decay::run(
            open_read_ctx(dir, &scope, host.clone())?,
            dir,
            &lifetime,
            apply,
        ),
        Command::Lanes {
            without,
            max_complexity,
            scope,
        } => lanes::run(
            open_read_ctx(dir, &scope, host.clone())?,
            without,
            max_complexity,
        ),
        Command::Note {
            id,
            text,
            stdin,
            stamp,
            revisions,
            reviewed,
            no_reviewed,
            awaiting_user,
        } => status::note(
            open_id_write_ctx(dir, &id, host.clone())?,
            id,
            move || {
                if stdin {
                    status::read_notes(std::io::stdin().lock())
                } else {
                    Ok(vec![text.expect("clap requires text unless --stdin")])
                }
            },
            stamp,
            &revisions,
            crate::review::Review::from_flags(reviewed, no_reviewed),
            crate::review::Awaiting::from_flags(awaiting_user, false),
        ),
        Command::Attach { id, args } => {
            // Attach acquires the project mutation lock internally after any remote blob I/O
            // so network transfers never hold the records commit lock.
            attach::attach(open_id_ctx(dir, &id, host.clone())?, id, args)
        }
        Command::ArchiveNotes { id, expect } => {
            let ctx = if expect.is_some() {
                open_id_write_ctx(dir, &id, host.clone())?
            } else {
                open_id_ctx(dir, &id, host.clone())?
            };
            archive_notes::run(ctx, id, expect)
        }
        Command::Detach { id, name, why } => {
            attach::detach(open_id_write_ctx(dir, &id, host.clone())?, id, name, why)
        }
        Command::Blob { action } => match action {
            crate::cli::BlobAction::Check { id, name } => {
                blob::check(open_id_ctx(dir, &id, host.clone())?, id, name)
            }
            crate::cli::BlobAction::Repair { id, name } => {
                blob::repair(open_id_ctx(dir, &id, host.clone())?, id, name)
            }
            crate::cli::BlobAction::Prune {
                store,
                sha256,
                abandon,
            } => blob::prune(open_ctx(dir, host.clone())?, store, sha256, abandon),
            crate::cli::BlobAction::Gc { store } => blob::gc(open_ctx(dir, host.clone())?, store),
            crate::cli::BlobAction::Migrate { id, name, at } => {
                blob::migrate(open_id_ctx(dir, &id, host.clone())?, id, name, at)
            }
        },
        Command::Start {
            id,
            force,
            reason,
            claim_fence_v1,
        } => status::start(
            open_id_write_ctx(dir, &id, host.clone())?,
            id,
            force,
            reason,
            claim_fence_v1,
        ),
        Command::Park(args) => {
            let crate::cli::ParkArgs {
                id,
                next_step,
                waiting_on,
                reason,
                complexity,
                require,
                pin,
                minutes,
                decision,
                decision_kind,
                decision_origin,
                decision_text,
                artifact_repo,
                artifact_path,
                artifact_commit,
                artifact_sha256,
                by,
                source,
                on_decision,
                declaration,
            } = *args;
            park::run(
                open_id_write_ctx(dir, &id, host.clone())?,
                park::ParkRequest {
                    id,
                    next_step,
                    waiting_on,
                    reason,
                    complexity,
                    require,
                    pin,
                    minutes,
                    decision,
                    decision_kind,
                    decision_origin,
                    decision_text,
                    artifact_repo,
                    artifact_path,
                    artifact_commit,
                    artifact_sha256,
                    by,
                    source,
                    on_decision,
                    declaration,
                },
            )
        }
        Command::Done { id, message, force } => status::close(
            open_id_write_ctx(dir, &id, host.clone())?,
            id,
            Status::Done,
            message,
            force,
        ),
        Command::Drop { id, message } => status::close(
            open_id_write_ctx(dir, &id, host.clone())?,
            id,
            Status::Dropped,
            message,
            false,
        ),
        Command::Release { id, why, adopting } => {
            release::require_reason(&why)?;
            let (ctx, adopting) = release::open(dir, &id, adopting.as_deref(), host.clone())?;
            release::run(ctx, adopting, id, why)
        }
        Command::Block { id, message } => {
            status::block(open_id_write_ctx(dir, &id, host.clone())?, id, message)
        }
        Command::Unblock { id } => status::unblock(open_id_write_ctx(dir, &id, host.clone())?, id),
        Command::Shelve {
            id,
            wake,
            wake_on,
            defer,
        } => status::shelve(
            open_id_write_ctx(dir, &id, host.clone())?,
            id,
            wake,
            wake_on,
            defer,
        ),
        Command::Unshelve { id } => {
            status::unshelve(open_id_write_ctx(dir, &id, host.clone())?, id)
        }
        Command::Dep { id, on, rm } => {
            dep::run(open_id_write_ctx(dir, &id, host.clone())?, id, on, rm)
        }
        Command::Blockers(args) => {
            blockers::run(open_read_ctx(dir, &args.scope, host.clone())?, args)
        }
        Command::Graph {
            format,
            all,
            activity,
        } => graph::run(open_ctx(dir, host.clone())?, format, all, activity),
        Command::Check {
            growth,
            staged,
            scope,
        } => {
            if staged {
                let ctx = context::open_check_ctx(dir, host.clone())?;
                check::run_staged(ctx)
            } else {
                match context::open_check_scope(dir, &scope, host.clone())? {
                    context::CheckScope::Single(ctx) => check::run(*ctx, growth),
                    context::CheckScope::Wide(wide) => check::run_wide(
                        wide.projects,
                        wide.registry,
                        wide.host,
                        wide.warnings,
                        growth,
                    ),
                }
            }
        }
        Command::Commit {
            targets,
            message,
            project,
        } => commit::open_and_run(dir, targets, message, project, host.clone()),
        Command::Tree {
            selection,
            id,
            all,
            deps,
            frontier,
            priority,
            time,
            excluded_tags,
            scope,
        } => {
            let ctx = open_id_read_ctx(dir, &scope, id.as_deref(), host.clone())?;
            if frontier {
                frontier::run(ctx, id.as_deref().expect("--frontier requires an id"))
            } else if deps {
                tree::prerequisites(
                    ctx,
                    id.as_deref().expect("--deps requires an id"),
                    all,
                    format,
                )
            } else {
                tree::run(
                    ctx,
                    id,
                    all,
                    format,
                    crate::cli::FilterArgs {
                        priority,
                        time,
                        excluded_tags,
                        ..Default::default()
                    },
                    selection,
                )
            }
        }
        Command::Tags(args) => {
            let ctx = open_read_ctx(dir, &args.scope, host.clone())?;
            if args.definitions {
                tags::definitions(ctx)
            } else {
                tags::run(ctx, args.statuses, paint_tags)
            }
        }
        Command::Claims { all_projects: _ } => claims::run(format == crate::output::Format::Pretty),
        Command::Quiet(args) => {
            let crate::cli::QuietArgs {
                limit,
                project,
                all_projects: _,
                group,
                overnight,
                require,
                host: on_host,
                stale,
                valid_only,
            } = *args;
            let scope = ScopeArgs {
                all_projects: project.is_none() && group.is_none(),
                project,
                group,
            };
            let filters =
                quiet::QuietFilters::parse(overnight, &require, on_host, stale, valid_only)?;
            quiet::run(open_read_ctx(dir, &scope, host.clone())?, limit, filters)
        }
        Command::QuietCheck { id } => quiet_check::run(open_id_ctx(dir, &id, host.clone())?, &id),
        Command::Goals {
            sort,
            reverse,
            project,
            all_projects: _,
            group,
            closed,
        } => {
            let scope = ScopeArgs {
                all_projects: project.is_none() && group.is_none(),
                project,
                group,
            };
            let order = crate::goals::GoalOrder {
                sort: crate::goals::GoalSort::parse(&sort)?,
                reverse,
            };
            goals::run(open_read_ctx(dir, &scope, host.clone())?, closed, order)
        }
        Command::Feedback {
            project,
            summary,
            category,
            body,
            tldr,
            long_title,
            recur,
            new,
            origin,
            origin_session,
        } => {
            let body = body.unwrap_or_default();
            feedback::validate(&summary, long_title.as_deref(), &category, &body)?;
            let attribution = Attribution::parse(origin.as_deref(), origin_session.as_deref())?;
            let (ctx, reporter) = feedback::open(dir, &project, host.clone())?;
            feedback::run(
                ctx,
                reporter,
                project,
                summary,
                category,
                body,
                tldr,
                long_title,
                recur,
                new,
                attribution,
                &start_dir(dir)?,
            )
        }
    }
}

pub fn run(
    cli: Cli,
    host: Option<Arc<HostConfig>>,
    format: crate::output::Format,
    paint_tags: bool,
) -> Result<Output> {
    crate::history::begin_metrics();
    crate::timing::begin_command();
    let started = std::time::Instant::now();
    crate::written::begin(cli.command.commit_verb());
    let result = dispatch(cli, host, format, paint_tags);
    // A command that failed after writing leaves its files uncommitted; `prime` lists
    // them. A successful one must have reached `finish`: anything left is a write path
    // that skipped it, which the debug build refuses so the test suite catches it.
    let left = crate::written::take();
    if result.is_ok() && left.verb.is_some() {
        debug_assert!(
            left.roots.is_empty(),
            "written but never committed: {:?}",
            left.roots
        );
    }
    if std::env::var("TASKS_RETAINED_TEST_METRICS").as_deref() == Ok("1") {
        let mut metrics = crate::retained::verify::Metrics::default().finish();
        metrics.wall_ns = started.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        eprintln!(
            "retained test command metrics: {}",
            serde_json::to_string(&metrics).expect("metrics serialize")
        );
    }
    result
}
