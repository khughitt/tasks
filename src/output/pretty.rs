//! Top-level pretty dispatcher across all `Output` variants.

use crate::present;
use crate::style::{Painter, Style};

use super::contract::Output;
use super::{activity, check, frontier, goals, migrate, parked, pending, prime, projects, tables};

fn with_focus(mut text: String, focus: Option<&crate::activity::focus::Report>) -> String {
    if let Some(report) = focus {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{} omitted. {}", report.omitted, report.coverage));
    }
    text
}

pub(super) fn pretty(out: &Output, painter: &Painter, layout: &crate::table::Layout) -> String {
    match out {
        Output::RecordsRoute(out) => out.status.to_owned(),
        Output::RecordsPush(out) => {
            let mut result = format!("{} {} {}", out.status, out.reference, out.revision);
            if let Some(seconds) = out.previous_confirmation_age_seconds {
                result.push_str(&format!(" (previous confirmation {seconds}s ago)"));
            }
            result
        }
        Output::RecordsBackup(out) => {
            format!(
                "{} {} (captured {}, verified {})",
                out.status, out.capture, out.captured_at, out.verified_at
            )
        }
        Output::RetainedMutation(out) => {
            serde_json::to_string_pretty(out).expect("retained mutation serializes")
        }
        Output::RetainedState(out) => {
            serde_json::to_string_pretty(out).expect("retained state serializes")
        }
        Output::AttachmentEligibility(out) => out
            .attachments
            .iter()
            .map(|row| {
                if row.eligible {
                    format!("{}: eligible", row.path)
                } else {
                    format!(
                        "{}: ineligible\n{}",
                        row.path,
                        row.problems
                            .iter()
                            .map(|p| p.line())
                            .collect::<Vec<_>>()
                            .join("\n")
                    )
                }
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Output::Init(o) => o.prefix.clone(),
        Output::Retire(o) => match &o.retired {
            Some(r) => {
                let successor = r
                    .successor
                    .as_ref()
                    .map(|s| format!(" → {s}"))
                    .unwrap_or_default();
                format!("{} retired {}{successor}: {}", o.prefix, r.date, r.reason)
            }
            None => format!("{} is not retired", o.prefix),
        },
        Output::Move(o) => {
            // A refusal before the destination id is known carries an empty id.
            let mut text = if o.id.is_empty() {
                format!("{} ({})", o.from, o.recovery)
            } else {
                format!("{} → {} ({})", o.from, o.id, o.recovery)
            };
            for id in &o.inbound {
                text.push_str(&format!("\n  inbound: {id}"));
            }
            for (root, entries) in &o.paths {
                for entry in entries {
                    text.push_str(&format!("\n  path: {root}/{entry}"));
                }
            }
            text
        }
        Output::MigrateDraft(o) => format!("{}: {} tasks to decide", o.path, o.tasks),
        Output::Migrate(o) => migrate::render(o),
        Output::Rename(o) => o.prefix.clone(),
        Output::Id(o) => o.id.clone(),
        Output::Commit(o) => {
            if o.committed > 0 {
                format!("committed {} records", o.committed)
            } else {
                "nothing to commit".into()
            }
        }
        Output::Add(o) => o.id.clone(),
        Output::Root(o) => o.root.clone(),
        Output::Where(o) => match &o.project {
            None => "no project".into(),
            Some(p) => {
                let prefix = present::project(&p.prefix, p.color).paint(painter);
                match p.kind {
                    crate::repo::Kind::Linked => {
                        format!("{prefix} {} (linked to {})", p.root, p.checkout)
                    }
                    crate::repo::Kind::Detached => {
                        format!("{prefix} {} (records at {})", p.root, p.records)
                    }
                    crate::repo::Kind::InTree => format!("{prefix} {}", p.root),
                }
            }
        },
        Output::Register(o) if o.results.is_empty() => {
            "nothing to register: every discovered entry whose checkout is on this host is registered"
                .into()
        }
        Output::Register(o) => o
            .results
            .iter()
            .map(|row| {
                let mut line = format!("{}  {}  {}", row.prefix, row.outcome, row.command);
                if let Some(detail) = &row.detail {
                    line.push_str(&format!("\n  {detail}"));
                }
                line
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Output::Notices(o) => o
            .notices
            .iter()
            .map(|notice| format!("tasks: {}; run `{}`", notice.detail, notice.command))
            .collect::<Vec<_>>()
            .join("\n"),
        Output::IdentityRefresh(o) => o
            .results
            .iter()
            .map(|row| {
                let mut fields = vec![row.prefix.clone(), row.outcome.into()];
                fields.extend(row.branch.iter().cloned());
                fields.extend(row.commit.iter().cloned());
                fields.extend(row.detail.iter().cloned());
                fields.join("  ")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Output::Resolve(o) => projects::resolve(o, painter),
        Output::Group(o) => o.name.clone(),
        Output::Groups(o) => projects::groups(o, painter),
        Output::Projects(o) => projects::projects(o, painter, layout),
        Output::Show(o) => crate::show_text::render(&o.fields, painter, layout.width),
        Output::Intent(o) => super::intent::render(&o.fields),
        Output::Doc(o) => o.body.clone(),
        Output::DocList(o) if o.inventory.is_empty() => String::new(),
        Output::DocList(o) => crate::show_text::references(
            &o.inventory,
            painter,
            layout.width.map(|width| width.min(crate::show_text::MEASURE)),
        ),
        Output::Raw(_) | Output::RawStream(_) => unreachable!("raw bytes are written directly"),
        Output::Export(o) => {
            let mut text = format!(
                "{} {}: {} bytes, sha256 {}\nintegrity: {}",
                o.id,
                o.name,
                o.bytes,
                o.sha256,
                if o.integrity.passed {
                    "passed"
                } else {
                    "failed"
                }
            );
            if let Some(commit) = &o.commit {
                text.push_str(&format!("\ncommit: {commit}"));
            }
            if let Some(validation) = &o.validation {
                let verdict = if validation.passed {
                    "passed"
                } else {
                    match crate::multipart::publication::validation_cause(validation) {
                        "validation_unavailable" => "unavailable",
                        _ => "failed",
                    }
                };
                text.push_str(&format!("\nvalidation: {verdict} ({})", validation.basis));
                for run in validation
                    .validators
                    .iter()
                    .filter(|run| run.outcome != "passed")
                {
                    text.push_str(&format!("\nvalidator {:?}: {}", run.command, run.outcome));
                    if let Some(exit) = run.exit {
                        text.push_str(&format!(", exit {exit}"));
                    }
                    if !run.stderr.trim().is_empty() {
                        text.push_str(&format!("\n{}", run.stderr.trim()));
                    }
                }
            }
            text
        }
        Output::Next(o) => format!(
            "{}{}",
            tables::halt_line(&o.halts),
            match &o.next {
                Some(fields) => crate::show_text::render(fields, painter, layout.width),
                None => "nothing ready".into(),
            }
        ),
        Output::Recent(o) => activity::recent_lines(o, painter, layout.width),
        Output::Decay(o) => activity::decay_lines(o),
        Output::Revive(o) => activity::revive_lines(o),
        Output::List(o) => {
            let table = tables::task_table(&o.tasks, o.sections.as_deref(), o.date, painter, layout);
            let mut rendered = format!("{}{table}", tables::halt_line(&o.halts));
            let shown = tables::displayed(&o.tasks, o.sections.as_deref());
            tables::append_actions(
                &mut rendered,
                shown
                    .into_iter()
                    .map(|row| (row.id.as_str(), row.actions.as_deref())),
                painter,
                layout,
            );
            with_focus(rendered,o.focus.as_ref())
        }
        Output::Pending(o) => pending::render(o),
        Output::Decision(o) => {
            let replay = if o.replayed { " (replayed)" } else { "" };
            format!(
                "{} {} {} [{}]{replay}",
                o.action,
                o.decision.id,
                o.id,
                o.decision.data.kind.as_str()
            )
        }
        Output::Parked(o) => parked::render(o, painter, layout),
        Output::Quiet(o) => parked::quiet_table(&o.tasks, painter, layout),
        Output::Goals(o) => goals::render(o, painter, layout),
        Output::Claims(o) => {
            use crate::table::{Column, Row};
            let columns = [
                Column::fixed("id"),
                Column::fixed("session"),
                Column::fixed("live"),
                Column::fixed("worktree"),
            ];
            let rows: Vec<Row> = o
                .claims
                .iter()
                .map(|row| {
                    Row::new(vec![
                        present::id(&row.id, row.project_color).paint(painter),
                        present::claim_session(&row.claim).paint(painter),
                        match (&row.claim.unverified, row.claim.live) {
                            (Some(why), _) => format!("unverifiable: {why}"),
                            (None, true) => "live".into(),
                            (None, false) => "stale".into(),
                        },
                        row.claim.worktree.clone(),
                    ])
                })
                .collect();
            crate::table::render(&columns, &rows, layout, None, painter)
                .trim_end_matches('\n')
                .to_string()
        }
        Output::Prime(o) => prime::render(o, painter, layout),
        Output::Lanes(o) => tables::lane_table(&o.lanes, painter, layout, None, true, false, false),
        Output::Blockers(o) => crate::blockers_text::render(o, painter, layout),
        Output::Graph(o) => o.text.clone(),
        Output::Check(o) => check::render(o, painter, layout),
        Output::Frontier(o) => frontier::frontier(o, painter, layout),
        Output::DependencyTree(o) => frontier::dependency_tree(o, painter, layout),
        Output::Tree(o) => with_focus(tables::tree(o, painter, layout),o.focus.as_ref()),
        Output::TagDefinitions(o) => {
            let mode = if o.checked { "checked" } else { "advisory" };
            let mut rendered = format!("Tag definitions ({mode})\n");
            for row in &o.definitions {
                rendered.push_str(&format!("{}  {}\n", row.tag, row.definition.meaning));
            }
            rendered
        }
        Output::Tags(o) => {
            let mut rendered = String::new();
            for row in &o.tags {
                let parts: Vec<String> = row
                    .projects
                    .iter()
                    .map(|(prefix, count)| format!("{prefix} {count}"))
                    .collect();
                let breakdown = painter.paint(Style::Chrome, &format!("  ({})", parts.join(", ")));
                let meaning = row
                    .meaning
                    .as_deref()
                    .map(|meaning| format!("  {meaning}"))
                    .unwrap_or_default();
                let label = present::tag(&row.tag, row.color).paint(painter);
                rendered.push_str(&format!("{:>4}  {label}{meaning}{breakdown}\n", row.count));
            }
            rendered
        }
        Output::Docs(o) => {
            use crate::table::{Column, Detail, Row};
            let columns = [
                Column::fixed("kind"),
                Column::fixed("path"),
                Column::wrap("title", 20, None),
            ];
            let rows: Vec<Row> = o
                .docs
                .iter()
                .map(|doc| {
                    let path = if o.wide {
                        format!("{}:{}", doc.project, doc.path)
                    } else {
                        doc.path.clone()
                    };
                    let mut row = Row::new(vec![doc.kind.to_string(), path, doc.title.clone()]);
                    if !doc.tasks.is_empty() {
                        let links: Vec<String> = doc
                            .tasks
                            .iter()
                            .map(|link| match &link.handle {
                                Some(handle) => format!("{} {} {handle}", link.id, link.via),
                                None => format!("{} {}", link.id, link.via),
                            })
                            .collect();
                        row.details.push(("tasks", Detail::Wrap(links.join(", "))));
                    }
                    row
                })
                .collect();
            crate::table::render(&columns, &rows, layout, None, painter)
        }
        Output::Feedback(o) => format!("{} {}", o.action, o.id),
        Output::ArchivePreview(o) => format!(
            "{}: {} → {} bytes; {}",
            o.id,
            o.record_bytes_before,
            o.record_bytes_after,
            if o.eligible {
                "eligible".into()
            } else {
                o.reasons.join("; ")
            }
        ),
        Output::ArchiveApply(o) => format!("{}: {} ({})", o.id, o.action, o.archive_name),
        Output::Attach(o) if o.publication.is_some() => {
            let publication = o.publication.as_ref().expect("present");
            let mut lines = vec![match publication.cause {
                Some(cause) => format!(
                    "local ({cause}); {}",
                    publication.next.as_deref().unwrap_or("")
                ),
                None => format!(
                    "published at {}",
                    publication.commit.as_deref().unwrap_or("")
                ),
            }];
            for blob in &o.blobs {
                lines.push(format!(
                    "blob {} ({}, store {}, {})",
                    blob.name,
                    crate::attachments::human_size(blob.bytes),
                    blob.store,
                    blob.sha256
                ));
            }
            lines.join("\n")
        }
        Output::Attach(o) => {
            let mut lines: Vec<String> = o.files.iter().map(|file| file.path.clone()).collect();
            for blob in &o.blobs {
                lines.push(format!(
                    "blob {} ({}, store {}, {})",
                    blob.name,
                    crate::attachments::human_size(blob.bytes),
                    blob.store,
                    blob.sha256
                ));
            }
            lines.join("\n")
        }
        Output::Detach(o) if o.publication.is_some() => {
            let publication = o.publication.as_ref().expect("present");
            let mut text = match publication.cause {
                Some(cause) => format!("local ({cause})"),
                None => format!(
                    "published at {}",
                    publication.commit.as_deref().unwrap_or("")
                ),
            };
            if let Some(reuse) = publication.reuse {
                text.push_str(&format!("; reuse: {reuse}"));
            }
            if let Some(next) = &publication.next {
                text.push_str(&format!("; {next}"));
            }
            text
        }
        Output::Detach(o) if o.removed => format!(
            "removed {}; git history keeps committed bytes, uncommitted ones are gone",
            o.path
        ),
        Output::Detach(o) => format!("recorded {} as detached; no file was present", o.name),
        Output::BlobCheck(o) => format!(
            "{} {} [{}]: store={} local={} remote={} (candidates={})",
            o.id, o.name, o.state, o.store, o.local_state, o.remote_state, o.remote_candidates
        ),
        Output::BlobRepair(o) => format!(
            "{} {}: repaired {} ({} bytes)",
            o.id, o.name, o.repaired_path, o.bytes
        ),
        Output::BlobPrune(o) => format!(
            "{} {}: {} (removed={})",
            o.store, o.sha256, o.mode, o.removed
        ),
        Output::BlobGc(o) => format!(
            "{}: complete={} referenced={} candidate_orphans={} gaps={}",
            o.store,
            o.complete,
            o.referenced_digests.len(),
            o.candidate_orphans.len(),
            o.gaps.len()
        ),
        Output::BlobMigrate(o) => format!(
            "{} {}: migrated to {} ({}) [{}]",
            o.id, o.name, o.store, o.sha256, o.publication.state
        ),
    }
}
