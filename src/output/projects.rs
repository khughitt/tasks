//! Registry project, resolve, and group renderers.

use crate::present;
use crate::style::{Painter, Style};

use super::contract::{Counts, GroupsOut, ProjectRow, ProjectsOut, ResolveOut};
use super::project::count_columns;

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

pub(super) fn resolve(o: &ResolveOut, painter: &Painter) -> String {
    o.results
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
            }
            .paint(painter);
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
        .join("\n")
}

pub(super) fn groups(o: &GroupsOut, painter: &Painter) -> String {
    o.groups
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
        .join("\n")
}

pub(super) fn projects(
    o: &ProjectsOut,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    if o.projects.is_empty() {
        return String::new();
    }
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
    let prefix_at = |row: &ProjectRow, sized: bool| -> String {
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
                    Some(counts) => {
                        cells.extend(count_columns(counts, o.closed).into_iter().map(|column| {
                            let value = column.value.to_string();
                            column
                                .style
                                .map_or(value.clone(), |style| painter.paint(style, &value))
                        }))
                    }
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
    let render =
        |sized: bool| crate::table::render(&columns, &rows_at(sized), &always, None, painter);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::tables::tests::{line_with, sized};
    use crate::output::{Format, Output};
    use crate::style::ColorMode;

    fn project_row(prefix: &str, total: usize, at: &str) -> ProjectRow {
        ProjectRow {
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
            focus: None,
        }
    }

    fn projects_text(painter: &Painter) -> String {
        projects_text_at(painter, None)
    }

    fn projects_text_at(painter: &Painter, width: Option<usize>) -> String {
        let out = Output::Projects(ProjectsOut {
            focus: None,
            projects: vec![
                project_row("yabridge", 1600, "2026-09-06T10:00:00Z"),
                project_row("grain", 30, "2026-09-01T10:00:00Z"),
                project_row("photos", 2, "2026-03-01T10:00:00Z"),
            ],
            warnings: vec![],
            closed: false,
            paths: false,
        });
        super::super::pretty::pretty(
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
        let out = Output::Projects(ProjectsOut {
            focus: None,
            projects: vec![
                project_row("yabridge", 1600, "2026-09-06T10:00:00Z"),
                ProjectRow {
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
        let text = super::super::pretty::pretty(&out, &sized(), &layout);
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
