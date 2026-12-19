//! Repository check findings and growth table renderer.

use crate::style::{Painter, Style};

use super::contract::CheckOut;

pub(super) fn render(o: &CheckOut, painter: &Painter, layout: &crate::table::Layout) -> String {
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
