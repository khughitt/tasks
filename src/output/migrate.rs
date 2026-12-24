//! Project migration review renderer.

use super::contract::{CarriedOut, DroppedOut, MigrateOut};

/// The migration review the user reads (docs/task-model.md): refusals, the successor tree for the
/// carried tasks, drops with the dependents they release, closes, removed edges and dropped
/// links, body diffs, then the affected paths to commit.
pub(super) fn render(o: &MigrateOut) -> String {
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
    // A refused run cannot proceed, and its paths would name the new ids it withholds.
    if o.recovery != "refuse" && !o.paths.is_empty() {
        text.push_str("\n\naffected paths:");
        for (records, paths) in &o.paths {
            text.push_str(&format!("\n  {records}:"));
            for path in paths {
                text.push_str(&format!("\n    {path}"));
            }
        }
    }
    text
}
