use crate::lanes::{Causes, LaneRow, LaneState};
use crate::palette::Rgb;
use crate::present;
use crate::style::{Painter, Role, Style};

use super::contract::{
    ActionKind, CarriedOut, Counts, DateColumn, DependencyTreeNode, DependencyTreeState,
    DroppedOut, FrontierEdgeKind, FrontierEvidence, FrontierOut, GoalWork, HaltRow, MigrateOut,
    Output, ParkedRow, ProjectSection, TaskSummary, TreeLayout, TreeNode,
};
use super::project::count_columns;

fn recent_lines(out: &super::RecentOut, painter: &Painter, width: Option<usize>) -> String {
    use crate::ellipsis::{Measure, clip, display_cells};

    if out.tasks.is_empty() {
        return "no recent activity".into();
    }
    let mut lines = Vec::with_capacity(out.tasks.len());
    for task in &out.tasks {
        let color = out.colors.get(&task.id.prefix).copied();
        let events = event_counts(&task.events);
        let prefix = [
            present::date(&task.last_activity, color),
            present::id(&task.id.to_string(), color),
            present::status(task.status),
        ];
        let remaining = width.unwrap_or(usize::MAX);
        let prefix_width = prefix
            .iter()
            .map(|field| display_cells(&field.text))
            .sum::<usize>();
        // Leave at least half the space after the fixed fields and four gaps for the title.
        let events_room = remaining.saturating_sub(prefix_width + 8) / 2;
        let activity = out.activity.as_ref().and_then(|index| index.get(&task.id));
        let detail = [
            present::Span::plain(clip(&events, events_room, Measure::DisplayCells)),
            present::title(&task.title, color, activity),
        ];
        lines.push(recent_line(
            prefix.into_iter().chain(detail),
            painter,
            remaining,
        ));
    }
    lines.join("\n")
}

/// The per-project table, the tasks the run decays (or decayed), and the trend.
fn decay_lines(out: &crate::decay::report::DecayReport) -> String {
    let mut lines = vec![format!(
        "lifetimes: feedback {}, default {}, user {}",
        out.lifetimes.feedback, out.lifetimes.default, out.lifetimes.user
    )];
    lines.push(String::new());
    lines.push(format!(
        "{:<12} {:>6} {:>6}  decay",
        "project",
        "open",
        if out.applied { "decayed" } else { "decays" }
    ));
    for p in &out.projects {
        let state = if p.enabled { "on" } else { "off" };
        lines.push(format!(
            "{:<12} {:>6} {:>6}  {state}",
            p.prefix, p.open, p.decays
        ));
    }
    lines.push(String::new());
    if out.tasks.is_empty() {
        lines.push("nothing to decay".into());
    }
    for t in &out.tasks {
        lines.push(format!(
            "{}  {:<7} {:<8} {}d/{}d  {}",
            t.id,
            t.status.as_str(),
            t.class,
            t.age_days,
            t.lifetime_days,
            t.title
        ));
    }
    for h in &out.held {
        let holder = h
            .holder
            .as_ref()
            .map(|id| format!(" {id}"))
            .unwrap_or_default();
        lines.push(format!("{}  held by {}{holder}", h.id, h.by));
    }
    for e in &out.exempt {
        lines.push(format!("{}  exempt: {}", e.id, e.reason));
    }
    for s in &out.skipped {
        lines.push(format!("{}  skipped: {} ({})", s.id, s.reason, s.detail));
    }
    lines.push(String::new());
    lines.push(format!(
        "{:<10} {:>7} {:>6} {:>7} {:>7} {:>6}",
        "week", "created", "closed", "decayed", "revived", "open"
    ));
    for w in &out.trend {
        lines.push(format!(
            "{:<10} {:>7} {:>6} {:>7} {:>7} {:>6}",
            w.week, w.created, w.closed, w.decayed, w.revived, w.open
        ));
    }
    lines.join("\n")
}

fn revive_lines(out: &crate::decay::report::ReviveReport) -> String {
    let mut lines = Vec::new();
    if out.revived.is_empty() {
        lines.push("nothing revived".to_string());
    }
    for r in &out.revived {
        lines.push(format!(
            "{}  revived to {} ({})",
            r.id,
            r.status.as_str(),
            r.reason
        ));
    }
    for l in &out.left_decayed {
        lines.push(format!("{}  left decayed under {}", l.id, l.parent));
    }
    lines.join("\n")
}

fn event_counts(events: &std::collections::BTreeMap<&str, usize>) -> String {
    events
        .iter()
        .map(|(kind, count)| match (*kind, count) {
            ("notes", 1) => "1 note".to_owned(),
            ("notes", n) => format!("{n} notes"),
            (kind, 1) => kind.to_string(),
            (kind, n) => format!("{kind} ×{n}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn recent_line(
    fields: impl IntoIterator<Item = present::Span>,
    painter: &Painter,
    width: usize,
) -> String {
    use crate::ellipsis::{Measure, clip, display_cells};
    let mut remaining = width;
    let mut line = String::new();
    for mut field in fields {
        if !line.is_empty() {
            if remaining <= 2 {
                break;
            }
            line.push_str("  ");
            remaining -= 2;
        }
        field.text = clip(&field.text, remaining, Measure::DisplayCells);
        remaining -= display_cells(&field.text);
        line.push_str(&field.paint(painter));
    }
    line
}

fn prime_recent_line(
    row: &crate::recent::PrimeRecentRow,
    colors: &super::ProjectColors,
    painter: &Painter,
    width: usize,
) -> String {
    use crate::ellipsis::{Measure, clip, display_cells};

    let color = colors.get(&row.id.prefix).copied();
    let date = present::date(&row.last_activity, color);
    let id = present::id(&row.id.to_string(), color);
    let child = row.latest_task.as_ref().map(|task| {
        let color = colors.get(&task.id.prefix).copied();
        (present::id(&task.id.to_string(), color), color, &task.title)
    });
    let child_space = child
        .as_ref()
        .map_or(0, |(id, _, _)| display_cells(&id.text) + 9);
    let room =
        width.saturating_sub(display_cells(&date.text) + display_cells(&id.text) + 6 + child_space);
    let events = clip(&event_counts(&row.events), room / 3, Measure::DisplayCells);
    let title_room = room - display_cells(&events);
    let group_room = if child.is_some() {
        title_room / 2
    } else {
        title_room
    };
    let group_title = clip(&row.title, group_room, Measure::DisplayCells);
    let child_room = title_room - display_cells(&group_title);
    let mut fields = vec![date, id, present::title(&group_title, color, None)];
    if let Some((child_id, color, title)) = child {
        fields.push(present::Span::plain("via"));
        fields.push(child_id);
        fields.push(present::title(
            &clip(title, child_room, Measure::DisplayCells),
            color,
            None,
        ));
    }
    fields.push(present::Span::plain(events));
    recent_line(fields, painter, width)
}

fn frontier_pretty(
    report: &FrontierOut,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    use crate::table::{Column, Detail, Row};
    use std::fmt::Write;

    let id = |id: &crate::model::TaskId| {
        present::id(&id.to_string(), report.colors.get(&id.prefix).copied()).paint(painter)
    };
    let mut dependents = std::collections::BTreeMap::<_, Vec<_>>::new();
    for edge in &report.edges {
        if edge.kinds.contains(&FrontierEdgeKind::Dependency) {
            dependents.entry(&edge.to).or_default().push(&edge.from);
        }
    }
    let layout = crate::table::Layout {
        headers: false,
        ..*layout
    };
    let mut rendered = format!(
        "Frontier for {} · observed on {}\n",
        id(&report.root),
        report.host
    );
    for (heading, items) in [("Actions", &report.actions), ("Waits", &report.waits)] {
        if items.is_empty() {
            continue;
        }
        writeln!(rendered, "\n{heading}").expect("write to String");
        let rows: Vec<_> = items
            .iter()
            .map(|item| {
                let owner = item.owner.map_or("", |owner| owner.label());
                let mut row = Row::new(vec![
                    format!("{owner:8}  {}", id(&item.subject)),
                    format!("· {}", item.text),
                ]);
                let support: Vec<_> = item
                    .evidence
                    .iter()
                    .filter_map(|support| match support {
                        FrontierEvidence::Park {
                            host,
                            at,
                            reason,
                            next_step,
                            ..
                        } => {
                            let reason = reason
                                .map_or(String::new(), |reason| format!("{} ", reason.as_str()));
                            let step = if *next_step == item.text {
                                ""
                            } else {
                                next_step
                            };
                            Some(
                                format!("{reason}park on {host} at {at} {step}")
                                    .trim_end()
                                    .to_owned(),
                            )
                        }
                        FrontierEvidence::Decision { entry, pin, .. } => {
                            use crate::entries::Subject;
                            let artifact = match pin {
                                Some(Subject::CommitPin(pin)) => {
                                    format!(" · {}/{} @ {}", pin.repo, pin.path, pin.commit)
                                }
                                Some(Subject::DigestPin(pin)) => {
                                    format!(" · {} @ {}", pin.path, pin.sha256)
                                }
                                _ => String::new(),
                            };
                            Some(format!("decision {entry}{artifact}"))
                        }
                        FrontierEvidence::Legacy(_) => Some("recorded request".into()),
                        FrontierEvidence::TaskField { .. } => None,
                        FrontierEvidence::Evaluator(fact) => frontier_evaluator_detail(fact),
                    })
                    .collect();
                if !support.is_empty() {
                    row.details
                        .push(("evidence", Detail::Wrap(support.join(" · "))));
                }
                let direct: Vec<_> = dependents
                    .get(&item.subject)
                    .into_iter()
                    .flatten()
                    .filter(|target| {
                        item.affected.binary_search(target).is_ok()
                            || item.goals.binary_search(target).is_ok()
                    })
                    .map(|target| id(target))
                    .collect();
                if !direct.is_empty() {
                    row.details
                        .push(("prerequisite of", Detail::Wrap(direct.join(", "))));
                }
                for (label, ids) in [("advances", &item.affected), ("goals", &item.goals)] {
                    if !ids.is_empty() {
                        row.details.push((
                            label,
                            Detail::Wrap(ids.iter().map(id).collect::<Vec<_>>().join(", ")),
                        ));
                    }
                }
                row
            })
            .collect();
        rendered.push_str(&crate::table::render(
            &[Column::fixed("id"), Column::wrap("action", 1, None)],
            &rows,
            &layout,
            None,
            painter,
        ));
    }
    if !report.coverage.complete {
        rendered.push_str("\nCoverage is incomplete. See the waits above.\n");
    }
    if report.actions.is_empty() && report.waits.is_empty() {
        rendered.push_str("No observed actions or waits.\n");
    }
    rendered
}

fn frontier_evaluator_detail(fact: &crate::output::ActionEvidence) -> Option<String> {
    let label = match fact.code {
        "scope_changed_since_open" => Some("Scope changed since the decision opened"),
        "scope_unverified" => Some("Scope is unverified"),
        "shelf_due" => Some("Shelf checkpoint is due"),
        "wake_target_closed" => Some("Wake target closed"),
        "wake_target_unknown" => Some("Wake target is unknown"),
        _ => None,
    };
    if label.is_none()
        && !fact.evidence["source"].is_string()
        && !fact.evidence["detail"].is_string()
    {
        return None;
    }
    let mut details: Vec<_> = label.into_iter().map(str::to_owned).collect();
    for key in ["source", "project", "host", "task", "date"] {
        if let Some(value) = fact.evidence[key].as_str() {
            details.push(format!("{key} {value}"));
        }
    }
    if let Some(detail) = fact.evidence["detail"].as_str() {
        details.push(detail.to_owned());
    }
    Some(details.join(" · "))
}

fn dependency_tree_lines(
    node: &DependencyTreeNode,
    rails: &mut Vec<(bool, Option<Rgb>)>,
    parent_rail: Option<Rgb>,
    has_more: bool,
    painter: &Painter,
    width: Option<usize>,
    rendered: &mut String,
) {
    use std::fmt::Write;

    let id_text = node.id.to_string();
    let key_width = id_text
        .len()
        .max(node.edge.map_or(0, |edge| edge.as_str().len()));
    let TreeGuides {
        branch,
        continuation,
        ..
    } = tree_guides(rails, parent_rail, has_more, key_width, width, painter);

    let mut body = String::new();
    if let Some(edge) = node.edge {
        body.push_str(edge.as_str());
        body.push(' ');
    }
    body.push_str(&present::id(&id_text, node.project_color).paint(painter));
    match &node.state {
        DependencyTreeState::Expanded { title, status, .. }
        | DependencyTreeState::Reference { title, status } => {
            let status = present::status(*status).paint(painter);
            write!(body, " {status} {title}").expect("write to String");
            if matches!(node.state, DependencyTreeState::Reference { .. }) {
                body.push_str(" (reference)");
            }
            if node.execution.is_empty() {
                body.push_str("  [pick_up inactive]");
            }
            for action in &node.execution {
                match action.action {
                    ActionKind::PickUp => {
                        let availability = if action.available {
                            "available"
                        } else {
                            "held"
                        };
                        write!(body, "  [pick_up {availability} on this host")
                            .expect("write to String");
                        for reason in &action.reasons {
                            crate::show_text::append_action_reason(&mut body, reason);
                        }
                        body.push(']');
                    }
                    ActionKind::Resume => {
                        if let Some(reason) = action.reasons.iter().find(|reason| {
                            reason.code == "evidence_unknown" && reason.evidence["source"] == "park"
                        }) {
                            body.push_str("  [resume park unknown on this host");
                            crate::show_text::append_action_reason(&mut body, reason);
                            body.push(']');
                        }
                    }
                    _ => {}
                }
            }
        }
        DependencyTreeState::Unresolved => body.push_str(" unresolved"),
    }
    match width {
        Some(width) => rendered.push_str(&crate::table::wrap_with_prefix(
            &body,
            &branch,
            &continuation,
            width.max(key_width),
        )),
        None => {
            rendered.push_str(&branch);
            rendered.push_str(&body);
            rendered.push('\n');
        }
    }
    if let DependencyTreeState::Expanded { children, .. } = &node.state {
        rails.push((has_more, parent_rail));
        let own_rail = node.project_color;
        for (index, child) in children.iter().enumerate() {
            let child_has_more = index + 1 < children.len();
            dependency_tree_lines(
                child,
                rails,
                own_rail,
                child_has_more,
                painter,
                width,
                rendered,
            );
        }
        rails.pop();
    }
}

fn collect_tree_goal_work<'a>(nodes: &'a [TreeNode], out: &mut Vec<&'a GoalWork>) {
    for node in nodes {
        if let Some(work) = &node.summary.goal_work {
            out.push(work);
        }
        collect_tree_goal_work(&node.children, out);
    }
}

fn is_grouped_root(node: &TreeNode) -> bool {
    node.summary.goal && node.summary.parent.is_none()
}

fn ungrouped_heading(marks: Marks, painter: &Painter, layout: &crate::table::Layout) -> String {
    let heading = crate::table::Heading {
        prefix: present::review_mark(false, marks.review).text,
        title: "Ungrouped tasks:".into(),
        role: Role::LaneHeading,
        color: None,
        rail: String::new(),
    };
    crate::table::heading_lines(&heading, marks.leading_type_width(), layout.width, painter)
}

fn render_goal_legend(
    works: &[&GoalWork],
    describe_tree: bool,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> Option<String> {
    if works.is_empty() {
        return None;
    }
    let mut text = String::from("work: done/total local descendants and declared pieces");
    if describe_tree {
        text.push_str("; tree: local containment");
    }
    if works.iter().any(|work| work.pieces.ideas > 0) {
        text.push_str("; +N: ideas");
    }
    if works.iter().any(|work| work.unresolved_pieces > 0) {
        text.push_str("; ?N: unresolved declared pieces");
    }
    Some(crate::table::render(
        &[crate::table::Column::wrap("", 1, None)],
        &[crate::table::Row::new(vec![
            painter.paint(Style::Chrome, &text),
        ])],
        &crate::table::Layout {
            headers: false,
            ..*layout
        },
        None,
        painter,
    ))
}

fn halt_line(halts: &[HaltRow]) -> String {
    if halts.is_empty() {
        return String::new();
    }
    let named = halts
        .iter()
        .map(|halt| {
            let owner = halt
                .owner
                .as_ref()
                .map_or(String::new(), |owner| format!(", owner {owner}"));
            format!("{} (P{}, {}{})", halt.id, halt.priority, halt.title, owner)
        })
        .collect::<Vec<_>>()
        .join(", ");
    let missing = if halts.iter().any(|halt| !halt.present_locally) {
        "; start a halt absent here from its registered checkout"
    } else {
        ""
    };
    format!("halt: {named}; allowed: halt work, linked work, or equally urgent priority{missing}\n")
}

/// The migration review the user reads (docs/task-model.md): refusals, the successor tree for the
/// carried tasks, drops with the dependents they release, closes, removed edges and dropped
/// links, then body diffs.
fn migrate_review(o: &MigrateOut) -> String {
    let named = |id: &str| match o.titles.get(id) {
        Some(title) => format!("{id} {title}"),
        None => id.to_string(),
    };
    let named_all = |ids: &[String]| ids.iter().map(|i| named(i)).collect::<Vec<_>>().join(", ");
    let mut text = format!("{} → {} ({})", o.source, o.successor, o.recovery);
    if !o.refusals.is_empty() {
        text.push_str("\n\nrefusals:");
        for r in &o.refusals {
            text.push_str(&format!("\n  {} [{}]: {}", r.id, r.rule, r.settle));
        }
    }
    if !o.carried.is_empty() {
        text.push_str("\n\ncarried:");
        let label = |row: &CarriedOut| {
            let mut label = row.id.as_ref().map_or_else(
                || named(&row.from),
                |id| format!("{} -> {id}", named(&row.from)),
            );
            if row.park {
                label.push_str(" [parked]");
            }
            if !row.attachments.is_empty() {
                label.push_str(&format!(" [{} attachments]", row.attachments.len()));
            }
            if row.rewrites.iter().any(|r| {
                r.starts_with("parent set to")
                    || r.contains("overridden; set to")
                    || r.contains("not carried; set to")
            }) {
                label.push_str(" (new parent)");
            }
            label
        };
        let carried_parent = |row: &CarriedOut| {
            row.parent
                .as_deref()
                .and_then(|p| p.strip_prefix("new:"))
                .map(str::to_string)
        };
        // Roots first: the successor's top level, then each successor parent.
        let mut places: Vec<Option<&str>> = Vec::new();
        for row in &o.carried {
            if carried_parent(row).is_none() && !places.contains(&row.parent.as_deref()) {
                places.push(row.parent.as_deref());
            }
        }
        places.sort();
        fn walk(
            text: &mut String,
            o: &MigrateOut,
            from: &str,
            depth: usize,
            label: &dyn Fn(&CarriedOut) -> String,
            carried_parent: &dyn Fn(&CarriedOut) -> Option<String>,
        ) {
            for row in o
                .carried
                .iter()
                .filter(|row| carried_parent(row).as_deref() == Some(from))
            {
                text.push_str(&format!("\n{}{}", "  ".repeat(depth), label(row)));
                walk(text, o, &row.from, depth + 1, label, carried_parent);
            }
        }
        for place in places {
            let depth = match place {
                None => 1,
                Some(parent) => {
                    text.push_str(&format!("\n  under {parent}:"));
                    2
                }
            };
            for row in o
                .carried
                .iter()
                .filter(|row| carried_parent(row).is_none() && row.parent.as_deref() == place)
            {
                text.push_str(&format!("\n{}{}", "  ".repeat(depth), label(row)));
                walk(&mut text, o, &row.from, depth + 1, &label, &carried_parent);
            }
        }
    }
    if !o.dropped.is_empty() {
        text.push_str("\n\ndropped:");
        let mut reasons: std::collections::BTreeMap<&str, Vec<&DroppedOut>> = Default::default();
        for d in &o.dropped {
            reasons.entry(d.reason.as_str()).or_default().push(d);
        }
        for (reason, rows) in reasons {
            text.push_str(&format!("\n  {reason}:"));
            for d in rows {
                text.push_str(&format!("\n    {}", named(&d.id)));
                if !d.released.is_empty() {
                    text.push_str(&format!(" (released: {})", named_all(&d.released)));
                }
            }
        }
    }
    if !o.closed.is_empty() {
        text.push_str("\n\nclosed:");
        for c in &o.closed {
            text.push_str(&format!("\n  {}: {}", named(&c.id), c.reason));
            if !c.released.is_empty() {
                text.push_str(&format!(" (released: {})", named_all(&c.released)));
            }
            if !c.open_depends.is_empty() {
                text.push_str(&format!(
                    " (open dependencies: {})",
                    c.open_depends.join(", ")
                ));
            }
        }
    }
    if !o.woken.is_empty() {
        text.push_str("\n\nwoken shelves:");
        for w in &o.woken {
            text.push_str(&format!("\n  {}: {}", named(&w.id), w.shelves.join(", ")));
        }
    }
    if !o.inbound.is_empty() {
        text.push_str("\n\noutside dependents of carried tasks:");
        for i in &o.inbound {
            text.push_str(&format!(
                "\n  {}: {}",
                named(&i.id),
                i.dependents.join(", ")
            ));
        }
    }
    let removed: Vec<(&str, &str)> = o
        .carried
        .iter()
        .flat_map(|row| {
            row.rewrites
                .iter()
                .filter(|r| r.starts_with("removed ") || r.contains(" dropped (not in "))
                .map(move |r| (row.from.as_str(), r.as_str()))
        })
        .collect();
    if !removed.is_empty() {
        text.push_str("\n\nremoved:");
        for (from, what) in removed {
            text.push_str(&format!("\n  {}: {what}", named(from)));
        }
    }
    if !o.body_changes.is_empty() {
        text.push_str("\n\nbody:");
        for change in &o.body_changes {
            text.push_str(&format!(
                "\n{}:\n{}",
                change.id,
                change.diff.trim_end_matches('\n')
            ));
        }
    }
    text
}

fn append_actions<'a>(
    rendered: &mut String,
    rows: impl Iterator<Item = (&'a str, Option<&'a [super::ActionExplanation]>)>,
    painter: &Painter,
    layout: &crate::table::Layout,
) {
    for (id, actions) in rows {
        if let Some(actions) = actions.filter(|actions| !actions.is_empty()) {
            rendered.push_str(&format!("\n{id}\n"));
            rendered.push_str(&crate::show_text::action_lines(
                actions,
                painter,
                layout.width,
            ));
        }
    }
}

/// The `projects` table with each body row [`crate::style::PROJECT_SCALE`] terminal rows
/// tall, as its sized prefix is: the rows are reserved before the row is drawn, so a row
/// on the last line scrolls first. A sized prefix (`sized`, one per body row in order:
/// its painted cell, or `None` for a prefix drawn at normal size) draws from the top row
/// down; the rest of the row draws on the bottom row, where a sized prefix's baseline
/// falls, so a row's name and numbers share one line.
fn project_rows_tall(table: &str, sized: &[Option<String>]) -> String {
    let rows = crate::style::PROJECT_SCALE;
    let mut lines = table.lines();
    let mut tall = String::new();
    if let Some(header) = lines.next() {
        tall.push_str(header);
        tall.push('\n');
    }
    let body: Vec<&str> = lines.collect();
    assert_eq!(body.len(), sized.len(), "one prefix per projects row");
    for (line, prefix) in body.into_iter().zip(sized) {
        tall.push_str(&"\n".repeat(rows));
        match prefix {
            Some(prefix) => {
                let rest = line
                    .strip_prefix(prefix.as_str())
                    .expect("a projects row starts with its prefix cell");
                tall.push_str(&format!(
                    "\x1b[{rows}A{prefix}\x1b[{down}B{rest}\n",
                    down = rows - 1
                ));
            }
            None => tall.push_str(&format!("\x1b[{up}A{line}\n", up = rows - 1)),
        }
    }
    tall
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
            format!("{} {} (captured {}, verified {})", out.status, out.capture, out.captured_at, out.verified_at)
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
        Output::Migrate(o) => migrate_review(o),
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
        Output::Resolve(o) => o
            .results
            .iter()
            .map(|r| {
                let answer = r.id.as_deref().or(r.prefix.as_deref()).unwrap_or("");
                let via = r
                    .via
                    .map(|v| {
                        serde_json::to_value(v)
                            .unwrap()
                            .as_str()
                            .unwrap()
                            .to_string()
                    })
                    .unwrap_or_default();
                let answer = if r.id.is_some() {
                    present::id(answer, r.color)
                } else {
                    present::project(answer, r.color)
                }.paint(painter);
                let mut parts = vec![r.input.clone(), r.status.into(), answer, via];
                if let Some(entry) = &r.entry {
                    parts.extend(entry.name.iter().cloned());
                    if let Some(freshness) = &entry.freshness {
                        parts.push(
                            serde_json::to_value(freshness)
                                .unwrap()
                                .as_str()
                                .unwrap()
                                .into(),
                        );
                    }
                }
                if let Some(store) = &r.records_store {
                    parts.push(format!("records store: {store}"));
                }
                parts.extend(
                    r.entry_error
                        .iter()
                        .map(|error| format!("entry error: {error}")),
                );
                parts
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ")
            })
            .collect::<Vec<_>>()
            .join("\n"),

        Output::Group(o) => o.name.clone(),
        Output::Groups(o) => o
            .groups
            .iter()
            .map(|row| {
                let members: Vec<String> = row
                    .members
                    .iter()
                    .map(|member| {
                        let prefix = present::project(&member.prefix, member.color).paint(painter);
                        if member.reachable {
                            prefix
                        } else {
                            format!("{prefix} (unreachable)")
                        }
                    })
                    .collect();
                format!("{}  {}", row.name, members.join(", "))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Output::Projects(o) if o.projects.is_empty() => String::new(),
        Output::Projects(o) => {
            use crate::table::{Column, Row};
            let mut columns = vec![Column::fixed("project")];
            for column in count_columns(&Counts::default(), o.closed) {
                columns.push(Column::right(column.label));
            }
            columns.push(Column::fixed("activity"));
            if o.paths {
                columns.push(Column::fixed("root"));
            }
            // Size and activity draw the eye to big, busy projects: with text sizing on,
            // the largest listed draw at the whole project scale and smaller ones at less;
            // the prefix brightens with recent change, and a retired one stays cold.
            let largest = o.projects.iter().filter_map(|row| row.total).max();
            let prefix_at = |row: &crate::output::ProjectRow, sized: bool| -> String {
                let size = row
                    .total
                    .zip(largest)
                    .filter(|_| sized)
                    .map(|(total, largest)| crate::style::project_size(total, largest));
                let prefix = present::project_by_activity(
                    &row.prefix,
                    row.color,
                    row.last_activity.as_deref(),
                    row.retired.is_some(),
                );
                present::Span {
                    text: painter.sized(&prefix.text, size),
                    ..prefix
                }
                .paint(painter)
            };
            let rows_at = |sized: bool| -> Vec<Row> {
                o.projects
                .iter()
                .map(|row| {
                    let mut cells = vec![prefix_at(row, sized)];
                    match &row.counts {
                        Some(counts) => cells.extend(
                            count_columns(counts, o.closed).into_iter().map(|column| {
                                let value = column.value.to_string();
                                column
                                    .style
                                    .map_or(value.clone(), |style| painter.paint(style, &value))
                            }),
                        ),
                        None => cells.extend(
                            count_columns(&Counts::default(), o.closed)
                                .iter()
                                .map(|_| painter.paint(Style::Chrome, "-")),
                        ),
                    }
                    cells.push(match (&row.counts, &row.last_activity) {
                        (None, _) => painter.paint(Style::Error, "unreachable"),
                        (Some(_), _) if row.retired.is_some() => {
                            painter.paint(Style::Chrome, "retired")
                        }
                        (Some(_), Some(at)) => present::date(at, row.color).paint(painter),
                        (Some(_), None) => painter.paint(Style::Chrome, "-"),
                    });
                    if o.paths {
                        cells.push(match row.kind {
                            Some(crate::repo::Kind::Detached) => {
                                format!("{} → {}", row.root, row.records)
                            }
                            _ => row.root.clone(),
                        });
                    }
                    Row::new(cells)
                })
                .collect()
            };
            let always = crate::table::Layout {
                headers: true,
                ..*layout
            };
            let render = |sized: bool| {
                crate::table::render(&columns, &rows_at(sized), &always, None, painter)
            };
            // A line wider than the terminal wraps its tail onto the rows reserved under a
            // sized prefix, so a table that does not fit draws at normal size.
            let tall = (painter.sizes_text() && largest.is_some())
                .then(|| render(true))
                .filter(|table| {
                    layout.width.is_none_or(|width| {
                        table
                            .lines()
                            .all(|line| crate::table::visible_width(line) <= width)
                    })
                });
            match tall {
                Some(table) => {
                    let sized: Vec<Option<String>> = o
                        .projects
                        .iter()
                        .map(|row| row.total.is_some().then(|| prefix_at(row, true)))
                        .collect();
                    project_rows_tall(&table, &sized)
                }
                None => render(false),
            }
        }
        Output::Show(o) => crate::show_text::render(&o.fields, painter, layout.width),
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
            halt_line(&o.halts),
            match &o.next {
                Some(fields) => crate::show_text::render(fields, painter, layout.width),
                None => "nothing ready".into(),
            }
        ),
        Output::Recent(o) => recent_lines(o, painter, layout.width),
        Output::Decay(o) => decay_lines(o),
        Output::Revive(o) => revive_lines(o),
        Output::List(o) => {
            let table = task_table(&o.tasks, o.sections.as_deref(), o.date, painter, layout);
            let mut rendered = format!("{}{table}", halt_line(&o.halts));
            let shown = displayed(&o.tasks, o.sections.as_deref());
            append_actions(&mut rendered, shown.into_iter().map(|row| (row.id.as_str(), row.actions.as_deref())), painter, layout);
            rendered
        }
        Output::Pending(o) => {
            let mut lines = Vec::new();
            if !o.coverage.complete {
                let suffix = if o.coverage.unavailable_projects.is_empty() {
                    String::new()
                } else {
                    format!(
                        " (unavailable projects: {})",
                        o.coverage.unavailable_projects.join(", ")
                    )
                };
                lines.push(format!("coverage incomplete{suffix}"));
            }
            if o.items.is_empty() {
                lines.push("no pending decisions".into());
            } else {
                for item in &o.items {
                    match item {
                        super::contract::PendingItem::Decision {
                            task,
                            opened_at,
                            decision,
                            ..
                        } => {
                            let when = opened_at.as_deref().unwrap_or("-");
                            let summary = decision.data.text.lines().next().unwrap_or("");
                            let mut tags = Vec::new();
                            if decision.scope_changed_since_open == Some(true) {
                                tags.push("scope changed".to_string());
                            }
                            if !decision.open_dependents.tasks.is_empty() {
                                tags.push(format!(
                                    "{} open dep(s)",
                                    decision.open_dependents.tasks.len()
                                ));
                            } else if !decision.open_dependents.complete {
                                tags.push("deps incomplete".to_string());
                            }
                            if let Some(seen) = &decision.seen_scope {
                                tags.push(format!("scope:{}", &seen[..seen.len().min(12)]));
                            }
                            let meta = if tags.is_empty() {
                                String::new()
                            } else {
                                format!("  [{}]", tags.join(", "))
                            };
                            lines.push(format!(
                                "{}  {}  {}  {}{}  {}  {}",
                                task.id,
                                decision.data.kind.as_str(),
                                decision.id,
                                when,
                                meta,
                                task.title,
                                summary
                            ));
                        }
                        super::contract::PendingItem::LegacyWait {
                            task,
                            opened_at,
                            source,
                            host,
                            reason,
                            text,
                            ..
                        } => {
                            let when = opened_at.as_deref().unwrap_or("-");
                            let summary = text
                                .as_deref()
                                .and_then(|s| s.lines().next())
                                .unwrap_or("-");
                            let mut label = format!("legacy:{source}");
                            if let Some(reason) = reason.as_deref().filter(|r| !r.is_empty()) {
                                label.push('/');
                                label.push_str(reason);
                            }
                            if let Some(host) = host.as_deref().filter(|h| !h.is_empty()) {
                                label.push('@');
                                label.push_str(host);
                            }
                            lines.push(format!(
                                "{}  {}  -  {}  {}  {}",
                                task.id, label, when, task.title, summary
                            ));
                        }
                    }
                }
            }
            lines.join("\n")
        }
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
        Output::Parked(o) => {
            let review = o.tasks.iter().any(|row| row.needs_review == Some(true));
            let mut rendered = match &o.sections {
                None => parked_table(&o.tasks, painter, layout, None, review),
                Some(sections) => project_sections_table(
                    sections,
                    &parked_columns(),
                    |index| {
                        let row = &o.tasks[index];
                        row.park.is_some().then(|| parked_row(row, painter, review))
                    },
                    painter,
                    layout,
                ),
            };
            let shown = displayed(&o.tasks, o.sections.as_deref());
            append_actions(&mut rendered, shown.into_iter().map(|row| (row.id.as_str(), row.actions.as_deref())), painter, layout);
            rendered
        }
        Output::Quiet(o) => quiet_table(&o.tasks, painter, layout),
        Output::Goals(o) => super::goals::render(o, painter, layout),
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
        Output::Prime(o) => {
            let mut marks = Marks::of(&o.closeout)
                .or(Marks::of_tree(&o.roadmap, TypeColumn::Labeled))
                .or(Marks::of(&o.ready))
                .or(Marks::of(&o.doing));
            marks.review |= o.parked.iter().any(|row| row.needs_review == Some(true));
            let columns = task_columns(marks, true);
            let rows_of = |rows: &[TaskSummary]| -> Vec<crate::table::Row> {
                rows.iter()
                    .map(|row| task_row(row, DateColumn::Updated, painter, marks, true, ""))
                    .collect()
            };
            let closeout = rows_of(&o.closeout);
            let ready_ids: std::collections::HashSet<&str> =
                o.ready.iter().map(|row| row.id.as_str()).collect();
            let mut roadmap = Vec::new();
            let mut ungrouped = Vec::new();
            let mut listed_under_ready = 0;
            let mut displayed_works: Vec<&GoalWork> = Vec::new();
            displayed_works.extend(o.closeout.iter().filter_map(|r| r.goal_work.as_ref()));
            displayed_works.extend(o.lanes.iter().filter_map(|r| r.lane.goal_work.as_ref()));
            let mut root_goal_headings = 0;
            for node in &o.roadmap {
                let rows = if is_grouped_root(node) {
                    &mut roadmap
                } else {
                    &mut ungrouped
                };
                if node.summary.goal_work.is_some() {
                    collect_tree_goal_work(std::slice::from_ref(node), &mut displayed_works);
                    let mut rails = Vec::new();
                    tree_rows(
                        std::slice::from_ref(node),
                        &mut rails, None, false,
                        &mut root_goal_headings,
                        &TreeRender { painter, marks, width: layout.width, layout: TreeLayout::Ordinary },
                        rows,
                    );
                } else if ready_ids.contains(node.summary.id.as_str()) {
                    listed_under_ready += 1;
                } else {
                    rows.push(task_row(
                        &node.summary,
                        DateColumn::Updated,
                        painter,
                        marks,
                        true,
                        "",
                    ));
                }
            }
            displayed_works.extend(o.ready.iter().filter_map(|r| r.goal_work.as_ref()));
            displayed_works.extend(o.doing.iter().filter_map(|r| r.goal_work.as_ref()));
            let ready = rows_of(&o.ready);
            let doing = rows_of(&o.doing);
            let mut shared = crate::table::shared_widths(
                &columns,
                &[&closeout, &roadmap, &ungrouped, &ready, &doing],
                layout.headers,
            );
            let pad = if marks.review { 2 } else { 0 };
            let id = shared
                .id()
                .unwrap_or(0)
                .max(
                    o.parked
                        .iter()
                        .map(|row| row.id.len() + pad)
                        .max()
                        .unwrap_or(0),
                )
                .max(
                    o.lanes
                        .iter()
                        .map(|row| row.lane.id.len() + pad)
                        .max()
                        .unwrap_or(0),
                );
            shared.0[0] = Some(id);
            let section = |rows: &[crate::table::Row]| {
                crate::table::render(&columns, rows, layout, Some(&shared), painter)
            };
            let project = |prefix: &str| {
                present::project(prefix, o.project_colors.get(prefix).copied()).paint(painter)
            };
            let projects = o.projects.iter().map(|prefix| project(prefix)).collect::<Vec<_>>().join(", ");
            let header = match (&o.prefix, &o.group) {
                (Some(prefix), _) => format!("project {}", project(prefix)),
                (None, Some(group)) => format!("group {group}: projects {projects}"),
                (None, None) => format!("projects {projects}"),
            };
            // One row, so labels stay beside their values instead of over them - but the
            // columns and their colors are the same definition `projects` renders.
            let counts: Vec<String> = count_columns(&o.counts, o.closed)
                .into_iter()
                .map(|column| {
                    let value = column.value.to_string();
                    let value = match column.style {
                        Some(style) => painter.paint(style, &value),
                        None => value,
                    };
                    format!("{} {value}", column.label)
                })
                .collect();
            let mut rendered = format!("{}{header}\n{}\n", halt_line(&o.halts), counts.join("  "));
            if o.periodic.scheduled > 0 {
                let next = o
                    .periodic
                    .next_due
                    .as_deref()
                    .expect("scheduled recurrences have a next due date");
                let days = o
                    .periodic
                    .in_days
                    .expect("a next due date has a relative day count");
                rendered.push_str(&format!(
                    "periodic: {} scheduled, next due {} (in {days}d)\n",
                    o.periodic.scheduled,
                    crate::time::display_day(next)
                ));
            }
            if o.deferred.waiting > 0 || o.deferred.due > 0 {
                let mut line = match (&o.deferred.next, o.deferred.in_days) {
                    (Some(next), Some(days)) => {
                        format!(
                            "deferred: {} waiting, next {next} (in {days}d)",
                            o.deferred.waiting
                        )
                    }
                    _ => format!("deferred: {} waiting", o.deferred.waiting),
                };
                if o.deferred.due > 0 {
                    line.push_str(&format!("; {} due", o.deferred.due));
                }
                rendered.push_str(&line);
                rendered.push('\n');
            }
            rendered.push_str(&format!(
                "\n{}\n",
                painter.paint(Style::Emphasis, "closeout:")
            ));
            rendered.push_str(&section(&closeout));
            if !o.lanes.is_empty() {
                rendered.push_str(&format!("\n{}\n", painter.paint(Style::Emphasis, "lanes:")));
                rendered.push_str(&lane_table(
                    &o.lanes,
                    painter,
                    layout,
                    Some(&crate::table::Widths::id_only(id, 5)),
                    false,
                    marks.review,
                    true,
                ));
            }
            rendered.push_str(&format!(
                "\n{}\n",
                painter.paint(Style::Emphasis, "roadmap:")
            ));
            rendered.push_str(&section(&roadmap));
            rendered.push_str(&format!(
                "{listed_under_ready} childless root(s) are listed under ready\n"
            ));
            if !ungrouped.is_empty() {
                rendered.push('\n');
                rendered.push_str(&ungrouped_heading(marks, painter, layout));
                rendered.push_str(&section(&ungrouped));
            }
            rendered.push_str(&format!(
                "\n{}\n",
                painter.paint(Style::Emphasis, "parked:")
            ));
            rendered.push_str(&parked_table(
                &o.parked,
                painter,
                layout,
                Some(&crate::table::Widths::id_only(id, 7)),
                marks.review,
            ));
            rendered.push_str(&format!("\n{}\n", painter.paint(Style::Emphasis, "ready:")));
            rendered.push_str(&section(&ready));
            rendered.push_str(&format!("\n{}\n", painter.paint(Style::Emphasis, "doing:")));
            rendered.push_str(&section(&doing));
            if !o.recent.is_empty() {
                rendered.push_str(&format!("\n{}\n", painter.paint(Style::Emphasis, "recent:")));
                for row in &o.recent {
                    rendered.push_str(&prime_recent_line(row, &o.project_colors, painter,
                        layout.width.unwrap_or(crate::show_text::MEASURE)));
                    rendered.push('\n');
                }
            }
            if let Some(legend) = render_goal_legend(&displayed_works, true, painter, layout) {
                rendered.push('\n');
                rendered.push_str(&legend);
            }
            rendered
        }
        Output::Lanes(o) => lane_table(&o.lanes, painter, layout, None, true, false, false),
        Output::Blockers(o) => crate::blockers_text::render(o, painter, layout),
        Output::Graph(o) => o.text.clone(),
        Output::Check(o) => {
            let mut rendered = String::new();
            if let Some(growth) = &o.growth {
                use crate::table::{Column, Row};
                let wide = growth.iter().any(|row| row.project.is_some());
                let mut columns = Vec::with_capacity(if wide { 8 } else { 7 });
                if wide {
                    columns.push(Column::fixed("project"));
                }
                columns.extend([
                    Column::fixed("id"),
                    Column::right("record bytes"),
                    Column::right("body bytes"),
                    Column::right("notes"),
                    Column::right("note text bytes"),
                    Column::right("duplicate bytes"),
                    Column::right("archived bytes"),
                ]);
                let rows: Vec<_> = growth
                    .iter()
                    .map(|row| {
                        let mut cells = Vec::with_capacity(columns.len());
                        if wide {
                            cells.push(row.project.clone().unwrap_or_default());
                        }
                        cells.extend([
                            row.id.clone(),
                            row.record_bytes.to_string(),
                            row.body_bytes.to_string(),
                            row.note_count.to_string(),
                            row.note_text_bytes.to_string(),
                            row.duplicate_note_text_bytes.to_string(),
                            row.archived_bytes.to_string(),
                        ]);
                        Row::new(cells)
                    })
                    .collect();
                let headed = crate::table::Layout {
                    headers: true,
                    ..*layout
                };
                rendered.push_str(&crate::table::render(
                    &columns, &rows, &headed, None, painter,
                ));
                rendered.push_str("\nPlace bulky evidence in attachments or records documents; preserve original bytes before editing a body.\n");
            }

            for finding in &o.errors {
                let line = match &finding.project {
                    Some(project) => format!(
                        "error: {project}: {} [{}] {}",
                        finding.file, finding.kind, finding.detail
                    ),
                    None => format!(
                        "error: {} [{}] {}",
                        finding.file, finding.kind, finding.detail
                    ),
                };
                rendered.push_str(&painter.paint(Style::Error, &line));
                rendered.push('\n');
            }
            if o.errors.is_empty() {
                rendered.push_str(&painter.paint(Style::Ok, "ok"));
                rendered.push('\n');
            }
            rendered
        }
        Output::Frontier(o) => frontier_pretty(o, painter, layout),
        Output::DependencyTree(o) => {
            let mut rendered = String::new();
            if let Some(root) = &o.root {
                dependency_tree_lines(
                    root,
                    &mut Vec::new(),
                    None,
                    false,
                    painter,
                    layout.width,
                    &mut rendered,
                );
            }
            rendered
        }
        Output::Tree(o) => {
            if o.nodes.is_empty() {
                return String::new();
            }
            let marks = Marks::of_tree(&o.nodes, TypeColumn::Leading);
            let columns = task_columns(marks, true);
            let mut rows = Vec::new();
            let mut ungrouped = Vec::new();
            let render = TreeRender { painter, marks, width: layout.width, layout: o.layout };
            let mut root_goal_headings = 0;
            for node in &o.nodes {
                let grouped = match o.layout {
                    TreeLayout::Ordinary => is_grouped_root(node),
                    TreeLayout::Filtered => node.summary.goal || node.summary.lane,
                };
                let section = if grouped {
                    &mut rows
                } else {
                    &mut ungrouped
                };
                tree_rows(
                    std::slice::from_ref(node),
                    &mut Vec::new(),
                    None,
                    false,
                    &mut root_goal_headings,
                    &render,
                    section,
                );
            }
            let shared = crate::table::shared_widths(&columns, &[&rows, &ungrouped], layout.headers);
            let section = |rows: &[crate::table::Row]| {
                crate::table::render(&columns, rows, layout, Some(&shared), painter)
            };
            let mut rendered = section(&rows);
            if !ungrouped.is_empty() {
                if !rows.is_empty() {
                    rendered.push('\n');
                    rendered.push_str(&ungrouped_heading(marks, painter, layout));
                }
                rendered.push_str(&section(&ungrouped));
            }
            let mut displayed_works = Vec::new();
            collect_tree_goal_work(&o.nodes, &mut displayed_works);
            if let Some(legend) = render_goal_legend(&displayed_works, false, painter, layout) {
                rendered.push('\n');
                rendered.push_str(&legend);
            }
            rendered
        }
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

/// One row per lane: id, priority, title, then its state with the pick or its main
/// cause (docs/user-guide.md). `detail` adds the guidance and the active claims under each
/// row, as `tasks lanes` prints them; `prime` leaves them out.
fn lane_table(
    rows: &[LaneRow],
    painter: &Painter,
    layout: &crate::table::Layout,
    widths: Option<&crate::table::Widths>,
    detail: bool,
    pad: bool,
    show_work: bool,
) -> String {
    use crate::table::{Column, Detail, Row};
    let mut columns = vec![Column::fixed("id"), Column::fixed("P")];
    if show_work {
        columns.push(Column::fixed("work"));
    }
    // Every lane row is headed, so the lane's title is on its heading line.
    columns.push(Column::wrap("state", 20, None));
    let task = |row: &TaskSummary| {
        format!(
            "{} {}",
            present::id(&row.id, row.project_color).paint(painter),
            present::title(&row.title, row.project_color, row.activity).paint(painter)
        )
    };
    let built: Vec<Row> = rows
        .iter()
        .map(|row| {
            let state = match row.state {
                LaneState::Ready => {
                    let pick = row.pick.as_ref().expect("a ready lane has a pick");
                    format!(
                        "{} {}",
                        painter.paint(Style::Emphasis, "ready →"),
                        task(pick)
                    )
                }
                LaneState::Held => {
                    let first = row
                        .held
                        .first()
                        .expect("a held lane names what it waits for");
                    painter.paint(
                        Style::Emphasis,
                        &format!("held: {} ← {}", first.need, first.holder),
                    )
                }
                LaneState::Waiting => painter.paint(Style::Emphasis, &waiting_text(&row.causes)),
                LaneState::Paused => painter.paint(Style::Emphasis, "paused"),
                LaneState::Empty => painter.paint(Style::Emphasis, "empty"),
            };
            let lane_id = if row.lane.goal_work.is_some() {
                present::goal_id(&row.lane.id, row.lane.project_color)
            } else {
                present::id(&row.lane.id, row.lane.project_color)
            };
            let mut cells = vec![
                format!("{}{}", if pad { "  " } else { "" }, lane_id.paint(painter)),
                present::priority(row.lane.priority).paint(painter),
            ];
            if show_work {
                cells.push(
                    row.lane
                        .goal_work
                        .as_ref()
                        .map(|work| present::goal_work(work).paint(painter))
                        .unwrap_or_default(),
                );
            }
            cells.push(state);
            let mut built = Row::new(cells);
            built.heading = Some(crate::table::Heading {
                prefix: if pad { "  " } else { "" }.into(),
                title: row.lane.title.clone(),
                role: Role::LaneHeading,
                color: heading_hue(&row.lane, Role::LaneHeading, 0),
                rail: String::new(),
            });
            if detail {
                if let Some(guidance) = &row.guidance {
                    built
                        .details
                        .push(("guide", Detail::Wrap(guidance.clone())));
                }
                for active in &row.active {
                    let holder = active
                        .claim
                        .as_ref()
                        .map(|claim| {
                            painter.paint(
                                Style::Chrome,
                                &format!(" @{} [{}]", claim.owner, claim.session),
                            )
                        })
                        .unwrap_or_default();
                    built
                        .details
                        .push(("active", Detail::Wrap(format!("{}{holder}", task(active)))));
                }
            }
            built
        })
        .collect();
    crate::table::render(&columns, &built, layout, widths, painter)
}

/// `waiting: 2 user, 1 deferred`: every cause with its count, the largest first, ties in
/// table order.
fn waiting_text(causes: &Causes) -> String {
    let mut entries = causes.entries();
    entries.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let parts: Vec<String> = entries
        .iter()
        .map(|(cause, count)| format!("{count} {cause}"))
        .collect();
    format!("waiting: {}", parts.join(", "))
}

/// The optional marks a pretty task table reserves, decided once per command output so a
/// per-section decision cannot shift columns between adjacent sections.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Marks {
    /// The `* ` prefix on the id cell (docs/user-guide.md).
    review: bool,
    /// The `||` column.
    parallel: bool,
    kind: Option<TypeColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TypeColumn {
    Leading,
    Labeled,
}

impl Marks {
    fn of(rows: &[TaskSummary]) -> Marks {
        Marks {
            review: rows.iter().any(|row| row.needs_review),
            parallel: any_parallel(rows),
            kind: any_type(rows).then_some(TypeColumn::Labeled),
        }
    }

    fn of_tree(nodes: &[TreeNode], kind: TypeColumn) -> Marks {
        Marks {
            review: any_needs_review_tree(nodes),
            parallel: any_parallel_tree(nodes),
            kind: any_type_tree(nodes).then_some(kind),
        }
    }

    fn or(self, other: Marks) -> Marks {
        Marks {
            review: self.review || other.review,
            parallel: self.parallel || other.parallel,
            kind: self.kind.or(other.kind),
        }
    }

    fn leading_type_width(self) -> usize {
        if matches!(self.kind, Some(TypeColumn::Leading)) {
            3
        } else {
            0
        }
    }
}

fn any_needs_review_tree(nodes: &[TreeNode]) -> bool {
    nodes
        .iter()
        .any(|node| node.summary.needs_review || any_needs_review_tree(&node.children))
}

/// Whether a pretty rendering must reserve the parallel column. Decided once per command
/// output so a per-section decision cannot shift dates between adjacent siblings.
fn any_parallel(rows: &[TaskSummary]) -> bool {
    rows.iter().any(|row| row.parallel)
}

fn any_parallel_tree(nodes: &[TreeNode]) -> bool {
    nodes
        .iter()
        .any(|node| node.summary.parallel || any_parallel_tree(&node.children))
}

/// The one-letter type marker for a summary row: `≡` for a lane, `◆` for any other goal,
/// `p` for a record carrying a cadence, and nothing otherwise. Goals never recur, so the
/// marks never compete for the slot. A future type is another arm here, another letter in
/// the same slot; the column is reserved once per output (see `any_type`), so it is never
/// a layout change.
fn type_letter(row: &TaskSummary) -> Option<char> {
    if row.lane {
        return Some('≡');
    }
    if row.goal {
        return Some('◆');
    }
    row.periodic.as_ref().map(|_| 'p')
}

/// Whether a pretty rendering must reserve the type column. Same once-per-output rule as
/// `any_parallel`, so dates stay aligned between adjacent siblings.
fn any_type(rows: &[TaskSummary]) -> bool {
    rows.iter().any(|row| type_letter(row).is_some())
}

fn any_type_tree(nodes: &[TreeNode]) -> bool {
    nodes
        .iter()
        .any(|node| type_letter(&node.summary).is_some() || any_type_tree(&node.children))
}

fn task_columns(marks: Marks, show_work: bool) -> Vec<crate::table::Column> {
    use crate::table::Column;
    let mut columns = vec![
        Column::fixed("id"),
        Column::fixed("P"),
        Column::fixed("size"),
        Column::fixed("cx"),
        Column::fixed("process"),
        Column::fixed("status"),
    ];
    if show_work {
        columns.push(Column::fixed("work"));
    }
    if marks.parallel {
        columns.push(Column::fixed("||"));
    }
    match marks.kind {
        Some(TypeColumn::Leading) => columns.insert(0, Column::fixed("")),
        Some(TypeColumn::Labeled) => columns.push(Column::fixed("type")),
        None => {}
    }
    columns.push(Column::fixed("date"));
    columns.push(Column::wrap("title", 20, None));
    columns
}

fn task_row(
    row: &TaskSummary,
    date: DateColumn,
    painter: &Painter,
    marks: Marks,
    show_work: bool,
    prefix: &str,
) -> crate::table::Row {
    let date = match date {
        DateColumn::Updated => Some(present::date(&row.updated, row.project_color)),
        DateColumn::Created => Some(present::date(&row.created, row.project_color)),
        DateColumn::Due => match (&row.periodic, &row.deferred) {
            (Some(periodic), _) => match (&periodic.due, periodic.due_now) {
                (Some(due), _) => Some(present::date(due, row.project_color)),
                (None, true) => Some(present::today(row.project_color)),
                (None, false) => None,
            },
            (None, Some(deferred)) => Some(present::date(&deferred.until, row.project_color)),
            (None, None) => None,
        },
    }
    .map(|span| span.paint(painter))
    .unwrap_or_else(|| "-".into());
    let id_span = if row.goal_work.is_some() {
        present::goal_id(&row.id, row.project_color)
    } else {
        present::id(&row.id, row.project_color)
    };
    let mut cells = vec![
        format!(
            "{}{prefix}{}",
            present::review_mark(row.needs_review, marks.review).paint(painter),
            id_span.paint(painter)
        ),
        present::priority(row.priority).paint(painter),
        present::size(row.size).paint(painter),
        present::complexity(row.complexity).paint(painter),
        present::process(row.process, "-").paint(painter),
        present::status(row.status).paint(painter),
    ];
    if show_work {
        cells.push(
            row.goal_work
                .as_ref()
                .map(|work| present::goal_work(work).paint(painter))
                .unwrap_or_default(),
        );
    }
    if marks.parallel {
        cells.push(if row.parallel {
            "||".into()
        } else {
            String::new()
        });
    }
    if let Some(kind) = marks.kind {
        let cell = type_letter(row)
            .map(|letter| painter.paint(Style::Emphasis, &letter.to_string()))
            .unwrap_or_default();
        match kind {
            TypeColumn::Leading => cells.insert(0, cell),
            TypeColumn::Labeled => cells.push(cell),
        }
    }
    cells.push(date);
    cells.push(title_cell(row, painter, true));
    crate::table::Row::new(cells)
}

/// The title and the suffixes that ride with it: tags, a due cadence, a deferral, a quiet
/// recipe, the owner.
/// A headed row (`title: false`) keeps only the suffixes: its title is on the heading line.
fn title_cell(row: &TaskSummary, painter: &Painter, title: bool) -> String {
    let mut cell = if title {
        present::title(&row.title, row.project_color, row.activity).paint(painter)
    } else {
        String::new()
    };
    if !row.tags.is_empty() {
        cell.push(' ');
        cell.push_str(&painter.paint(Style::Chrome, "["));
        for span in present::tags(&row.tags, &row.tag_colors) {
            cell.push_str(&span.paint(painter));
        }
        cell.push_str(&painter.paint(Style::Chrome, "]"));
    }
    if let Some(periodic) = row.periodic.as_ref().filter(|periodic| periodic.due_now) {
        let when = periodic
            .due
            .as_deref()
            .map(crate::time::display_day)
            .unwrap_or_else(|| "now".into());
        cell.push_str("  ");
        cell.push_str(&painter.paint(
            Style::Emphasis,
            &format!("every {}, due {when}", periodic.every),
        ));
    }
    if let Some(deferred) = &row.deferred {
        let text = if deferred.due {
            format!("due {}", deferred.until)
        } else {
            format!("defer {}", deferred.until)
        };
        cell.push_str("  ");
        cell.push_str(&painter.paint(Style::Emphasis, &text));
    }
    if let Some(park) = row
        .park
        .as_ref()
        .filter(|park| park.reason == Some(crate::claims::Reason::Quiet))
    {
        let text = format!("waits on {}", stop_text(park));
        cell.push_str("  ");
        cell.push_str(&painter.paint(Style::Emphasis, &text));
    }
    let owner = match &row.claim {
        Some(claim) => Some(present::claim(claim)),
        None => row.owner.as_deref().map(present::owner),
    };
    if let Some(owner) = owner {
        cell.push(' ');
        cell.push_str(
            &present::Span {
                text: format!("@{}", owner.text),
                ..owner
            }
            .paint(painter),
        );
    }
    if title {
        cell
    } else {
        cell.trim_start().to_string()
    }
}

/// The heading a row gets in a tree: a lane, or a top-level goal (a goal whose parent is
/// a lane, or a root goal with no lane above it). Subgoals and leaves get none.
fn heading_role(row: &TaskSummary) -> Option<Role> {
    if row.lane {
        return Some(Role::LaneHeading);
    }
    let under_lane = row.parent.is_some()
        && row.parent.as_deref() == row.in_lane.as_ref().map(|lane| lane.to_string()).as_deref();
    let root = row.parent.is_none() && row.in_lane.is_none();
    (row.goal && (under_lane || root)).then_some(Role::GoalHeading)
}

/// A heading's hue: the project colour for a lane, the goal hue for its `ordinal` among
/// its headed sibling goals for a goal; none for an uncoloured or near-grey project, which
/// leaves the heading bold alone.
fn heading_hue(row: &TaskSummary, role: Role, ordinal: usize) -> Option<Rgb> {
    match role {
        Role::LaneHeading => crate::style::heading_color(row.project_color),
        Role::GoalHeading => row
            .project_color
            .and_then(|project| crate::style::goal_hue(project, ordinal)),
    }
}

pub(crate) struct TreeGuides {
    pub(crate) branch: String,
    pub(crate) continuation: String,
    pub(crate) cells: usize,
}

pub(crate) fn tree_guides(
    rails: &[(bool, Option<Rgb>)],
    parent_rail: Option<Rgb>,
    has_more: bool,
    key_width: usize,
    width: Option<usize>,
    painter: &Painter,
) -> TreeGuides {
    let depth = rails.len();
    let visible_depth = width.map_or(depth, |width| {
        depth.min(width.saturating_sub(key_width) / 3)
    });
    let mut guides = String::new();
    for (col_idx, &(ancestor_has_more, color)) in rails
        .iter()
        .enumerate()
        .skip((depth + 1).saturating_sub(visible_depth))
    {
        let seg = if ancestor_has_more { "│  " } else { "   " };
        guides.push_str(&present::tree_guide(seg, color, col_idx).paint(painter));
    }
    let guide = |segment: &str| {
        if visible_depth == 0 {
            String::new()
        } else {
            present::tree_guide(segment, parent_rail, depth).paint(painter)
        }
    };
    TreeGuides {
        cells: visible_depth * 3,
        branch: format!("{guides}{}", guide(if has_more { "├─ " } else { "└─ " })),
        continuation: format!("{guides}{}", guide(if has_more { "│  " } else { "   " })),
    }
}

struct TreeRender<'a> {
    painter: &'a Painter,
    marks: Marks,
    width: Option<usize>,
    layout: TreeLayout,
}

/// `rails` holds, per ancestor depth, whether that ancestor has later siblings and the
/// colour of the rail connecting them (its parent's): a lane's rails take the project
/// colour, rails inside a top-level goal's subtree that goal's hue. Headed goals among
/// `nodes` take the recipe's goal turns in display order, counted in `goal_headings`, which
/// a caller rendering sibling roots one at a time shares across them.
fn tree_rows(
    nodes: &[TreeNode],
    rails: &mut Vec<(bool, Option<Rgb>)>,
    parent_rail: Option<Rgb>,
    parent_is_lane: bool,
    goal_headings: &mut usize,
    render: &TreeRender<'_>,
    rows: &mut Vec<crate::table::Row>,
) {
    let TreeRender {
        painter,
        marks,
        width,
        layout,
    } = *render;
    let depth = rails.len();
    let pad = if marks.review { "  " } else { "" };
    let lead = marks.leading_type_width();
    let branches = nodes
        .iter()
        .filter(|node| layout == TreeLayout::Filtered || !node.children.is_empty());
    let leaves = nodes
        .iter()
        .filter(|node| layout == TreeLayout::Ordinary && node.children.is_empty());
    for (index, node) in branches.chain(leaves).enumerate() {
        let has_more = index + 1 < nodes.len();
        let summary = &node.summary;
        let key_width = lead + pad.len() + summary.id.len();
        let TreeGuides {
            branch,
            continuation,
            ..
        } = tree_guides(rails, parent_rail, has_more, key_width, width, painter);
        let role = match layout {
            TreeLayout::Ordinary => heading_role(summary),
            TreeLayout::Filtered if summary.lane => Some(Role::LaneHeading),
            TreeLayout::Filtered if summary.goal && (depth == 0 || parent_is_lane) => {
                Some(Role::GoalHeading)
            }
            TreeLayout::Filtered => None,
        };
        let ordinal = *goal_headings;
        if role == Some(Role::GoalHeading) {
            *goal_headings += 1;
        }
        let own_rail = match role {
            Some(Role::GoalHeading) => summary
                .project_color
                .and_then(|project| crate::style::goal_hue(project, ordinal))
                .or(summary.project_color),
            _ if depth == 0 => summary.project_color,
            _ => parent_rail,
        };
        let mut row = match role {
            None => task_row(summary, DateColumn::Updated, painter, marks, true, &branch),
            Some(role) => {
                let mut row = task_row(
                    summary,
                    DateColumn::Updated,
                    painter,
                    marks,
                    true,
                    &continuation,
                );
                *row.cells
                    .last_mut()
                    .expect("a task row ends with its title") = title_cell(summary, painter, false);
                row.heading = Some(crate::table::Heading {
                    prefix: format!("{pad}{branch}"),
                    title: summary.title.clone(),
                    role,
                    color: heading_hue(summary, role, ordinal),
                    rail: format!("{pad}{continuation}"),
                });
                row
            }
        };
        row.tree_rail = Some(format!("{pad}{continuation}"));
        rows.push(row);
        rails.push((has_more, parent_rail));
        tree_rows(
            &node.children,
            rails,
            own_rail,
            summary.lane,
            &mut 0,
            render,
            rows,
        );
        rails.pop();
    }
}

/// `--by-project`: each section's heading, then its table, with one blank line between
/// sections and every fixed column sized once across all of them so they line up. A
/// section left without rows (`row_of` gives none) prints nothing.
fn project_sections_table(
    sections: &[ProjectSection],
    columns: &[crate::table::Column],
    row_of: impl Fn(usize) -> Option<crate::table::Row>,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    let built: Vec<(&ProjectSection, Vec<crate::table::Row>)> = sections
        .iter()
        .map(|section| {
            (
                section,
                section
                    .rows
                    .iter()
                    .filter_map(|&index| row_of(index))
                    .collect::<Vec<_>>(),
            )
        })
        .filter(|(_, rows)| !rows.is_empty())
        .collect();
    let slices: Vec<&[crate::table::Row]> = built.iter().map(|(_, rows)| rows.as_slice()).collect();
    let shared = crate::table::shared_widths(columns, &slices, layout.headers);
    let mut rendered = String::new();
    for (position, (section, rows)) in built.iter().enumerate() {
        if position > 0 {
            rendered.push('\n');
        }
        rendered.push_str(&present::heading(&section.heading, section.color).paint(painter));
        rendered.push('\n');
        rendered.push_str(&crate::table::render(
            columns,
            rows,
            layout,
            Some(&shared),
            painter,
        ));
    }
    rendered
}

/// The rows in the order a listing shows them: its sections' order under `--by-project`.
fn displayed<'a, T>(rows: &'a [T], sections: Option<&[ProjectSection]>) -> Vec<&'a T> {
    match sections {
        None => rows.iter().collect(),
        Some(sections) => sections
            .iter()
            .flat_map(|section| section.rows.iter().map(|&index| &rows[index]))
            .collect(),
    }
}

fn task_table(
    rows: &[TaskSummary],
    sections: Option<&[ProjectSection]>,
    date: DateColumn,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    use crate::table::Detail;

    let marks = Marks::of(rows);
    let mut columns = task_columns(marks, false);
    // Leave room for a wrapping title beside the id and date. Marks::of
    // always places optional columns between the id and date.
    let compact = layout.width.is_some_and(|width| width <= 100)
        && rows.first().is_some_and(|row| row.ranking.is_some());
    let metadata = 1..columns.len() - 2;
    let labels = if compact {
        columns
            .drain(metadata.clone())
            .map(|col| col.header)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let build = |row: &TaskSummary| {
        let mut rendered = task_row(row, date, painter, marks, false, "");
        if let Some(ranking) = &row.ranking {
            if compact {
                let values = rendered
                    .cells
                    .drain(metadata.clone())
                    .zip(&labels)
                    .filter(|(value, _)| !value.is_empty())
                    .map(|(value, label)| match *label {
                        "P" | "||" => value,
                        _ => format!("{label} {value}"),
                    })
                    .collect::<Vec<_>>();
                rendered
                    .details
                    .push(("details", Detail::Wrap(values.join("  "))));
            }
            rendered
                .details
                .push(("score", Detail::Wrap(format!("{:.3}", ranking.score))));
            rendered.details.push((
                "matched_fields",
                Detail::Wrap(ranking.matched_fields.join(", ")),
            ));
        }
        rendered
    };
    if let Some(sections) = sections {
        project_sections_table(
            sections,
            &columns,
            |i| Some(build(&rows[i])),
            painter,
            layout,
        )
    } else {
        let built = rows.iter().map(build).collect::<Vec<_>>();
        crate::table::render(&columns, &built, layout, None, painter)
    }
}

fn parked_columns() -> Vec<crate::table::Column> {
    use crate::table::Column;
    vec![
        Column::fixed("id"),
        Column::fixed("status"),
        Column::fixed("phase"),
        Column::fixed("waits on"),
        Column::fixed("parked"),
        Column::wrap("title", 20, Some(50)),
        Column::wrap("next", 40, None),
    ]
}

/// What a parked row waits on, as `describe_stop` writes it.
fn stop_text(park: &crate::output::ParkInfo) -> String {
    crate::claims::describe_stop(
        park.waiting_on,
        park.reason,
        park.conditions.as_ref(),
        park.minutes,
        &park.pins,
    )
}

pub fn format_park_wait(wait: &crate::park_wait::ParkWait) -> String {
    use crate::park_wait::{ItemWaitState, WaitDiagnostic, WaitState};

    let mut parts: Vec<String> = Vec::new();
    if let Some(cycle) = &wait.cycle {
        let joined: Vec<String> = cycle.iter().map(ToString::to_string).collect();
        parts.push(format!("cycle: {}", joined.join(" -> ")));
    }
    let mut source_unreadable = false;
    for diag in &wait.diagnostics {
        if let WaitDiagnostic::SourceUnreadable { task, .. } = diag {
            source_unreadable = true;
            parts.push(format!("source unreadable ({task})"));
        }
    }
    if !wait.tasks.is_empty() {
        let open: Vec<String> = wait
            .tasks
            .iter()
            .filter(|t| t.state == ItemWaitState::Open)
            .map(|t| t.id.to_string())
            .collect();
        let unknown: Vec<String> = wait
            .tasks
            .iter()
            .filter(|t| t.state == ItemWaitState::Unknown)
            .map(|t| t.id.to_string())
            .collect();
        let met: Vec<String> = wait
            .tasks
            .iter()
            .filter(|t| t.state == ItemWaitState::Met)
            .map(|t| t.id.to_string())
            .collect();
        if open.is_empty() && unknown.is_empty() {
            parts.push(format!("recorded dependencies met ({})", met.join(", ")));
        } else {
            if !open.is_empty() {
                parts.push(format!("open: {}", open.join(", ")));
            }
            if !unknown.is_empty() {
                parts.push(format!("unknown: {}", unknown.join(", ")));
            }
            if !met.is_empty() {
                parts.push(format!("met: {}", met.join(", ")));
            }
        }
    } else if !source_unreadable && wait.state == WaitState::Unbound {
        parts.push("unbound (no recorded dependencies)".to_string());
    }
    if let Some(decision) = &wait.decision {
        let text = match decision.state {
            ItemWaitState::Open => format!("decision {}:{} open", decision.task, decision.decision),
            ItemWaitState::Met => format!(
                "decision {}:{} resolved ({})",
                decision.task,
                decision.decision,
                decision
                    .disposition
                    .map(|outcome| outcome.as_str())
                    .unwrap_or("resolved")
            ),
            ItemWaitState::Unknown => {
                format!("decision {}:{} unknown", decision.task, decision.decision)
            }
        };
        parts.push(text);
    }
    for diag in &wait.diagnostics {
        match diag {
            WaitDiagnostic::SourceUnreadable { .. } => {}
            WaitDiagnostic::DownstreamCycle { path } => {
                let joined: Vec<String> = path.iter().map(ToString::to_string).collect();
                parts.push(format!("downstream cycle: {}", joined.join(" -> ")));
            }
            WaitDiagnostic::DownstreamUnknown { task, .. } => {
                parts.push(format!("downstream unknown: {task}"));
            }
        }
    }
    parts.join("; ")
}

fn parked_row(row: &ParkedRow, painter: &Painter, review: bool) -> crate::table::Row {
    let park = row.park.as_ref().expect("a parked row carries its park");
    let next_cell = match &row.wait {
        Some(wait) => {
            let label = format_park_wait(wait);
            if label.is_empty() {
                park.next_step.clone()
            } else {
                format!("[{label}] {}", park.next_step)
            }
        }
        None => park.next_step.clone(),
    };
    crate::table::Row::new(vec![
        format!(
            "{}{}",
            present::review_mark(row.needs_review == Some(true), review).paint(painter),
            present::id(&row.id, row.project_color).paint(painter)
        ),
        present::status_of(row.status).paint(painter),
        row.phase
            .map(crate::model::Phase::as_str)
            .unwrap_or("-")
            .to_string(),
        stop_text(park),
        present::date(&park.at, row.project_color).paint(painter),
        present::title(&row.title, row.project_color, row.activity).paint(painter),
        painter.paint(Style::Chrome, &next_cell),
    ])
}

fn parked_table(
    rows: &[ParkedRow],
    painter: &Painter,
    layout: &crate::table::Layout,
    widths: Option<&crate::table::Widths>,
    review: bool,
) -> String {
    let built: Vec<crate::table::Row> = rows
        .iter()
        .filter(|row| row.park.is_some())
        .map(|row| parked_row(row, painter, review))
        .collect();
    crate::table::render(&parked_columns(), &built, layout, widths, painter)
}

/// The compact conditions of a quiet park, then `[STALE]` when a pin was invalidated or
/// `[?]` when one could not be checked.
fn requires_cell(park: &crate::output::ParkInfo, painter: &Painter) -> String {
    use crate::pin::ValidityStatus;
    let badges = park
        .conditions
        .as_ref()
        .map(crate::conditions::RunConditions::compact_badges)
        .unwrap_or_default();
    let mut cell = if badges.is_empty() {
        "-".to_string()
    } else {
        badges.join(", ")
    };
    match park.validity.as_ref().map(|validity| validity.status) {
        Some(ValidityStatus::Invalidated) => {
            cell.push(' ');
            cell.push_str(&painter.paint(Style::Error, "[STALE]"));
        }
        Some(ValidityStatus::Unknown) => {
            cell.push(' ');
            cell.push_str(&painter.paint(Style::Warning, "[?]"));
        }
        Some(ValidityStatus::Valid) | None => {}
    }
    cell
}

fn quiet_table(rows: &[ParkedRow], painter: &Painter, layout: &crate::table::Layout) -> String {
    use crate::table::{Column, Detail, Row};
    let columns = [
        Column::fixed("id"),
        Column::fixed("P"),
        Column::fixed("requires"),
        Column::right("min"),
        Column::fixed("parked"),
        Column::wrap("title", 20, Some(50)),
        Column::wrap("next", 40, None),
    ];
    let built: Vec<Row> = rows
        .iter()
        .filter_map(|row| row.park.as_ref().map(|park| (row, park)))
        .map(|(row, park)| {
            let mut built = Row::new(vec![
                present::id(&row.id, row.project_color).paint(painter),
                match row.priority {
                    Some(priority) => present::priority(priority).paint(painter),
                    None => "P-".into(),
                },
                requires_cell(park, painter),
                park.minutes
                    .map_or_else(|| "-".into(), |minutes| format!("{minutes} min")),
                present::date(&park.at, row.project_color).paint(painter),
                present::title(&row.title, row.project_color, row.activity).paint(painter),
                painter.paint(Style::Chrome, &park.next_step),
            ]);
            built
                .details
                .push(("in", Detail::Whole(park.worktree.clone())));
            for pin in park.pins.iter().filter(|pin| pin.hold.is_some()) {
                built
                    .details
                    .push(("pin", Detail::Wrap(pin.short_summary())));
            }
            for check in park.validity.iter().flat_map(|validity| validity.failing()) {
                built.details.push(("pin", Detail::Wrap(check.describe())));
            }
            built
        })
        .collect();
    crate::table::render(&columns, &built, layout, None, painter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;
    use crate::output::{Format, ListOut, ParkInfo, PeriodicInfo};
    use crate::style::ColorMode;

    fn row(id: &str, parallel: bool) -> TaskSummary {
        TaskSummary {
            ranking: None,
            actions: None,
            id: id.into(),
            title: format!("title {id}"),
            long_title: None,
            tldr: None,
            project_color: None,
            activity: None,
            goal_work: None,
            goal: false,
            status: Status::Todo,
            priority: 2,
            size: None,
            complexity: None,
            process: None,
            owner: None,
            created: "2026-09-06".into(),
            updated: "2026-09-06".into(),
            started: None,
            completed: None,
            tags: vec![],
            tag_colors: Default::default(),
            source: None,
            step: None,
            model: None,
            agent: None,
            origin: None,
            depends: vec![],
            wake_on: vec![],
            parent: None,
            in_lane: None,
            child_count: 0,
            open_descendant_count: 0,
            claim: None,
            park: None,
            escalation: None,
            periodic: None,
            deferred: None,
            needs: vec![],
            parallel,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs_review: false,
            review_reason: None,
        }
    }

    fn recurring(id: &str) -> TaskSummary {
        let mut row = row(id, false);
        row.periodic = Some(PeriodicInfo {
            every: "30d".into(),
            last_done: None,
            due: None,
            due_now: true,
        });
        row
    }

    fn layout_at(width: usize) -> crate::table::Layout {
        crate::table::Layout {
            width: Some(width),
            headers: false,
        }
    }

    fn render_tasks(
        rows: &[TaskSummary],
        date: DateColumn,
        painter: &Painter,
        parallel: bool,
        kind: bool,
        layout: crate::table::Layout,
    ) -> String {
        let marks = Marks {
            parallel,
            kind: kind.then_some(TypeColumn::Labeled),
            ..Marks::of(rows)
        };
        let built: Vec<_> = rows
            .iter()
            .map(|row| task_row(row, date, painter, marks, false, ""))
            .collect();
        crate::table::render(&task_columns(marks, false), &built, &layout, None, painter)
    }

    fn render_tree(
        nodes: &[TreeNode],
        painter: &Painter,
        parallel: bool,
        kind: bool,
        layout: crate::table::Layout,
    ) -> String {
        let marks = Marks {
            parallel,
            kind: kind.then_some(TypeColumn::Leading),
            ..Marks::of_tree(nodes, TypeColumn::Leading)
        };
        let mut built = Vec::new();
        let mut rails = Vec::new();
        tree_rows(
            nodes,
            &mut rails,
            None,
            false,
            &mut 0,
            &TreeRender {
                painter,
                marks,
                width: layout.width,
                layout: TreeLayout::Ordinary,
            },
            &mut built,
        );
        crate::table::render(&task_columns(marks, true), &built, &layout, None, painter)
    }

    fn plain() -> Painter {
        Painter::new(ColorMode::Never, Format::Pretty, false)
    }

    #[test]
    fn the_marker_column_is_absent_when_nothing_is_marked() {
        let rows = [row("xx-000001", false), row("xx-000002", false)];
        assert!(!any_parallel(&rows));
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            false,
            crate::table::Layout::default(),
        );
        assert!(!text.contains("||"), "{text}");
        assert!(text.contains("todo  2026-09-06"), "{text}");
    }

    #[test]
    fn the_type_column_is_absent_when_nothing_recurs() {
        let rows = [row("xx-000001", false), row("xx-000002", false)];
        assert!(!any_type(&rows));
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            false,
            crate::table::Layout::default(),
        );
        assert!(!text.contains(" p "), "{text}");
        assert!(text.contains("todo  2026-09-06"), "{text}");
    }

    #[test]
    fn a_recurring_row_carries_the_type_letter_and_keeps_its_neighbour_aligned() {
        let rows = [recurring("xx-000001"), row("xx-000002", false)];
        assert!(any_type(&rows));
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            true,
            crate::table::Layout::default(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains("todo  p  2026-09-06"), "{}", lines[0]);
        assert!(lines[1].contains("todo     2026-09-06"), "{}", lines[1]);
        assert_eq!(
            lines[0].find("2026-09-06"),
            lines[1].find("2026-09-06"),
            "dates must land in the same column:\n{text}"
        );
    }

    #[test]
    fn the_type_letter_is_painted_but_still_ascii() {
        let rows = [recurring("xx-000001")];
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &colored,
            false,
            true,
            crate::table::Layout::default(),
        );
        assert!(text.contains("\x1b[1mp\x1b[0m "), "{text:?}");
    }

    #[test]
    fn any_type_tree_finds_a_recurring_descendant() {
        let nodes = vec![TreeNode {
            summary: row("xx-000001", false),
            children: vec![TreeNode {
                summary: recurring("xx-000002"),
                children: vec![],
            }],
        }];
        assert!(any_type_tree(&nodes));
    }

    #[test]
    fn a_lane_row_carries_the_lane_mark_in_the_type_column() {
        let mut lane = row("xx-000001", false);
        lane.lane = true;
        let rows = [lane, row("xx-000002", false)];
        assert!(any_type(&rows));
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            true,
            crate::table::Layout::default(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("todo  ≡  2026-09-06"), "{}", lines[0]);
        assert!(lines[1].contains("todo     2026-09-06"), "{}", lines[1]);
    }

    #[test]
    fn mixed_siblings_share_one_column_layout() {
        // The case a per-call decision inside `table` gets wrong: an unmarked sibling
        // must reserve the same width as its marked neighbour, or the date and title
        // shift between adjacent lines.
        let nodes = vec![
            TreeNode {
                summary: row("xx-000001", true),
                children: vec![],
            },
            TreeNode {
                summary: row("xx-000002", false),
                children: vec![],
            },
        ];
        assert!(any_parallel_tree(&nodes));
        let text = render_tree(
            &nodes,
            &plain(),
            true,
            false,
            crate::table::Layout::default(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains("todo     ||  2026-09-06"), "{}", lines[0]);
        assert!(lines[1].contains("todo         2026-09-06"), "{}", lines[1]);
        assert_eq!(
            lines[0].find("2026-09-06"),
            lines[1].find("2026-09-06"),
            "dates must land in the same column:\n{text}"
        );
    }

    #[test]
    fn ids_of_different_lengths_share_one_column() {
        // `--all-projects` mixes prefixes, so ids differ in length; the id column must
        // be as wide as the longest one, or every later column shifts per row.
        let out = Output::List(ListOut {
            sample: None,
            tasks: vec![row("forge-0e720e", false), row("nrp-8e8fde", false)],
            halts: vec![],
            warnings: vec![],
            date: DateColumn::Updated,
            sections: None,
        });
        let text = pretty(&out, &plain(), &crate::table::Layout::default());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[1].starts_with("nrp-8e8fde    P2"), "{}", lines[1]);
        assert_eq!(
            lines[0].find("2026-09-06"),
            lines[1].find("2026-09-06"),
            "dates must land in the same column:\n{text}"
        );
    }

    #[test]
    fn any_parallel_tree_finds_a_marked_descendant() {
        let nodes = vec![TreeNode {
            summary: row("xx-000001", false),
            children: vec![TreeNode {
                summary: row("xx-000002", true),
                children: vec![],
            }],
        }];
        assert!(any_parallel_tree(&nodes));
    }

    fn dated() -> Painter {
        let today = ::time::Date::from_calendar_date(2026, ::time::Month::September, 6).unwrap();
        let palette = crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        Painter::new(ColorMode::Always, Format::Pretty, false)
            .with_recency(crate::style::Recency::new(today, &palette))
    }

    fn scaled() -> Painter {
        let palette =
            crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff magenta=#d75fd7")
                .unwrap();
        Painter::new(ColorMode::Always, Format::Pretty, false).with_priority_scale(
            crate::style::PriorityScale::new(palette.magenta.unwrap(), &palette),
        )
    }

    #[test]
    fn the_priority_column_carries_the_priority_role() {
        let mut urgent = row("xx-000001", false);
        urgent.priority = 0;
        let rows = [urgent, row("xx-000002", false)];
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &scaled(),
            false,
            false,
            crate::table::Layout::default(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[0].contains("\x1b[1;38;2;215;95;215mP0\x1b[0m"),
            "{:?}",
            lines[0]
        );
        assert!(
            lines[1].contains("\x1b[38;2;163;88;159mP2\x1b[0m"),
            "{:?}",
            lines[1]
        );
    }

    #[test]
    fn the_date_column_carries_the_recency_role() {
        // row is updated 2026-09-06, the painter's today: full cyan.
        let rows = [row("xx-000001", false)];
        let text = render_tasks(
            &rows,
            DateColumn::Updated,
            &dated(),
            false,
            false,
            crate::table::Layout::default(),
        );
        assert!(
            text.contains("\x1b[38;2;0;215;255m2026-09-06\x1b[0m"),
            "{text:?}"
        );
    }

    #[test]
    fn a_due_column_paints_now_as_today_and_leaves_a_dash_plain() {
        let due_now = recurring("xx-000001");
        let undated = row("xx-000002", false);
        let text = render_tasks(
            &[due_now, undated],
            DateColumn::Due,
            &dated(),
            false,
            false,
            crate::table::Layout::default(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[0].contains("\x1b[38;2;0;215;255mnow\x1b[0m"),
            "{:?}",
            lines[0]
        );
        assert!(lines[1].contains("todo  -    "), "{:?}", lines[1]);
        assert!(!lines[1].contains("38;2"), "{:?}", lines[1]);
    }

    fn long_row() -> TaskSummary {
        let mut wrapped = row("xx-000001", false);
        wrapped.title = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu".into();
        wrapped
    }

    #[test]
    fn a_list_row_lays_out_its_columns_and_wraps_its_title_in_place() {
        let layout = crate::table::Layout {
            width: Some(80),
            headers: false,
        };
        let built: Vec<crate::table::Row> = [long_row()]
            .iter()
            .map(|row| {
                task_row(
                    row,
                    DateColumn::Updated,
                    &plain(),
                    Marks::default(),
                    false,
                    "",
                )
            })
            .collect();
        let text = crate::table::render(
            &task_columns(Marks::default(), false),
            &built,
            &layout,
            None,
            &plain(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() > 1, "{text}");
        let title = lines[0].find("alpha").unwrap();
        for line in &lines[1..] {
            assert_eq!(line.len() - line.trim_start().len(), title, "{text}");
        }
        assert!(
            lines
                .iter()
                .all(|line| crate::table::visible_width(line) <= 80),
            "{text}"
        );
        let mut words = vec![&lines[0][title..]];
        words.extend(lines[1..].iter().map(|line| line.trim_start()));
        assert_eq!(words.join(" "), long_row().title, "{text}");
    }

    #[test]
    fn a_tree_indents_children_inside_the_id_column() {
        let child = TreeNode {
            summary: row("xx-000002", false),
            children: vec![],
        };
        let root = TreeNode {
            summary: row("xx-000001", false),
            children: vec![child],
        };
        let mut built = Vec::new();
        let mut rails = Vec::new();
        tree_rows(
            &[root],
            &mut rails,
            None,
            false,
            &mut 0,
            &TreeRender {
                painter: &plain(),
                marks: Marks::default(),
                width: None,
                layout: TreeLayout::Ordinary,
            },
            &mut built,
        );
        let text = crate::table::render(
            &task_columns(Marks::default(), true),
            &built,
            &crate::table::Layout::default(),
            None,
            &plain(),
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("xx-000001"), "{text}");
        assert!(lines[1].starts_with("└─ xx-000002"), "{text}");
    }

    #[test]
    fn wide_characters_fit_the_terminal_columns() {
        let mut row = long_row();
        row.title = "界".repeat(40);
        let text = render_tasks(
            &[row],
            DateColumn::Updated,
            &plain(),
            false,
            false,
            layout_at(80),
        );
        for line in text.lines() {
            let columns: usize = line.chars().map(|c| if c == '界' { 2 } else { 1 }).sum();
            assert!(columns <= 80, "{columns} columns: {line:?}");
        }
    }

    #[test]
    fn a_spaces_only_title_keeps_the_row_without_trailing_whitespace() {
        let mut row = long_row();
        row.title = " ".repeat(40);
        let text = render_tasks(
            &[row],
            DateColumn::Updated,
            &plain(),
            false,
            false,
            layout_at(80),
        );
        assert_eq!(text.lines().count(), 1, "{text:?}");
        assert!(text.starts_with("xx-000001"), "{text:?}");
        assert_eq!(text.trim_end(), text.lines().next().unwrap(), "{text:?}");
    }

    #[test]
    fn a_row_that_fits_the_width_stays_one_line_and_byte_identical() {
        let rows = [row("xx-000001", false)];
        let wrapped = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            false,
            layout_at(80),
        );
        let unwrapped = render_tasks(
            &rows,
            DateColumn::Updated,
            &plain(),
            false,
            false,
            crate::table::Layout::default(),
        );
        assert_eq!(wrapped.lines().count(), 1, "{wrapped:?}");
        assert_eq!(wrapped, unwrapped);
    }

    #[test]
    fn a_row_below_the_title_floor_stays_unwrapped() {
        // Fixed cells and gaps take 42 columns, so at width 60 only 18 remain
        // for the title: below the floor, the row overflows unwrapped.
        let text = render_tasks(
            &[long_row()],
            DateColumn::Updated,
            &plain(),
            false,
            false,
            layout_at(60),
        );
        assert_eq!(text.lines().count(), 1, "{text:?}");
    }

    #[test]
    fn a_due_cadence_is_painted_once_when_wrapped() {
        let mut due = recurring("xx-000001");
        due.title = long_row().title;
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);
        let text = render_tasks(
            &[due],
            DateColumn::Due,
            &colored,
            false,
            true,
            layout_at(80),
        );
        assert!(text.contains("\x1b[1m"), "{text:?}");
        assert!(!text.contains("\x1b[1m\x1b[1m"), "{text:?}");
    }

    #[test]
    fn a_quiet_park_marker_wraps_with_the_row_and_is_painted_once() {
        let mut quiet = long_row();
        quiet.park = Some(ParkInfo {
            at: "2026-09-06".into(),
            next_step: "rerun the preflight".into(),
            waiting_on: crate::claims::WaitingOn::User,
            reason: Some(crate::claims::Reason::Quiet),
            conditions: Some(crate::conditions::RunConditions {
                host_load: crate::conditions::HostLoad::Idle,
                ..Default::default()
            }),
            pins: Vec::new(),
            validity: None,
            minutes: Some(40),
            decision_id: None,
            awaited_decision: None,
            session: "s".into(),
            owner: "o".into(),
            host: "h".into(),
            worktree: "w".into(),
        });
        let marker = "waits on user, quiet; idle, 40 min";
        let render = |painter: &Painter, layout| {
            render_tasks(
                std::slice::from_ref(&quiet),
                DateColumn::Updated,
                painter,
                false,
                false,
                layout,
            )
        };
        assert!(render(&plain(), crate::table::Layout::default()).contains(marker));
        let wrapped = render(&plain(), layout_at(80));
        assert!(wrapped.lines().count() > 1, "{wrapped:?}");
        let joined: Vec<&str> = wrapped.lines().map(str::trim).collect();
        assert!(joined.join(" ").contains(marker), "{wrapped:?}");
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);
        let text = render(&colored, layout_at(80));
        assert!(text.contains("\x1b[1m"), "{text:?}");
        assert!(!text.contains("\x1b[1m\x1b[1m"), "{text:?}");
    }

    #[test]
    fn a_tree_node_wraps_under_its_own_indentation() {
        let mut child = long_row();
        child.id = "xx-000002".into();
        let nodes = vec![TreeNode {
            summary: long_row(),
            children: vec![TreeNode {
                summary: child,
                children: vec![],
            }],
        }];
        let text = render_tree(&nodes, &plain(), false, false, layout_at(80));
        let lines: Vec<&str> = text.lines().collect();
        let child_line = lines
            .iter()
            .position(|line| line.starts_with("└─ xx-000002"))
            .expect("child row: {text:?}");
        let title_byte = lines[child_line].find("alpha").expect("child title");
        let title_start = crate::table::visible_width(&lines[child_line][..title_byte]);
        let continuation = lines[child_line + 1];
        assert!(continuation[..title_start].trim().is_empty(), "{text:?}");
        assert_eq!(
            continuation.len() - continuation.trim_start().len(),
            title_start,
            "{text:?}"
        );
    }

    fn parked_with(next_step: &str, reason: Option<crate::claims::Reason>) -> ParkedRow {
        let mut parked = ParkedRow::resolved(long_row(), crate::model::Phase::Implementing);
        let quiet = reason == Some(crate::claims::Reason::Quiet);
        parked.park = Some(ParkInfo {
            at: "2026-09-06".into(),
            next_step: next_step.into(),
            waiting_on: crate::claims::WaitingOn::User,
            reason,
            conditions: quiet.then(|| crate::conditions::RunConditions {
                host_load: crate::conditions::HostLoad::Idle,
                display: crate::conditions::DisplayMode::Tty,
                ..Default::default()
            }),
            pins: Vec::new(),
            validity: None,
            minutes: quiet.then_some(39),
            decision_id: None,
            awaited_decision: None,
            session: "s".into(),
            owner: "o".into(),
            host: "h".into(),
            worktree: "/a/long/checkout/path/that/runs/well/past/the/width/.worktrees/x".into(),
        });
        parked
    }

    const LONG_STEP: &str = "Agent: run the prepared smoke pilot and the full matrix, write and \
        attach the evidence, then hand the contact sheet to the owner for a judgement";

    #[test]
    fn a_parked_row_wraps_its_title() {
        let layout = crate::table::Layout {
            width: Some(100),
            headers: false,
        };
        let text = parked_table(
            &[parked_with("next step", None)],
            &plain(),
            &layout,
            None,
            false,
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() > 1, "{text}");
        let title_start = lines[0].find("alpha").unwrap();
        assert_eq!(
            lines[1].len() - lines[1].trim_start().len(),
            title_start,
            "{text}"
        );
    }

    #[test]
    fn a_parked_tables_wait_column_fits_its_longest_stop() {
        let rows = [
            parked_with("a", Some(crate::claims::Reason::Quiet)),
            parked_with("b", Some(crate::claims::Reason::Review)),
        ];
        let text = parked_table(
            &rows,
            &plain(),
            &crate::table::Layout::default(),
            None,
            false,
        );
        let dates: Vec<usize> = text
            .lines()
            .map(|line| line.find("2026-09-06").unwrap())
            .collect();
        assert_eq!(dates.len(), 2, "{text}");
        assert_eq!(dates[0], dates[1], "{text}");
        assert!(text.contains("39 min  2026-09-06"), "{text}");
    }

    #[test]
    fn a_parked_rows_next_step_wraps_beside_its_title() {
        let layout = crate::table::Layout {
            width: Some(160),
            headers: false,
        };
        let text = parked_table(
            &[parked_with(LONG_STEP, None)],
            &plain(),
            &layout,
            None,
            false,
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[0].contains("alpha") && lines[0].contains("Agent:"),
            "{text}"
        );
        assert!(
            lines.len() > 1 && !lines.iter().any(|l| l.contains("next:")),
            "{text}"
        );
        assert!(
            lines.iter().all(|l| crate::table::visible_width(l) <= 160),
            "{text}"
        );
    }

    #[test]
    fn a_narrow_parked_table_moves_next_under_the_row() {
        let layout = crate::table::Layout {
            width: Some(100),
            headers: false,
        };
        let text = parked_table(
            &[parked_with(LONG_STEP, None)],
            &plain(),
            &layout,
            None,
            false,
        );
        assert!(text.contains("        next:   Agent:"), "{text}");
    }

    #[test]
    fn an_unresolved_park_renders_placeholders() {
        let mut row = parked_with("x", None);
        row.status = None;
        row.phase = None;
        let text = parked_table(
            &[row],
            &plain(),
            &crate::table::Layout::default(),
            None,
            false,
        );
        assert!(text.starts_with("xx-000001  ?  -  user"), "{text}");
    }

    #[test]
    fn quiet_keeps_its_checkout_whole_under_the_row() {
        let layout = crate::table::Layout {
            width: Some(100),
            headers: false,
        };
        let row = parked_with(LONG_STEP, Some(crate::claims::Reason::Quiet));
        let worktree = row.park.as_ref().unwrap().worktree.clone();
        let text = quiet_table(&[row], &plain(), &layout);
        assert!(
            text.contains(&format!("        in:     {worktree}\n")),
            "{text}"
        );
    }

    fn pin_check(
        status: crate::pin::ValidityStatus,
        reason: crate::pin::PinInvalidReason,
        observed: Option<&str>,
        changed: &[&str],
    ) -> crate::pin::ValidityCheck {
        crate::pin::ValidityCheck::Pin {
            status,
            project: None,
            ref_name: "main".into(),
            commit: "5b5be749".repeat(5),
            paths: vec!["src/a.rs".into()],
            observed_commit: observed.map(|commit| commit.repeat(5)),
            reason: Some(reason),
            changed_paths: changed.iter().map(ToString::to_string).collect(),
            changed_paths_truncated: false,
        }
    }

    #[test]
    fn quiet_table_renders_requires_badges_stale_marker_and_pin_detail() {
        use crate::pin::{ParkValidity, PinInvalidReason, ValidityStatus};
        let layout = crate::table::Layout {
            width: Some(200),
            headers: true,
        };
        let mut stale = parked_with("rerun", Some(crate::claims::Reason::Quiet));
        stale.id = "xx-000002".into();
        let park = stale.park.as_mut().unwrap();
        park.conditions = Some(crate::conditions::RunConditions {
            host_load: crate::conditions::HostLoad::Idle,
            presence: crate::conditions::Presence::UserPresent,
            display: crate::conditions::DisplayMode::Tty,
            ..Default::default()
        });
        park.validity = ParkValidity::of(vec![pin_check(
            ValidityStatus::Invalidated,
            PinInvalidReason::PathsChanged,
            Some("9aa1c2d3"),
            &["src/a.rs"],
        )]);
        let mut unknown = parked_with("rerun", Some(crate::claims::Reason::Quiet));
        unknown.id = "xx-000003".into();
        unknown.park.as_mut().unwrap().validity = ParkValidity::of(vec![pin_check(
            ValidityStatus::Unknown,
            PinInvalidReason::OtherHost,
            None,
            &[],
        )]);
        let mut valid = parked_with("rerun", Some(crate::claims::Reason::Quiet));
        valid.id = "xx-000004".into();
        valid.park.as_mut().unwrap().conditions = None;
        valid.park.as_mut().unwrap().validity = ParkValidity::of(vec![pin_check(
            ValidityStatus::Valid,
            PinInvalidReason::RefMoved,
            None,
            &[],
        )]);
        let text = quiet_table(&[stale, unknown, valid], &plain(), &layout);
        let line = |id: &str| {
            text.lines()
                .find(|line| line.starts_with(id))
                .unwrap_or_else(|| panic!("{id}: {text}"))
                .to_string()
        };
        assert!(text.lines().next().unwrap().contains("requires"), "{text}");
        assert!(!text.contains("needs"), "{text}");
        assert!(
            line("xx-000002").contains("idle, tty, user-present"),
            "{text}"
        );
        assert!(line("xx-000002").contains("[STALE]"), "{text}");
        assert!(line("xx-000003").contains("[?]"), "{text}");
        let valid_line = line("xx-000004");
        assert!(
            !valid_line.contains('[') && valid_line.contains(" -  "),
            "{text}"
        );
        assert!(
            text.contains("pin:    main @ 5b5be749 -> 9aa1c2d3 (paths_changed: src/a.rs)"),
            "{text}"
        );
        assert!(
            text.contains("pin:    main @ 5b5be749 (other_host)"),
            "{text}"
        );
        assert_eq!(
            text.matches("pin:").count(),
            2,
            "valid pins print no detail: {text}"
        );
    }

    fn empty_prime() -> crate::output::PrimeOut {
        crate::output::PrimeOut {
            summary: None,
            prefix: Some("xx".into()),
            group: None,
            projects: vec!["xx".into()],
            project_colors: Default::default(),
            counts: Counts::default(),
            periodic: crate::output::PeriodicSummary::default(),
            deferred: crate::output::DeferredSummary::default(),
            recent: vec![],
            closed: false,
            ready: vec![],
            parked: vec![],
            doing: vec![],
            lanes: vec![],
            roadmap: vec![],
            closeout: vec![],
            halts: vec![],
            warnings: vec![],
        }
    }

    #[test]
    fn progress_render_columns_are_view_specific() {
        let headed = crate::table::Layout {
            width: Some(160),
            headers: true,
        };
        let mut leaf = row("xx-000001", true);
        leaf.lane = true;

        // Output::List keeps existing columns without `work`.
        let list_out = Output::List(ListOut {
            sample: None,
            tasks: vec![leaf.clone()],
            halts: vec![],
            warnings: vec![],
            date: DateColumn::Updated,
            sections: None,
        });
        let list_text = pretty(&list_out, &plain(), &headed);
        let list_hdr: Vec<&str> = list_text
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(
            list_hdr,
            [
                "id", "P", "size", "cx", "process", "status", "||", "type", "date", "title"
            ]
        );

        // Output::Tree is byte-empty on empty nodes and puts the type mark before the ID.
        assert_eq!(
            pretty(
                &Output::Tree(crate::output::TreeOut {
                    layout: TreeLayout::Ordinary,
                    nodes: vec![],
                    warnings: vec![],
                }),
                &plain(),
                &headed
            ),
            ""
        );
        let tree_out = Output::Tree(crate::output::TreeOut {
            layout: TreeLayout::Ordinary,
            nodes: vec![TreeNode {
                summary: leaf.clone(),
                children: vec![],
            }],
            warnings: vec![],
        });
        let tree_text = pretty(&tree_out, &plain(), &headed);
        assert!(tree_text.starts_with("   id"), "{tree_text}");
        // A lane row is headed: its title line comes first, then the row with its mark.
        assert_eq!(
            tree_text.lines().nth(1),
            Some("   title xx-000001"),
            "{tree_text}"
        );
        assert!(
            tree_text.lines().nth(2).unwrap().starts_with("≡  "),
            "{tree_text}"
        );
        let tree_hdr: Vec<&str> = tree_text
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(
            tree_hdr,
            [
                "id", "P", "size", "cx", "process", "status", "work", "||", "date", "title"
            ]
        );

        // Prime lanes has 4 columns (`id, P, work, state`); Output::Lanes 3. The lane title
        // is on each row's heading line.
        let mut prime_lane = leaf.clone();
        prime_lane.goal_work = Some(crate::output::GoalWork {
            pieces: crate::goals::Pieces {
                done: 1,
                total: 2,
                ideas: 0,
            },
            unresolved_pieces: 0,
        });
        let lane_row = crate::lanes::LaneRow {
            lane: prime_lane,
            guidance: None,
            state: crate::lanes::LaneState::Empty,
            pick: None,
            steps: 0,
            active: vec![],
            held: vec![],
            causes: crate::lanes::Causes::default(),
        };
        let mut p = empty_prime();
        p.lanes = vec![lane_row.clone()];
        let prime_text = pretty(&Output::Prime(Box::new(p)), &plain(), &headed);
        let lanes_idx = prime_text
            .lines()
            .position(|line| line == "lanes:")
            .expect("lanes heading");
        let prime_lane_hdr: Vec<&str> = prime_text
            .lines()
            .nth(lanes_idx + 1)
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(prime_lane_hdr, ["id", "P", "work", "state"]);

        let mut standalone_lane = lane_row;
        standalone_lane.lane.goal_work = None;
        let lanes_text = pretty(
            &Output::Lanes(crate::output::LanesOut {
                lanes: vec![standalone_lane],
                warnings: vec![],
            }),
            &plain(),
            &headed,
        );
        let lanes_hdr: Vec<&str> = lanes_text
            .lines()
            .next()
            .unwrap()
            .split_whitespace()
            .collect();
        assert_eq!(lanes_hdr, ["id", "P", "state"]);
    }

    #[test]
    fn progress_render_goal_cells() {
        use crate::goals::Pieces;
        use crate::output::GoalWork;

        let empty = GoalWork {
            pieces: Pieces::default(),
            unresolved_pieces: 1,
        };
        assert_eq!(present::goal_work(&empty).text, "- ?1");
        let ideas = GoalWork {
            pieces: Pieces {
                ideas: 3,
                ..Pieces::default()
            },
            unresolved_pieces: 1,
        };
        assert_eq!(present::goal_work(&ideas).text, "- +3 ?1");
        assert_eq!(
            present::goal_work(&GoalWork {
                pieces: Pieces::default(),
                unresolved_pieces: 0
            })
            .text,
            "-"
        );
        assert_eq!(
            present::goal_work(&GoalWork {
                pieces: Pieces {
                    done: 0,
                    total: 0,
                    ideas: 3
                },
                unresolved_pieces: 0
            })
            .text,
            "- +3"
        );
        assert_eq!(
            present::goal_work(&GoalWork {
                pieces: Pieces {
                    done: 4,
                    total: 7,
                    ideas: 0
                },
                unresolved_pieces: 0
            })
            .text,
            "4/7"
        );
        assert_eq!(
            present::goal_work(&GoalWork {
                pieces: Pieces {
                    done: 4,
                    total: 7,
                    ideas: 3
                },
                unresolved_pieces: 1
            })
            .text,
            "4/7 +3 ?1"
        );

        // Bold goal IDs on Prime lane vs non-bold Output::Lanes, and non-bold pick/active refs.
        let color = crate::palette::Rgb::parse_hex("#123456").unwrap();
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false);

        for assigned in [None, Some(color)] {
            let mut lane_sum = row("xx-000010", false);
            lane_sum.lane = true;
            lane_sum.project_color = assigned;
            lane_sum.goal_work = Some(GoalWork {
                pieces: Pieces {
                    done: 2,
                    total: 5,
                    ideas: 0,
                },
                unresolved_pieces: 0,
            });
            let mut pick_sum = row("xx-000011", false);
            pick_sum.project_color = assigned;
            let mut active_sum = row("xx-000012", false);
            active_sum.project_color = assigned;

            let lr = crate::lanes::LaneRow {
                lane: lane_sum,
                guidance: None,
                state: crate::lanes::LaneState::Ready,
                pick: Some(pick_sum),
                steps: 1,
                active: vec![active_sum],
                held: vec![],
                causes: crate::lanes::Causes::default(),
            };
            let mut p = empty_prime();
            p.lanes = vec![lr.clone()];
            let prime_rendered = pretty(
                &Output::Prime(Box::new(p)),
                &colored,
                &crate::table::Layout::default(),
            );
            let expected_goal_id = match assigned {
                Some(_) => "\x1b[1;38;2;84;108;135mxx-000010\x1b[0m",
                None => "\x1b[1mxx-000010\x1b[0m",
            };
            let expected_plain_id = match assigned {
                Some(_) => "\x1b[38;2;84;108;135mxx-000011\x1b[0m",
                None => "\x1b[2mxx-000011\x1b[0m",
            };
            assert!(
                prime_rendered.contains(expected_goal_id),
                "{prime_rendered:?}"
            );
            assert!(
                prime_rendered.contains(expected_plain_id),
                "{prime_rendered:?}"
            );

            let mut lanes_lr = lr;
            lanes_lr.lane.goal_work = None;
            let lanes_rendered = pretty(
                &Output::Lanes(crate::output::LanesOut {
                    lanes: vec![lanes_lr],
                    warnings: vec![],
                }),
                &colored,
                &crate::table::Layout::default(),
            );
            let expected_lanes_id = match assigned {
                Some(_) => "\x1b[38;2;84;108;135mxx-000010\x1b[0m",
                None => "\x1b[2mxx-000010\x1b[0m",
            };
            let expected_active_id = match assigned {
                Some(_) => "\x1b[38;2;84;108;135mxx-000012\x1b[0m",
                None => "\x1b[2mxx-000012\x1b[0m",
            };
            assert!(
                lanes_rendered.contains(expected_lanes_id),
                "{lanes_rendered:?}"
            );
            assert!(
                lanes_rendered.contains(expected_active_id),
                "{lanes_rendered:?}"
            );
        }
    }

    #[test]
    fn progress_render_shared_section_alignment() {
        use crate::goals::Pieces;
        use crate::output::GoalWork;

        let mut close_goal = row("xx-000001", false);
        close_goal.goal_work = Some(GoalWork {
            pieces: Pieces {
                done: 2,
                total: 2,
                ideas: 0,
            },
            unresolved_pieces: 0,
        });

        let mut road_root = row("xx-000002", true);
        road_root.goal_work = Some(GoalWork {
            pieces: Pieces {
                done: 12,
                total: 34,
                ideas: 5,
            },
            unresolved_pieces: 2,
        });
        let mut mid_a = row("xx-000003", false);
        mid_a.goal_work = Some(GoalWork {
            pieces: Pieces {
                done: 1,
                total: 3,
                ideas: 0,
            },
            unresolved_pieces: 0,
        });
        let deep_leaf = row("xx-000004", false);
        let mid_b = row("xx-000005", false);

        let ready_leaf = row("xx-000006", false);
        let mut doing_goal = row("xx-000007", false);
        doing_goal.status = Status::Doing;
        doing_goal.goal_work = Some(GoalWork {
            pieces: Pieces {
                done: 1,
                total: 4,
                ideas: 0,
            },
            unresolved_pieces: 0,
        });

        let mut p = empty_prime();
        p.closeout = vec![close_goal];
        p.roadmap = vec![TreeNode {
            summary: road_root,
            children: vec![
                TreeNode {
                    summary: mid_a,
                    children: vec![TreeNode {
                        summary: deep_leaf,
                        children: vec![],
                    }],
                },
                TreeNode {
                    summary: mid_b,
                    children: vec![],
                },
            ],
        }];
        p.ready = vec![ready_leaf];
        p.doing = vec![doing_goal];

        let rendered = pretty(
            &Output::Prime(Box::new(p)),
            &plain(),
            &crate::table::Layout::default(),
        );

        let row_lines: Vec<&str> = rendered
            .lines()
            .filter(|l| l.contains("2026-09-06"))
            .collect();
        assert_eq!(row_lines.len(), 7, "{rendered}");
        let col_of = |line: &str, needle: &str| -> usize {
            let byte = line
                .find(needle)
                .unwrap_or_else(|| panic!("missing {needle} in {line:?}"));
            crate::table::visible_width(&line[..byte])
        };
        let date_col = col_of(row_lines[0], "2026-09-06");
        let title_col = col_of(row_lines[0], "title ");
        for line in &row_lines {
            assert_eq!(col_of(line, "2026-09-06"), date_col, "{rendered}");
            assert_eq!(col_of(line, "title "), title_col, "{rendered}");
        }
        // Left-aligned work column: `2/2`, `12/34 +5 ?2`, `1/3`, and `1/4` start at the same column!
        let w_close = col_of(row_lines[0], "2/2");
        let w_road = col_of(row_lines[1], "12/34 +5 ?2");
        let w_mid = col_of(row_lines[2], "1/3");
        let w_doing = col_of(row_lines[6], "1/4");
        assert_eq!(w_close, w_road, "{rendered}");
        assert_eq!(w_road, w_mid, "{rendered}");
        assert_eq!(w_mid, w_doing, "{rendered}");

        // Tree guide connectors across roots, non-last branch, nested rail, and last branch:
        assert!(row_lines[1].starts_with("xx-000002"), "{}", row_lines[1]);
        assert!(row_lines[2].starts_with("├─ xx-000003"), "{}", row_lines[2]);
        assert!(
            row_lines[3].starts_with("│  └─ xx-000004"),
            "{}",
            row_lines[3]
        );
        assert!(row_lines[4].starts_with("└─ xx-000005"), "{}", row_lines[4]);

        // Depth-3 row keeps depth-1 and depth-2 shades on its first two guide segments!
        let palette = crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let scale = crate::style::TreeScale::new(&palette);
        let proj = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false).with_tree_scale(scale);
        let colored_node = |id: &str, is_goal: bool, children: Vec<TreeNode>| {
            let mut r = row(id, false);
            r.project_color = Some(proj);
            if is_goal {
                r.goal_work = Some(GoalWork {
                    pieces: Pieces {
                        done: 0,
                        total: 1,
                        ideas: 0,
                    },
                    unresolved_pieces: 0,
                });
            }
            TreeNode {
                summary: r,
                children,
            }
        };
        let d3_tree = Output::Tree(crate::output::TreeOut {
            layout: TreeLayout::Ordinary,
            nodes: vec![colored_node(
                "xx-000010",
                true,
                vec![
                    colored_node(
                        "xx-000011",
                        true,
                        vec![
                            colored_node(
                                "xx-000012",
                                true,
                                vec![colored_node("xx-000013", false, vec![])],
                            ),
                            colored_node("xx-000014", false, vec![]),
                        ],
                    ),
                    colored_node("xx-000015", false, vec![]),
                ],
            )],
            warnings: vec![],
        });
        let d3_rendered = pretty(&d3_tree, &painter, &crate::table::Layout::default());
        let d3_line = d3_rendered
            .lines()
            .find(|l| l.contains("xx-000013"))
            .unwrap();
        let c1 = scale.color(Some(proj), 1);
        let c2 = scale.color(Some(proj), 2);
        let c3 = scale.color(Some(proj), 3);
        let expected_prefix = format!(
            "\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m└─ \x1b[0m",
            c1.r, c1.g, c1.b, c2.r, c2.g, c2.b, c3.r, c3.g, c3.b
        );
        assert!(d3_line.starts_with(&expected_prefix), "{d3_line:?}");
    }

    // ---- headings (titles-and-headings spec, Display) ----

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Lane,
        Goal,
        Leaf,
    }

    fn hnode(
        id: &str,
        title: &str,
        kind: Kind,
        parent: Option<&str>,
        in_lane: Option<&str>,
        color: Option<crate::palette::Rgb>,
        children: Vec<TreeNode>,
    ) -> TreeNode {
        let mut r = row(id, false);
        r.title = title.into();
        r.lane = kind == Kind::Lane;
        r.goal = kind != Kind::Leaf;
        r.parent = parent.map(Into::into);
        r.in_lane = in_lane.map(|id| crate::model::TaskId::parse(id).unwrap());
        r.project_color = color;
        TreeNode {
            summary: r,
            children,
        }
    }

    /// L (lane) > G1 > {S (subgoal) > A, B}, G2 > C; R (root goal, no lane) > D.
    fn headed_forest(color: Option<crate::palette::Rgb>) -> Vec<TreeNode> {
        let l = Some("xx-00000a");
        vec![
            hnode(
                "xx-00000a",
                "Vocabulary and presentation",
                Kind::Lane,
                None,
                l,
                color,
                vec![
                    hnode(
                        "xx-00000b",
                        "Tag semantics",
                        Kind::Goal,
                        l,
                        l,
                        color,
                        vec![
                            hnode(
                                "xx-00000c",
                                "Sub goal",
                                Kind::Goal,
                                Some("xx-00000b"),
                                l,
                                color,
                                vec![hnode(
                                    "xx-00000d",
                                    "Leaf A",
                                    Kind::Leaf,
                                    Some("xx-00000c"),
                                    l,
                                    color,
                                    vec![],
                                )],
                            ),
                            hnode(
                                "xx-00000e",
                                "Leaf B",
                                Kind::Leaf,
                                Some("xx-00000b"),
                                l,
                                color,
                                vec![],
                            ),
                        ],
                    ),
                    hnode(
                        "xx-00000f",
                        "Agent-friendly JSON",
                        Kind::Goal,
                        l,
                        l,
                        color,
                        vec![hnode(
                            "xx-000010",
                            "Leaf C",
                            Kind::Leaf,
                            Some("xx-00000f"),
                            l,
                            color,
                            vec![],
                        )],
                    ),
                ],
            ),
            hnode(
                "xx-000011",
                "Root goal",
                Kind::Goal,
                None,
                None,
                color,
                vec![hnode(
                    "xx-000012",
                    "Leaf D",
                    Kind::Leaf,
                    Some("xx-000011"),
                    None,
                    color,
                    vec![],
                )],
            ),
        ]
    }

    fn tree_text(nodes: Vec<TreeNode>, painter: &Painter, width: Option<usize>) -> String {
        pretty(
            &Output::Tree(crate::output::TreeOut {
                layout: TreeLayout::Ordinary,
                nodes,
                warnings: vec![],
            }),
            painter,
            &crate::table::Layout {
                width,
                headers: false,
            },
        )
    }

    fn line_with<'a>(text: &'a str, needle: &str) -> (usize, &'a str) {
        text.lines()
            .enumerate()
            .find(|(_, line)| line.contains(needle))
            .unwrap_or_else(|| panic!("no line with {needle}:\n{text}"))
    }

    fn sized() -> Painter {
        Painter::new(ColorMode::Always, Format::Pretty, false).with_text_sizing(true)
    }

    #[test]
    fn tree_detail_path_keeps_leaf_rows_separate() {
        let forest = || {
            let mut forest = headed_forest(None);
            forest[0].children[0].summary.title =
                "A goal title long enough to wrap at sixty columns of terminal width".into();
            forest[0].children[0].children[1].summary.title =
                "A leaf title that is long enough to wrap onto a continuation line".into();
            forest
        };
        for width in [Some(60), Some(120), None] {
            let text = tree_text(forest(), &plain(), width);
            for id in ["xx-00000d", "xx-00000e", "xx-000010", "xx-000012"] {
                assert_eq!(
                    text.lines().filter(|line| line.contains(id)).count(),
                    1,
                    "{id} at {width:?}:\n{text}"
                );
            }
        }
    }

    #[test]
    fn tree_keeps_rails_and_long_titles_within_terminal_width() {
        let title = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";
        for width in [40, 60, 80, 100] {
            let mut forest = headed_forest(None);
            forest[0].children[0].children[1].summary.title = title.into();
            let text = tree_text(forest, &plain(), Some(width));
            assert!(
                text.lines()
                    .all(|line| crate::table::visible_width(line) <= width),
                "at {width} columns:\n{text}"
            );
            let (_, last_word) = line_with(&text, "lambda");
            assert!(last_word.trim_start().starts_with('│'), "{text}");
        }
    }

    #[test]
    fn tree_emits_indivisible_ids_even_in_a_narrower_terminal() {
        let id = "tasks-000001";
        for width in [10, 12] {
            let node = hnode(id, "A short title", Kind::Lane, None, None, None, vec![]);
            let text = tree_text(vec![node], &plain(), Some(width));
            assert!(text.lines().any(|line| line == id), "{width}: {text:?}");
            assert!(text.contains('≡'), "{width}: {text:?}");
            assert!(
                text.lines()
                    .filter(|line| *line != id)
                    .all(|line| crate::table::visible_width(line) <= width),
                "{width}: {text:?}"
            );
        }
    }

    #[test]
    fn tree_heads_lane_and_top_level_goals_only() {
        let text = tree_text(headed_forest(None), &plain(), Some(120));
        for (id, title) in [
            ("xx-00000a", "Vocabulary and presentation"),
            ("xx-00000b", "Tag semantics"),
            ("xx-00000f", "Agent-friendly JSON"),
            ("xx-000011", "Root goal"),
        ] {
            let (heading, heading_line) = line_with(&text, title);
            let (row, row_line) = line_with(&text, id);
            assert_eq!(row, heading + 1, "{id}:\n{text}");
            assert!(!heading_line.contains(id), "{heading_line}");
            assert!(!row_line.contains(title), "{row_line}");
        }
        for (id, title) in [("xx-00000c", "Sub goal"), ("xx-00000d", "Leaf A")] {
            let (_, row_line) = line_with(&text, id);
            assert!(row_line.contains(title), "{id}: {row_line}");
        }
        assert_eq!(text.lines().count(), 4 + 9, "{text}");
    }

    #[test]
    fn headed_row_omits_only_title_text() {
        let forest = || {
            let mut forest = headed_forest(None);
            let goal = &mut forest[0].children[0].summary;
            goal.tags = vec!["ux".into()];
            goal.owner = Some("keith".into());
            forest
        };
        let text = tree_text(forest(), &plain(), Some(120));
        let (_, row_line) = line_with(&text, "xx-00000b");
        assert!(
            row_line.contains("[ux]") && row_line.contains("@keith"),
            "{row_line}"
        );
        assert!(!row_line.contains("Tag semantics"), "{row_line}");
        let narrow = tree_text(forest(), &plain(), Some(40));
        assert!(
            !narrow.lines().any(|line| line.trim() == "title:"),
            "{narrow}"
        );
    }

    #[test]
    fn scaled_heading_reserves_two_rows_with_rail() {
        let mut forest = headed_forest(None);
        forest[0].summary.title = "Research planning".into();
        let text = tree_text(forest, &sized(), Some(120));
        let heading = text
            .find("\x1b]66;s=2:n=5:d=8:w=6:v=2;semantics\x07")
            .expect("goal heading is scaled");
        let start = text[..heading]
            .rfind("\n\n\x1b[2A")
            .expect("two rows reserved");
        let after: Vec<&str> = text[heading..].splitn(3, '\n').collect();
        assert!(after[1].contains('│'), "rail line: {:?}", after[1]);
        assert!(after[2].contains("xx-00000b"), "row: {:?}", after[2]);
        assert!(!text[start..heading].contains("xx-"), "{text:?}");
        assert!(
            text.contains("\x1b]66;s=2:n=3:d=4:w=6:v=2;Research\x07"),
            "{text:?}"
        );
        let plain_text = tree_text(headed_forest(None), &plain(), Some(120));
        assert!(!plain_text.contains("\x1b]") && !plain_text.contains("\x1b[2A"));
    }

    #[test]
    fn branch_connector_on_heading_not_row() {
        let text = tree_text(headed_forest(None), &plain(), Some(120));
        let (_, first_heading) = line_with(&text, "Tag semantics");
        let (_, first_row) = line_with(&text, "xx-00000b");
        assert!(
            first_heading.contains("├─ Tag semantics"),
            "{first_heading}"
        );
        assert!(first_row.contains("│  xx-00000b"), "{first_row}");
        assert!(!first_row.contains('├'), "{first_row}");
        let (_, last_heading) = line_with(&text, "Agent-friendly JSON");
        let (_, last_row) = line_with(&text, "xx-00000f");
        assert!(
            last_heading.contains("└─ Agent-friendly JSON"),
            "{last_heading}"
        );
        assert!(last_row.contains("   xx-00000f"), "{last_row}");
        assert!(!last_row.contains('└'), "{last_row}");
    }

    #[test]
    fn heading_clips_to_scaled_width() {
        let mut forest = headed_forest(None);
        forest[0].children[0].summary.title = "long title ".repeat(12);
        let text = tree_text(forest, &sized(), Some(80));
        let heading = text
            .lines()
            .find(|line| line.contains("\x1b]66;s=2:n=5"))
            .unwrap();
        assert!(crate::table::visible_width(heading) <= 80, "{heading:?}");
        assert!(heading.contains('…'), "{heading:?}");
        let mut unscaled = headed_forest(None);
        unscaled[0].children[0].summary.title = "y".repeat(200);
        let text = tree_text(unscaled, &plain(), Some(80));
        let (_, heading) = line_with(&text, "yyyy");
        assert!(crate::table::visible_width(heading) <= 80, "{heading}");
        assert!(heading.ends_with('…'), "{heading}");
    }

    #[test]
    fn rails_use_ancestor_colours() {
        let palette = crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let scale = crate::style::TreeScale::new(&palette);
        let proj = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false).with_tree_scale(scale);
        let text = tree_text(headed_forest(Some(proj)), &painter, None);
        let (_, leaf) = line_with(&text, "xx-00000e");
        let hue = crate::style::goal_hue(proj, 0).unwrap();
        let lane_rail = scale.color(Some(proj), 1);
        let goal_rail = scale.color(Some(hue), 2);
        let expected = format!(
            "\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m└─ \x1b[0m",
            lane_rail.r, lane_rail.g, lane_rail.b, goal_rail.r, goal_rail.g, goal_rail.b
        );
        assert!(leaf.contains(&expected), "{leaf:?}");
        let (_, heading) = line_with(&text, "Tag semantics");
        assert!(
            heading.contains(&format!(
                "\x1b[1;38;2;{};{};{}mTag semantics",
                hue.r, hue.g, hue.b
            )),
            "{heading:?}"
        );
        let (_, lane) = line_with(&text, "Vocabulary");
        assert!(
            lane.contains(&format!(
                "\x1b[1;38;2;{};{};{}mVocabulary",
                proj.r, proj.g, proj.b
            )),
            "{lane:?}"
        );
    }

    /// Top-level goals alternate hues among the headed goals sharing one parent (a lane, or
    /// the roots), in display order; the lane keeps the project colour.
    #[test]
    fn sibling_goal_headings_alternate_hues() {
        let proj = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false);
        let text = tree_text(headed_forest(Some(proj)), &painter, None);
        let bold = |color: crate::palette::Rgb, title: &str| {
            format!("\x1b[1;38;2;{};{};{}m{title}", color.r, color.g, color.b)
        };
        let first = crate::style::goal_hue(proj, 0).unwrap();
        let second = crate::style::goal_hue(proj, 1).unwrap();
        assert_ne!(first, second);
        for (title, hue) in [
            ("Tag semantics", first),
            ("Agent-friendly", second),
            ("Root goal", first),
        ] {
            let (_, heading) = line_with(&text, title);
            assert!(heading.contains(&bold(hue, title)), "{title}: {heading:?}");
        }
    }

    /// Root goals are siblings too: each root is rendered on its own, but the turn counts
    /// across all of them in display order.
    #[test]
    fn root_goal_headings_alternate_hues() {
        let proj = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false);
        let mut forest = headed_forest(Some(proj));
        let leaf = hnode(
            "xx-000014",
            "Leaf E",
            Kind::Leaf,
            Some("xx-000013"),
            None,
            Some(proj),
            vec![],
        );
        forest.push(hnode(
            "xx-000013",
            "Second root",
            Kind::Goal,
            None,
            None,
            Some(proj),
            vec![leaf],
        ));
        let text = tree_text(forest, &painter, None);
        for (title, ordinal) in [("Root goal", 0), ("Second root", 1)] {
            let hue = crate::style::goal_hue(proj, ordinal).unwrap();
            let (_, heading) = line_with(&text, title);
            assert!(
                heading.contains(&format!(
                    "\x1b[1;38;2;{};{};{}m{title}",
                    hue.r, hue.g, hue.b
                )),
                "{title}: {heading:?}"
            );
        }
    }

    #[test]
    fn uncoloured_project_heading_is_plain_bold() {
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false);
        for color in [None, crate::palette::Rgb::parse_hex("#808080")] {
            let text = tree_text(headed_forest(color), &painter, Some(120));
            let (_, lane) = line_with(&text, "Vocabulary");
            assert!(
                lane.contains("\x1b[1mVocabulary and presentation\x1b[0m"),
                "{lane:?}"
            );
            let (_, goal) = line_with(&text, "Tag semantics");
            assert!(goal.contains("\x1b[1mTag semantics\x1b[0m"), "{goal:?}");
        }
    }

    #[test]
    fn frontier_pretty_shows_unknown_sources_and_diagnostics() {
        use crate::model::TaskId;
        use crate::output::{ActionEvidence, FrontierCoverage, FrontierRow};
        use serde_json::json;

        let root = TaskId::parse("xx-000001").unwrap();
        let waits = [
            ("halt", "Cannot read registered halt"),
            ("holds", "Claim store is inaccessible"),
        ]
        .into_iter()
        .map(|(source, detail)| FrontierRow {
            kind: "evidence_unknown",
            subject: root.clone(),
            text: "Evidence incomplete".into(),
            owner: None,
            evidence: vec![FrontierEvidence::Evaluator(ActionEvidence {
                code: "evidence_unknown",
                evidence: json!({"source":source, "detail":detail, "host":"observing-host"}),
            })],
            affected: vec![],
            goals: vec![],
        })
        .collect();
        let report = FrontierOut {
            root,
            host: "observing-host".into(),
            observed_at: "2026-12-01".into(),
            actions: vec![],
            waits,
            edges: vec![],
            coverage: FrontierCoverage {
                complete: false,
                gaps: vec![],
            },
            warnings: vec![],
            colors: Default::default(),
        };
        let text = frontier_pretty(
            &report,
            &plain(),
            &crate::table::Layout {
                width: Some(120),
                headers: false,
            },
        );
        for expected in [
            "source halt",
            "Cannot read registered halt",
            "source holds",
            "Claim store is inaccessible",
            "host observing-host",
        ] {
            assert!(text.contains(expected), "{expected}: {text}");
        }
    }

    #[test]
    fn lanes_pretty_uses_lane_heading() {
        let mut lane = hnode(
            "xx-00000a",
            "Vocabulary and presentation",
            Kind::Lane,
            None,
            Some("xx-00000a"),
            None,
            vec![],
        )
        .summary;
        lane.goal_work = Some(crate::output::GoalWork {
            pieces: crate::goals::Pieces {
                done: 1,
                total: 2,
                ideas: 0,
            },
            unresolved_pieces: 0,
        });
        let lane_row = crate::lanes::LaneRow {
            lane,
            guidance: None,
            state: crate::lanes::LaneState::Empty,
            pick: None,
            steps: 0,
            active: vec![],
            held: vec![],
            causes: crate::lanes::Causes::default(),
        };
        let layout = crate::table::Layout {
            width: Some(120),
            headers: false,
        };
        let lanes = pretty(
            &Output::Lanes(crate::output::LanesOut {
                lanes: vec![lane_row.clone()],
                warnings: vec![],
            }),
            &plain(),
            &layout,
        );
        let mut prime = empty_prime();
        prime.lanes = vec![lane_row];
        let prime = pretty(&Output::Prime(Box::new(prime)), &plain(), &layout);
        for text in [lanes, prime] {
            let (heading, heading_line) = line_with(&text, "Vocabulary and presentation");
            let (row, row_line) = line_with(&text, "xx-00000a");
            assert_eq!(row, heading + 1, "{text}");
            assert!(!heading_line.contains("xx-00000a"), "{heading_line}");
            assert!(row_line.contains("empty"), "{row_line}");
        }
    }

    #[test]
    fn dependency_tree_renders_multi_depth_branch_guides_and_colors() {
        use crate::model::{Status, TaskId};
        use crate::output::{
            ActionActor, ActionEvidence, ActionExplanation, ActionKind, DependencyTreeNode,
            DependencyTreeOut, DependencyTreeState, TreeEdge,
        };
        use serde_json::json;

        let id = |s: &str| TaskId::parse(s).unwrap();
        let held = |dep: &str| {
            vec![ActionExplanation {
                action: ActionKind::PickUp,
                actor: ActionActor::Agent,
                available: false,
                reasons: vec![ActionEvidence {
                    code: "dependency_open",
                    evidence: json!({ "task": dep }),
                }],
                signals: vec![],
                subject: None,
                window: None,
            }]
        };
        let available = || {
            vec![ActionExplanation {
                action: ActionKind::PickUp,
                actor: ActionActor::Agent,
                available: true,
                reasons: vec![],
                signals: vec![],
                subject: None,
                window: None,
            }]
        };

        let sci = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let fam = crate::palette::Rgb::parse_hex("#d19a66").unwrap();

        let tree = Output::DependencyTree(DependencyTreeOut {
            root: Some(DependencyTreeNode {
                id: id("sci-000001"),
                edge: None,
                project_color: Some(sci),
                execution: held("sci-000003"),
                state: DependencyTreeState::Expanded {
                    title: "Root".into(),
                    status: Status::Todo,
                    children: vec![
                        DependencyTreeNode {
                            id: id("sci-000002"),
                            edge: Some(TreeEdge::Child),
                            project_color: Some(sci),
                            execution: held("fam-000001"),
                            state: DependencyTreeState::Expanded {
                                title: "Child".into(),
                                status: Status::Todo,
                                children: vec![
                                    DependencyTreeNode {
                                        id: id("fam-000001"),
                                        edge: Some(TreeEdge::Dependency),
                                        project_color: Some(fam),
                                        execution: held("sci-000003"),
                                        state: DependencyTreeState::Expanded {
                                            title: "Foreign piece".into(),
                                            status: Status::Todo,
                                            children: vec![
                                                DependencyTreeNode {
                                                    id: id("sci-000003"),
                                                    edge: Some(TreeEdge::Dependency),
                                                    project_color: Some(sci),
                                                    execution: held("sci-000005"),
                                                    state: DependencyTreeState::Expanded {
                                                        title: "Shared prerequisite".into(),
                                                        status: Status::Blocked,
                                                        children: vec![DependencyTreeNode {
                                                            id: id("sci-000005"),
                                                            edge: Some(TreeEdge::Dependency),
                                                            project_color: Some(sci),
                                                            execution: available(),
                                                            state: DependencyTreeState::Expanded {
                                                                title: "Deep leaf".into(),
                                                                status: Status::Todo,
                                                                children: vec![],
                                                            },
                                                        }],
                                                    },
                                                },
                                                DependencyTreeNode {
                                                    id: id("fam-000002"),
                                                    edge: Some(TreeEdge::Dependency),
                                                    project_color: Some(fam),
                                                    execution: available(),
                                                    state: DependencyTreeState::Expanded {
                                                        title: "Fork sibling".into(),
                                                        status: Status::Todo,
                                                        children: vec![],
                                                    },
                                                },
                                            ],
                                        },
                                    },
                                    DependencyTreeNode {
                                        id: id("sci-000006"),
                                        edge: Some(TreeEdge::Dependency),
                                        project_color: Some(sci),
                                        execution: available(),
                                        state: DependencyTreeState::Expanded {
                                            title: "Second dep of child".into(),
                                            status: Status::Todo,
                                            children: vec![],
                                        },
                                    },
                                ],
                            },
                        },
                        DependencyTreeNode {
                            id: id("sci-000003"),
                            edge: Some(TreeEdge::Dependency),
                            project_color: Some(sci),
                            execution: held("sci-000005"),
                            state: DependencyTreeState::Reference {
                                title: "Shared prerequisite".into(),
                                status: Status::Blocked,
                            },
                        },
                        DependencyTreeNode {
                            id: id("zzz-000001"),
                            edge: Some(TreeEdge::Dependency),
                            project_color: None,
                            execution: vec![],
                            state: DependencyTreeState::Unresolved,
                        },
                    ],
                },
            }),
            warnings: vec![],
        });

        let rendered = pretty(&tree, &plain(), &crate::table::Layout::default());
        let expected = "\
sci-000001 todo Root  [pick_up held on this host  dependency_open sci-000003]
├─ child sci-000002 todo Child  [pick_up held on this host  dependency_open fam-000001]
│  ├─ dependency fam-000001 todo Foreign piece  [pick_up held on this host  dependency_open sci-000003]
│  │  ├─ dependency sci-000003 blocked Shared prerequisite  [pick_up held on this host  dependency_open sci-000005]
│  │  │  └─ dependency sci-000005 todo Deep leaf  [pick_up available on this host]
│  │  └─ dependency fam-000002 todo Fork sibling  [pick_up available on this host]
│  └─ dependency sci-000006 todo Second dep of child  [pick_up available on this host]
├─ dependency sci-000003 blocked Shared prerequisite (reference)  [pick_up held on this host  dependency_open sci-000005]
└─ dependency zzz-000001 unresolved
";
        assert_eq!(rendered, expected);

        let palette = crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let scale = crate::style::TreeScale::new(&palette);
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false).with_tree_scale(scale);
        let colored = pretty(&tree, &painter, &crate::table::Layout::default());
        let (_, deep_line) = line_with(&colored, "Deep leaf");
        let c1 = scale.color(Some(sci), 1);
        let c2 = scale.color(Some(sci), 2);
        let c3 = scale.color(Some(fam), 3);
        let c4 = scale.color(Some(sci), 4);
        let expected_prefix = format!(
            "\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m│  \x1b[0m\x1b[38;2;{};{};{}m└─ \x1b[0m",
            c1.r, c1.g, c1.b, c2.r, c2.g, c2.b, c3.r, c3.g, c3.b, c4.r, c4.g, c4.b
        );
        assert!(deep_line.starts_with(&expected_prefix), "{deep_line:?}");
    }

    #[test]
    fn dependency_tree_wraps_long_rows_with_aligned_continuations() {
        use crate::model::{Status, TaskId};
        use crate::output::{
            ActionActor, ActionEvidence, ActionExplanation, ActionKind, DependencyTreeNode,
            DependencyTreeOut, DependencyTreeState, TreeEdge,
        };
        use serde_json::json;

        let id = |s: &str| TaskId::parse(s).unwrap();
        let held = |dep: &str| {
            vec![ActionExplanation {
                action: ActionKind::PickUp,
                actor: ActionActor::Agent,
                available: false,
                reasons: vec![ActionEvidence {
                    code: "dependency_open",
                    evidence: json!({ "task": dep }),
                }],
                signals: vec![],
                subject: None,
                window: None,
            }]
        };
        let strip_ansi = |text: &str| -> String {
            let mut out = String::new();
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                if c == '\x1b' {
                    for t in chars.by_ref() {
                        if t.is_ascii_alphabetic() {
                            break;
                        }
                    }
                } else {
                    out.push(c);
                }
            }
            out
        };
        let sci = crate::palette::Rgb::parse_hex("#4e9af1").unwrap();
        let tree = Output::DependencyTree(DependencyTreeOut {
            root: Some(DependencyTreeNode {
                id: id("sci-000001"),
                edge: None,
                project_color: Some(sci),
                execution: held("sci-000003"),
                state: DependencyTreeState::Expanded {
                    title: "Root alpha beta gamma delta epsilon zeta eta theta".into(),
                    status: Status::Todo,
                    children: vec![
                        DependencyTreeNode {
                            id: id("sci-000002"),
                            edge: Some(TreeEdge::Child),
                            project_color: Some(sci),
                            execution: held("fam-000001"),
                            state: DependencyTreeState::Expanded {
                                title: "First child alpha beta gamma delta epsilon zeta".into(),
                                status: Status::Todo,
                                children: vec![DependencyTreeNode {
                                    id: id("fam-000001"),
                                    edge: Some(TreeEdge::Dependency),
                                    project_color: Some(sci),
                                    execution: held("sci-000003"),
                                    state: DependencyTreeState::Expanded {
                                        title: "Nested dependency iota kappa lambda mu nu xi"
                                            .into(),
                                        status: Status::Todo,
                                        children: vec![],
                                    },
                                }],
                            },
                        },
                        DependencyTreeNode {
                            id: id("sci-000003"),
                            edge: Some(TreeEdge::Dependency),
                            project_color: Some(sci),
                            execution: held("sci-000005"),
                            state: DependencyTreeState::Reference {
                                title: "Last sibling omicron pi rho sigma tau upsilon".into(),
                                status: Status::Blocked,
                            },
                        },
                    ],
                },
            }),
            warnings: vec![],
        });

        let layout = crate::table::Layout {
            width: Some(52),
            headers: false,
        };
        let palette = crate::palette::Palette::parse("fg=#e5e3d7 bg=#13140d cyan=#00d7ff").unwrap();
        let scale = crate::style::TreeScale::new(&palette);
        let colored = Painter::new(ColorMode::Always, Format::Pretty, false).with_tree_scale(scale);

        for painter in [plain(), colored] {
            let rendered = pretty(&tree, &painter, &layout);
            for line in rendered.lines() {
                assert!(
                    crate::table::visible_width(line) <= 52,
                    "line exceeds width 52:\n{line:?}\nfull:\n{rendered}"
                );
            }
            let visible = strip_ansi(&rendered);
            let lines: Vec<&str> = visible.lines().collect();
            for line in &lines {
                assert_eq!(*line, line.trim_end(), "trailing whitespace: {line:?}");
            }
            let first_child = lines
                .iter()
                .position(|line| line.starts_with("├─ child sci-000002"))
                .expect("first child row");
            let nested = lines
                .iter()
                .position(|line| line.starts_with("│  └─ dependency fam-000001"))
                .expect("nested dependency row");
            let last_sibling = lines
                .iter()
                .position(|line| line.starts_with("└─ dependency sci-000003"))
                .expect("last sibling row");

            assert!(first_child > 1, "root should wrap:\n{visible}");
            for line in &lines[1..first_child] {
                assert!(
                    !line.starts_with(' ') && !line.starts_with('│'),
                    "root continuation should align at column 0: {line:?}\n{visible}"
                );
            }
            assert!(
                nested > first_child + 1,
                "first child should wrap:\n{visible}"
            );
            for line in &lines[first_child + 1..nested] {
                let rest = line.strip_prefix("│  ").unwrap_or_else(|| {
                    panic!(
                        "non-last child continuation should carry `│  ` rail: {line:?}\n{visible}"
                    )
                });
                assert!(
                    !rest.starts_with(' '),
                    "non-last child continuation should align after `│  `: {line:?}\n{visible}"
                );
            }
            assert!(
                last_sibling > nested + 1,
                "nested row should wrap:\n{visible}"
            );
            for line in &lines[nested + 1..last_sibling] {
                let rest = line.strip_prefix("│     ").unwrap_or_else(|| {
                    panic!(
                        "nested last-child continuation should carry `│     `: {line:?}\n{visible}"
                    )
                });
                assert!(
                    !rest.starts_with(' '),
                    "nested last-child continuation should align after `│     `: {line:?}\n{visible}"
                );
            }
            assert!(
                lines.len() > last_sibling + 1,
                "last sibling should wrap:\n{visible}"
            );
            for line in &lines[last_sibling + 1..] {
                let rest = line.strip_prefix("   ").unwrap_or_else(|| {
                    panic!("last sibling continuation should carry `   `: {line:?}\n{visible}")
                });
                assert!(
                    !rest.starts_with(' '),
                    "last sibling continuation should align with spaces, no rail: {line:?}\n{visible}"
                );
            }
        }

        // Unwrapped (piped) output keeps one line per node.
        let piped = pretty(&tree, &plain(), &crate::table::Layout::default());
        assert_eq!(piped.lines().count(), 4, "{piped}");
    }

    #[test]
    fn parked_row_renders_wait_beside_next_step() {
        use crate::entries::ResolutionOutcome;
        use crate::model::TaskId;
        use crate::park_wait::{ItemWaitState, ParkWait, WaitDecision, WaitState, WaitTaskRow};

        let mut row = ParkedRow::unresolved(
            "aa-000001",
            &crate::claims::Park {
                owner: "o".into(),
                session: "s:1".into(),
                host: "h".into(),
                worktree: "/w".into(),
                at: "2026-12-07".into(),
                next_step: "Resume integration".into(),
                waiting_on: crate::claims::WaitingOn::Agent,
                reason: Some(crate::claims::Reason::Dependency),
                needs: None,
                conditions: None,
                pins: Vec::new(),
                minutes: None,
                decision_id: None,
                awaited_decision: None,
                title: "Wait task".into(),
            },
            None,
        );
        row.wait = Some(ParkWait {
            state: WaitState::Met,
            tasks: vec![WaitTaskRow {
                id: TaskId::parse("aa-000002").unwrap(),
                state: ItemWaitState::Met,
                diagnostic: None,
            }],
            decision: Some(WaitDecision {
                task: TaskId::parse("bb-000003").unwrap(),
                decision: "11111111-1111-4111-8111-111111111111".into(),
                state: ItemWaitState::Met,
                disposition: Some(ResolutionOutcome::Decline),
                diagnostic: None,
            }),
            cycle: None,
            diagnostics: Vec::new(),
        });
        let rendered = parked_table(
            &[row],
            &plain(),
            &crate::table::Layout::default(),
            None,
            false,
        );
        assert!(
            rendered.contains("recorded dependencies met (aa-000002)"),
            "{rendered}"
        );
        assert!(
            rendered.contains(
                "decision bb-000003:11111111-1111-4111-8111-111111111111 resolved (decline)"
            ),
            "{rendered}"
        );
        assert!(rendered.contains("Resume integration"), "{rendered}");
    }

    fn project_row(prefix: &str, total: usize, at: &str) -> crate::output::ProjectRow {
        crate::output::ProjectRow {
            prefix: prefix.into(),
            name: None,
            purpose: None,
            color: Some(crate::palette::Rgb::parse_hex("#2a9d8f").unwrap()),
            color_256: None,
            id_color: None,
            root: format!("/r/{prefix}"),
            records: format!("/r/{prefix}"),
            kind: None,
            reachable: true,
            counts: Some(Counts {
                todo: total,
                ..Counts::default()
            }),
            total: Some(total),
            last_activity: Some(at.into()),
            retired: None,
            checkout: None,
        }
    }

    fn projects_text(painter: &Painter) -> String {
        projects_text_at(painter, None)
    }

    fn projects_text_at(painter: &Painter, width: Option<usize>) -> String {
        let out = Output::Projects(crate::output::ProjectsOut {
            projects: vec![
                project_row("yabridge", 1600, "2026-09-06T10:00:00Z"),
                project_row("grain", 30, "2026-09-01T10:00:00Z"),
                project_row("photos", 2, "2026-03-01T10:00:00Z"),
            ],
            warnings: vec![],
            closed: false,
            paths: false,
        });
        pretty(
            &out,
            painter,
            &crate::table::Layout {
                width,
                headers: true,
            },
        )
    }

    #[test]
    fn projects_draw_at_normal_size_when_a_sized_row_would_wrap() {
        let normal = Painter::new(ColorMode::Always, Format::Pretty, false);
        let wide = projects_text_at(&sized(), Some(200));
        assert!(
            wide.contains("\x1b]66;") && wide.contains("\x1b[2A"),
            "{wide:?}"
        );
        let needed = wide.lines().map(crate::table::visible_width).max().unwrap();
        assert!(
            projects_text_at(&sized(), Some(needed)).contains("\x1b]66;"),
            "a row that exactly fits keeps its size"
        );
        // A wrapped tail would land on the row reserved under a sized prefix.
        let narrow = projects_text_at(&sized(), Some(needed - 1));
        assert!(
            !narrow.contains("\x1b]66;") && !narrow.contains("\x1b[2A"),
            "{narrow:?}"
        );
        assert_eq!(narrow, projects_text_at(&normal, Some(needed - 1)));
    }

    #[test]
    fn an_unsized_prefix_draws_on_the_bottom_row_with_its_columns() {
        let out = Output::Projects(crate::output::ProjectsOut {
            projects: vec![
                project_row("yabridge", 1600, "2026-09-06T10:00:00Z"),
                crate::output::ProjectRow {
                    reachable: false,
                    counts: None,
                    total: None,
                    last_activity: None,
                    ..project_row("gone", 0, "2026-09-06T10:00:00Z")
                },
            ],
            warnings: vec![],
            closed: false,
            paths: false,
        });
        let layout = crate::table::Layout {
            width: None,
            headers: true,
        };
        let text = pretty(&out, &sized(), &layout);
        let (_, gone) = text
            .split_once("\x1b[1A")
            .expect("a bottom-row line: {text:?}");
        assert!(
            gone.contains("gone") && gone.contains("unreachable"),
            "{text:?}"
        );
        assert!(
            !gone.contains("\x1b]66;") && !gone.contains("\x1b[1B"),
            "{text:?}"
        );
        assert_eq!(text.matches("\x1b[2A").count(), 1, "{text:?}");
        assert!(
            text.ends_with("unreachable\x1b[0m\n") || text.ends_with("unreachable\n"),
            "{text:?}"
        );
    }

    #[test]
    fn projects_size_prefixes_on_tall_rows_and_keep_the_columns_aligned() {
        let text = projects_text(&sized());
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| crate::table::visible_width(line) > 0)
            .collect();
        assert_eq!(lines.len(), 4, "{text:?}");
        // Every body row ends in a date, so equal widths mean every column lines up.
        let widths: Vec<usize> = lines[1..]
            .iter()
            .map(|line| crate::table::visible_width(line))
            .collect();
        assert!(
            widths.windows(2).all(|pair| pair[0] == pair[1]),
            "{widths:?}\n{text:?}"
        );
        assert!(
            line_with(&text, "yabridge")
                .1
                .contains("\x1b]66;s=2;yabridge\x07"),
            "the largest take the whole scale: {text:?}"
        );
        assert!(
            line_with(&text, "gra").1.contains("\x1b]66;s=2:n=3:d=4:"),
            "{text:?}"
        );
        assert!(
            line_with(&text, "pho").1.contains("\x1b]66;s=2:n=3:d=5:"),
            "{text:?}"
        );
        // Each body row reserves its two rows, draws its prefix from the top one and the
        // other columns on the bottom one, where the sized prefix's baseline falls.
        let header = text.lines().next().unwrap();
        assert!(
            text.starts_with(&format!("{header}\n\n\n\x1b[2A")),
            "{text:?}"
        );
        assert_eq!(text.matches("\x1b[2A").count(), 3, "{text:?}");
        for body in text.split("\x1b[2A").skip(1) {
            let (prefix, rest) = body.split_once("\x1b[1B").expect("a bottom row");
            assert!(prefix.contains("\x1b]66;s=2"), "{body:?}");
            assert!(
                prefix.ends_with('\x07') || prefix.ends_with("\x1b[0m"),
                "{body:?}"
            );
            assert!(!rest.contains("\x1b]66;"), "{body:?}");
        }
        assert!(text.ends_with("2026-03-01\n"), "{text:?}");
        assert!(!text.ends_with("\n\n"), "{text:?}");
        let plain = projects_text(&Painter::new(ColorMode::Always, Format::Pretty, false));
        assert!(
            !plain.contains("\x1b]66;") && !plain.contains("\x1b[2A"),
            "no sizing, one row each: {plain:?}"
        );
        assert_eq!(plain.lines().count(), 4, "{plain:?}");
    }
}
