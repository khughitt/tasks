//! Recent activity, decay, and revive renderers.

use crate::present;
use crate::style::Painter;

pub(super) fn recent_lines(
    out: &super::RecentOut,
    painter: &Painter,
    width: Option<usize>,
) -> String {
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
pub(super) fn decay_lines(out: &crate::decay::report::DecayReport) -> String {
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

pub(super) fn revive_lines(out: &crate::decay::report::ReviveReport) -> String {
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

pub(super) fn event_counts(events: &std::collections::BTreeMap<&str, usize>) -> String {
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

pub(super) fn recent_line(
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
