//! Pretty tables: columns and rows of painted cells, laid out by comfy-table
//! (docs/pretty-output.md). Views paint; this module places.

use std::io::IsTerminal;

use crate::error::{Error, Result};
use crate::style::{Painter, Style};
use comfy_table::{ColumnConstraint, ContentArrangement, Table, Width, presets::NOTHING};
use unicode_width::UnicodeWidthChar;

/// Spaces between two columns.
const GAP: usize = 2;
/// A detail line: eight spaces, then `label:` padded to seven columns and one space.
const DETAIL_INDENT: usize = 8;
const DETAIL_LABEL: usize = 7;
/// Below this many columns for its text, a detail line stays on one line.
const DETAIL_FLOOR: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// Never wraps; as wide as its widest cell.
    Fixed,
    /// Wraps inside the column, at least `min` wide when the table has room.
    Wrap { min: usize, max: Option<usize> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
pub struct Column {
    pub header: &'static str,
    pub fit: Fit,
    pub align: Align,
}

impl Column {
    pub const fn fixed(header: &'static str) -> Column {
        Column {
            header,
            fit: Fit::Fixed,
            align: Align::Left,
        }
    }
    pub const fn right(header: &'static str) -> Column {
        Column {
            header,
            fit: Fit::Fixed,
            align: Align::Right,
        }
    }
    pub const fn wrap(header: &'static str, min: usize, max: Option<usize>) -> Column {
        Column {
            header,
            fit: Fit::Wrap { min, max },
            align: Align::Left,
        }
    }
}

/// A `label: text` line under a row. `Wrap` wraps under its text; `Whole` is printed in
/// one piece so a path copies intact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    Wrap(String),
    Whole(String),
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub cells: Vec<String>,
    pub details: Vec<(&'static str, Detail)>,
    /// A heading line printed above the row, outside the table.
    pub heading: Option<Heading>,
    /// Painted guides and review padding inside the key column on wrapped tree rows.
    pub tree_rail: Option<String>,
}

impl Row {
    pub fn new(cells: Vec<String>) -> Row {
        Row {
            cells,
            details: Vec::new(),
            heading: None,
            tree_rail: None,
        }
    }
}

/// A lane or top-level goal title printed on its own line above its row
/// (docs/pretty-output.md). It sits outside comfy-table, which cannot measure scaled text;
/// `render` indents it to the key column, clips it to the width, paints it bold in
/// `color` and scales it for `role` when the painter has text sizing on. A scaled
/// heading takes two rows: the second carries `rail`.
#[derive(Debug, Clone)]
pub struct Heading {
    /// Painted tree guides (and review padding) before the title.
    pub prefix: String,
    pub title: String,
    pub role: crate::style::Role,
    pub color: Option<crate::palette::Rgb>,
    /// Painted guides continuing the tree under a scaled heading.
    pub rail: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    pub width: Option<usize>,
    pub headers: bool,
}

/// The width pretty tables wrap at: `COLUMNS` overrides the terminal attached to stdout
/// (TIOCGWINSZ). With neither, rows keep one line each, so piped output stays
/// line-oriented; a default width of 80 would break line-oriented pipes.
pub fn terminal_width() -> Result<Option<usize>> {
    let columns = match std::env::var("COLUMNS") {
        Ok(text) => Some(text),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(value)) => {
            return Err(Error::Config(format!(
                "COLUMNS must be valid UTF-8, got {value:?}"
            )));
        }
    };
    wrap_width(columns.as_deref(), terminal_attached_width())
}

/// `COLUMNS` wins over the attached terminal whenever it is set.
fn wrap_width(columns: Option<&str>, attached: Option<usize>) -> Result<Option<usize>> {
    match columns {
        Some(text) => {
            let width: usize = text.parse().map_err(|_| {
                Error::Config(format!("COLUMNS must be a positive integer, got {text:?}"))
            })?;
            if width == 0 {
                return Err(Error::Config(
                    "COLUMNS must be a positive integer, got 0".into(),
                ));
            }
            Ok(Some(width))
        }
        None => Ok(attached),
    }
}

fn terminal_attached_width() -> Option<usize> {
    if !std::io::stdout().is_terminal() {
        return None;
    }
    // SAFETY: `ioctl` with TIOCGWINSZ only writes through the pointed-to `winsize`.
    let mut size = unsafe { std::mem::zeroed::<libc::winsize>() };
    if unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut size) } == 0
        && size.ws_col > 0
    {
        Some(size.ws_col as usize)
    } else {
        None
    }
}

/// One width per column, `None` where a section sizes the column itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Widths(pub Vec<Option<usize>>);

impl Widths {
    /// Only the id column shared, for a section whose other columns differ.
    pub fn id_only(id: usize, columns: usize) -> Widths {
        let mut widths = vec![None; columns];
        if let Some(first) = widths.first_mut() {
            *first = Some(id);
        }
        Widths(widths)
    }

    pub fn id(&self) -> Option<usize> {
        self.0.first().copied().flatten()
    }
}

/// Every fixed column's widest cell across `sections`, so sections rendered apart line up.
pub fn shared_widths(columns: &[Column], sections: &[&[Row]], headers: bool) -> Widths {
    Widths(
        columns
            .iter()
            .enumerate()
            .map(|(index, column)| match column.fit {
                Fit::Wrap { .. } => None,
                Fit::Fixed => Some(widest(
                    sections.iter().flat_map(|rows| rows.iter()),
                    index,
                    column,
                    headers,
                )),
            })
            .collect(),
    )
}

fn widest<'a>(
    rows: impl Iterator<Item = &'a Row>,
    index: usize,
    column: &Column,
    headers: bool,
) -> usize {
    rows.filter_map(|row| row.cells.get(index))
        .map(|cell| visible_width(cell))
        .chain(headers.then(|| visible_width(column.header)))
        .max()
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Table,
    /// The column at this index left the table for a detail line under each row.
    Stacked(usize),
    Unwrapped,
}

fn fits(columns: &[Column], natural: &[usize], kept: &[usize], width: usize) -> bool {
    let cells: usize = kept
        .iter()
        .map(|&index| match columns[index].fit {
            Fit::Fixed => natural[index].max(1),
            Fit::Wrap { min, .. } => min.min(natural[index]),
        })
        .sum();
    cells + GAP * kept.len().saturating_sub(1) <= width
}

fn mode(columns: &[Column], natural: &[usize], width: Option<usize>) -> Mode {
    let Some(width) = width else {
        return Mode::Unwrapped;
    };
    let all: Vec<usize> = (0..columns.len()).collect();
    if fits(columns, natural, &all, width) {
        return Mode::Table;
    }
    let wraps: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&index| matches!(columns[index].fit, Fit::Wrap { .. }))
        .collect();
    if let [_, moved] = wraps[..] {
        let kept: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&index| index != moved)
            .collect();
        if fits(columns, natural, &kept, width) {
            return Mode::Stacked(moved);
        }
    }
    Mode::Unwrapped
}

fn clamp(width: usize) -> u16 {
    u16::try_from(width).unwrap_or(u16::MAX)
}

/// comfy-table counts an OSC 66 run as zero cells, so it would pad a sized cell as if it
/// were empty. Each run reaches comfy-table as its drawn width in one private-use
/// placeholder character of its own, and returns once the table is laid out.
#[derive(Default)]
struct SizedRuns(Vec<String>);

impl SizedRuns {
    /// Supplementary Private Use Area-A, which task text does not carry.
    const FIRST: u32 = 0xF0000;
    const LAST: u32 = 0xFFFFD;

    fn placeholder(index: usize) -> Option<char> {
        u32::try_from(index)
            .ok()
            .and_then(|index| Self::FIRST.checked_add(index))
            .filter(|&code| code <= Self::LAST)
            .and_then(char::from_u32)
    }

    fn hide(&mut self, cell: String) -> String {
        if !cell.contains("\x1b]66;") {
            return cell;
        }
        let mut hidden = String::new();
        let mut at = 0;
        while let Some(found) = cell[at..].find("\x1b]66;") {
            let start = at + found;
            let (end, width) = escape(&cell, start);
            hidden.push_str(&cell[at..start]);
            match Self::placeholder(self.0.len()).filter(|_| width > 0) {
                Some(placeholder) => {
                    hidden.extend(std::iter::repeat_n(placeholder, width));
                    self.0.push(cell[start..end].to_string());
                }
                // Zero cells to comfy-table is right for a run that draws none.
                None => hidden.push_str(&cell[start..end]),
            }
            at = end;
        }
        hidden.push_str(&cell[at..]);
        hidden
    }

    fn restore(&self, line: String) -> String {
        if self.0.is_empty() {
            return line;
        }
        let mut restored = String::with_capacity(line.len());
        let mut previous = None;
        for c in line.chars() {
            let index = (c as u32)
                .checked_sub(Self::FIRST)
                .and_then(|index| usize::try_from(index).ok())
                .filter(|&index| index < self.0.len());
            match index {
                Some(index) if previous == Some(index) => {}
                Some(index) => restored.push_str(&self.0[index]),
                None => restored.push(c),
            }
            previous = index;
        }
        restored
    }
}

pub fn render(
    columns: &[Column],
    rows: &[Row],
    layout: &Layout,
    widths: Option<&Widths>,
    painter: &Painter,
) -> String {
    if rows.is_empty() || columns.is_empty() {
        return String::new();
    }
    let shared = |index: usize| widths.and_then(|widths| widths.0.get(index).copied().flatten());
    let natural: Vec<usize> = columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let own = widest(rows.iter(), index, column, layout.headers);
            shared(index).map_or(own, |width| width.max(own))
        })
        .collect();
    let mode = mode(columns, &natural, layout.width);
    if let (Mode::Unwrapped, Some(width)) = (mode, layout.width)
        && rows.iter().any(|row| row.tree_rail.is_some())
    {
        return compact_tree(columns, rows, layout.headers, width, painter);
    }
    let kept: Vec<usize> = (0..columns.len())
        .filter(|&index| mode != Mode::Stacked(index))
        .collect();

    let mut table = Table::new();
    table.load_style(NOTHING).force_no_tty();
    match (mode, layout.width) {
        (Mode::Unwrapped, _) | (_, None) => {
            table.set_content_arrangement(ContentArrangement::Disabled);
        }
        (_, Some(width)) => {
            table
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_width(clamp(width));
        }
    }
    if layout.headers {
        table.set_header(
            kept.iter()
                .map(|&index| painter.paint(Style::Chrome, columns[index].header))
                .collect::<Vec<_>>(),
        );
    }
    let mut sized = SizedRuns::default();
    for row in rows {
        table.add_row(
            kept.iter()
                .map(|&index| sized.hide(row.cells.get(index).cloned().unwrap_or_default()))
                .collect::<Vec<_>>(),
        );
    }
    let last = kept.len() - 1;
    for (position, &index) in kept.iter().enumerate() {
        let column = table
            .column_mut(position)
            .expect("comfy-table holds one column per kept cell");
        let padding = if position == last { 0 } else { GAP };
        column.set_padding((0, clamp(padding)));
        if columns[index].align == Align::Right {
            column.set_cell_alignment(comfy_table::CellAlignment::Right);
        }
        // Constraint widths include the padding (comfy-table's absolute_width_with_padding).
        // A fixed column always carries a constraint: without one, Dynamic arrangement may
        // wrap it.
        let constraint = match (columns[index].fit, mode) {
            (Fit::Fixed, _) => Some(match shared(index) {
                Some(_) => {
                    ColumnConstraint::Absolute(Width::Fixed(clamp(natural[index] + padding)))
                }
                None => ColumnConstraint::ContentWidth,
            }),
            (Fit::Wrap { .. }, Mode::Unwrapped) => None,
            (Fit::Wrap { min, max }, _) => {
                let lower = Width::Fixed(clamp(min.min(natural[index]) + padding));
                Some(match max {
                    Some(max) => ColumnConstraint::Boundaries {
                        lower,
                        upper: Width::Fixed(clamp(max + padding)),
                    },
                    None => ColumnConstraint::LowerBoundary(lower),
                })
            }
        };
        if let Some(constraint) = constraint {
            column.set_constraint(constraint);
        }
    }

    let lines: Vec<String> = table
        .lines()
        .map(|line| trim_visible_end(&sized.restore(line)))
        .collect();
    let header_lines = usize::from(layout.headers);
    let has_details = matches!(mode, Mode::Stacked(_))
        || rows
            .iter()
            .any(|row| !row.details.is_empty() || row.heading.is_some() || row.tree_rail.is_some());
    let mut rendered = String::new();
    for line in &lines[..header_lines] {
        rendered.push_str(line);
        rendered.push('\n');
    }
    if !has_details {
        for line in &lines[header_lines..] {
            rendered.push_str(line);
            rendered.push('\n');
        }
        return rendered;
    }
    // Fixed cells up to the key (id) column never wrap, and the key cell is never
    // blank on a real row; continuations are blank through it, even when real rows
    // carry leading review padding, tree indentation or an empty type cell.
    let key = kept
        .iter()
        .position(|&index| columns[index].header == "id")
        .unwrap_or(0);
    let lead: usize = kept[..key].iter().map(|&index| natural[index] + GAP).sum();
    let blocks = row_blocks(&lines[header_lines..], lead + natural[kept[key]]);
    assert_eq!(
        blocks.len(),
        rows.len(),
        "one block of lines per row:\n{lines:?}"
    );
    for (block, row) in blocks.iter().zip(rows) {
        if let Some(heading) = &row.heading {
            rendered.push_str(&heading_lines(heading, lead, layout.width, painter));
        }
        for (index, line) in block.iter().enumerate() {
            if index > 0
                && let Some(rail) = &row.tree_rail
                && let Some(body) = line.get(lead + visible_width(rail)..)
            {
                rendered.push_str(&" ".repeat(lead));
                rendered.push_str(rail);
                rendered.push_str(body);
            } else {
                rendered.push_str(line);
            }
            rendered.push('\n');
        }
        if let Mode::Stacked(moved) = mode
            && let Some(text) = row.cells.get(moved).filter(|text| !text.is_empty())
        {
            let text = text.clone();
            rendered.push_str(&detail(
                columns[moved].header,
                &Detail::Wrap(text),
                layout.width,
                painter,
            ));
        }
        for (label, item) in &row.details {
            rendered.push_str(&detail(label, item, layout.width, painter));
        }
    }
    rendered
}

/// When the metadata columns take too much room, keep the title with the ID and
/// place metadata under the same branch using the space after the rails.
fn compact_tree(
    columns: &[Column],
    rows: &[Row],
    headers: bool,
    width: usize,
    painter: &Painter,
) -> String {
    let key = columns
        .iter()
        .position(|column| column.header == "id")
        .expect("tree ID column");
    let title = columns.len() - 1;
    let lead = GAP + 1;
    let lead = if key == 0 { 0 } else { lead };
    let indent = " ".repeat(lead);
    let mut rendered = String::new();
    if headers {
        rendered.push_str(&paragraph(
            "id  title",
            painter,
            &Layout {
                width: Some(width),
                headers: false,
            },
        ));
    }
    for row in rows {
        if let Some(heading) = &row.heading {
            rendered.push_str(&heading_lines(heading, lead, Some(width), painter));
        }
        let key_text = if key == 0 {
            row.cells[key].clone()
        } else if row.cells[0].is_empty() {
            format!("{indent}{}", row.cells[key])
        } else {
            format!("{}  {}", row.cells[0], row.cells[key])
        };
        let rail = format!("{indent}{}", row.tree_rail.as_deref().unwrap_or(""));
        let continuation = if visible_width(&rail) + 2 <= width {
            &rail
        } else {
            ""
        };
        let title_text = row.cells[title].trim_start();
        let key_width = visible_width(&key_text);
        if !title_text.is_empty() && key_width + GAP + 12 <= width {
            let first = format!("{key_text}  ");
            let rest = format!(
                "{continuation}{}",
                " ".repeat(key_width + GAP - visible_width(continuation))
            );
            rendered.push_str(&wrap_with_prefix(title_text, &first, &rest, width));
        } else {
            if key_width > width {
                // Wrap decorations independently and keep the final ID token whole.
                let id = row.cells[key].rsplit(' ').next().expect("tree ID");
                rendered.push_str(&wrap_with_prefix(
                    &key_text,
                    "",
                    "",
                    width.max(visible_width(id)),
                ));
            } else {
                rendered.push_str(&key_text);
                rendered.push('\n');
            }
            if !title_text.is_empty() {
                rendered.push_str(&wrap_with_prefix(
                    title_text,
                    continuation,
                    continuation,
                    width,
                ));
            }
        }
        let metadata = (key + 1..title)
            .filter(|&index| !row.cells[index].is_empty())
            .map(|index| {
                let cell = &row.cells[index];
                if headers {
                    format!("{}: {cell}", columns[index].header)
                } else {
                    cell.clone()
                }
            })
            .collect::<Vec<_>>()
            .join("  ");
        if !metadata.is_empty() {
            rendered.push_str(&wrap_with_prefix(
                &metadata,
                continuation,
                continuation,
                width,
            ));
        }
    }
    rendered
}

pub(crate) fn wrap_with_prefix(text: &str, first: &str, rest: &str, width: usize) -> String {
    let mut cell = Table::new();
    cell.load_style(NOTHING)
        .force_no_tty()
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_width(clamp(
            width
                .saturating_sub(visible_width(first).max(visible_width(rest)))
                .max(1),
        ))
        .add_row(vec![text]);
    if let Some(column) = cell.column_mut(0) {
        column.set_padding((0, 0));
    }
    let mut rendered = String::new();
    for (index, line) in cell.lines().enumerate() {
        let prefix = if index == 0 { first } else { rest };
        rendered.push_str(&trim_visible_end(&format!("{prefix}{line}")));
        rendered.push('\n');
    }
    rendered
}

/// The heading's line (two when scaled: the heading, then its rail), indented by `lead`.
pub(crate) fn heading_lines(
    heading: &Heading,
    lead: usize,
    width: Option<usize>,
    painter: &Painter,
) -> String {
    use crate::ellipsis::{Measure, clip};
    let indent = " ".repeat(lead);
    let available = width.map(|width| width.saturating_sub(lead + visible_width(&heading.prefix)));
    let style = Style::Heading(heading.color);
    if let Some(title) = painter.scaled_heading(&heading.title, heading.role, available) {
        let text = painter.paint(style, &title);
        // Reserve both rows first, so a heading on the last row scrolls before it is drawn.
        format!(
            "\n\n\x1b[2A{}\n{}\n",
            trim_visible_end(&format!("{indent}{}{text}", heading.prefix)),
            trim_visible_end(&format!("{indent}{}", heading.rail))
        )
    } else {
        let title = available.map_or_else(
            || heading.title.clone(),
            |available| clip(&heading.title, available, Measure::DisplayCells),
        );
        let text = painter.paint(style, &title);
        format!(
            "{}\n",
            trim_visible_end(&format!("{indent}{}{text}", heading.prefix))
        )
    }
}

fn row_blocks(lines: &[String], key_end: usize) -> Vec<Vec<&String>> {
    let blank_id = " ".repeat(key_end);
    let mut blocks: Vec<Vec<&String>> = Vec::new();
    for line in lines {
        match blocks.last_mut() {
            Some(block) if line.starts_with(&blank_id) || line.is_empty() => block.push(line),
            _ => blocks.push(vec![line]),
        }
    }
    blocks
}

fn detail(label: &str, item: &Detail, width: Option<usize>, painter: &Painter) -> String {
    let lead = format!(
        "{}{:<DETAIL_LABEL$} ",
        " ".repeat(DETAIL_INDENT),
        format!("{label}:")
    );
    let indent = visible_width(&lead);
    let lead = painter.paint(Style::Chrome, &lead);
    let (text, wrap) = match item {
        Detail::Wrap(text) => (text, true),
        Detail::Whole(text) => (text, false),
    };
    match width.map(|width| width.saturating_sub(indent)) {
        Some(available) if wrap && available >= DETAIL_FLOOR => {
            wrap_with_prefix(text, &lead, &" ".repeat(indent), available + indent)
        }
        _ => format!("{}\n", trim_visible_end(&format!("{lead}{text}"))),
    }
}

/// Trim trailing display whitespace without dropping the ANSI sequences around it. A
/// scaled OSC 66 run is visible text, so it is kept as content.
fn trim_visible_end(text: &str) -> String {
    let mut end = 0;
    let mut escapes = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next().expect("in bounds");
        if c == '\x1b' {
            let (escape_end, width) = escape(text, at);
            if width > 0 {
                end = escape_end;
            } else {
                escapes.push(at..escape_end);
            }
            at = escape_end;
            continue;
        }
        if !c.is_whitespace() {
            end = at + c.len_utf8();
        }
        at += c.len_utf8();
    }
    let mut trimmed = text[..end].to_string();
    for escape in escapes.into_iter().filter(|escape| escape.start >= end) {
        trimmed.push_str(&text[escape]);
    }
    trimmed
}

/// The escape sequence starting at byte `start` (an ESC): its end and the cells it
/// draws. A CSI or other two-byte escape ends at its first letter and draws nothing. An
/// OSC (`ESC ]`) ends at BEL or ST (`ESC \\`); kitty's text sizing (`OSC 66`) draws
/// `s * w` cells, or `s` times its payload's cells when `w` is absent; any other OSC
/// draws nothing.
fn escape(text: &str, start: usize) -> (usize, usize) {
    let rest = &text[start + 1..];
    if let Some(osc) = rest.strip_prefix(']') {
        let body_start = start + 2;
        let (body_len, terminator) = match (osc.find('\x07'), osc.find("\x1b\\")) {
            (Some(bel), Some(st)) if st < bel => (st, 2),
            (Some(bel), _) => (bel, 1),
            (None, Some(st)) => (st, 2),
            (None, None) => (osc.len(), 0),
        };
        let end = body_start + body_len + terminator;
        return (end, osc_width(&osc[..body_len]));
    }
    let mut end = start + 1;
    for (offset, c) in rest.char_indices() {
        end = start + 1 + offset + c.len_utf8();
        if c.is_ascii_alphabetic() {
            break;
        }
    }
    (end, 0)
}

fn osc_width(body: &str) -> usize {
    let Some(sizing) = body.strip_prefix("66;") else {
        return 0;
    };
    let (metadata, payload) = sizing.split_once(';').unwrap_or((sizing, ""));
    let mut scale = 1;
    let mut width = 0;
    for pair in metadata.split(':') {
        match pair.split_once('=') {
            Some(("s", value)) => scale = value.parse().unwrap_or(1),
            Some(("w", value)) => width = value.parse().unwrap_or(0),
            _ => {}
        }
    }
    if width > 0 {
        scale * width
    } else {
        scale * crate::ellipsis::display_cells(payload)
    }
}

/// Chrome text wrapped to the layout's width, one line when the width is unknown.
pub fn paragraph(text: &str, painter: &Painter, layout: &Layout) -> String {
    render(
        &[Column::wrap("", 1, None)],
        &[Row::new(vec![painter.paint(Style::Chrome, text)])],
        &Layout {
            headers: false,
            ..*layout
        },
        None,
        painter,
    )
}

/// Display columns of `text`, skipping ANSI escape sequences and counting the cells a
/// kitty text-sizing (OSC 66) run occupies.
pub fn visible_width(text: &str) -> usize {
    let mut count = 0;
    let mut at = 0;
    while at < text.len() {
        let c = text[at..].chars().next().expect("in bounds");
        if c == '\x1b' {
            let (end, width) = escape(text, at);
            count += width;
            at = end;
            continue;
        }
        count += c.width().unwrap_or(0);
        at += c.len_utf8();
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{ColorMode, Painter};

    fn plain() -> Painter {
        Painter::new(ColorMode::Never, crate::output::Format::Pretty, false)
    }
    fn colored() -> Painter {
        Painter::new(ColorMode::Always, crate::output::Format::Pretty, false)
    }
    fn strip(text: &str) -> String {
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
    }
    const LONG: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu \
        nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
    fn columns() -> Vec<Column> {
        vec![
            Column::fixed("id"),
            Column::fixed("status"),
            Column::wrap("title", 20, Some(30)),
            Column::wrap("next", 30, None),
        ]
    }
    fn row(id: &str) -> Row {
        Row::new(vec![id.into(), "doing".into(), LONG.into(), LONG.into()])
    }
    fn at(width: usize) -> Layout {
        Layout {
            width: Some(width),
            headers: false,
        }
    }

    #[test]
    fn detail_labels_wrap_at_their_visible_prefix() {
        let source = std::iter::repeat_n("word", 40)
            .collect::<Vec<_>>()
            .join(" ");
        for painter in [plain(), colored()] {
            for (label, indent) in [("progress", 18), ("attention", 19)] {
                let text = detail(label, &Detail::Wrap(source.clone()), Some(80), &painter);
                assert!(text.lines().all(|line| visible_width(line) <= 80), "{text}");
                let clean = strip(&text);
                assert!(clean.lines().count() > 1);
                let mut words = Vec::new();
                for line in clean.lines() {
                    assert!(
                        line[..indent].trim().is_empty()
                            || line.starts_with(&format!("        {label}: "))
                    );
                    words.extend(line[indent..].split_whitespace());
                }
                assert_eq!(words, source.split_whitespace().collect::<Vec<_>>());
            }
        }
        assert_eq!(
            detail("note", &Detail::Wrap("short".into()), Some(80), &plain()),
            "        note:   short\n"
        );
    }

    #[test]
    fn an_id_only_width_aligns_a_section_with_other_columns() {
        let widths = Widths::id_only(15, 4);
        let text = render(
            &columns(),
            &[row("sci-000001")],
            &at(200),
            Some(&widths),
            &plain(),
        );
        assert!(text.starts_with("sci-000001       doing"), "{text}");
    }

    #[test]
    fn a_right_aligned_column_pads_on_the_left() {
        let columns = [Column::fixed("id"), Column::right("min")];
        let rows = [
            Row::new(vec!["a".into(), "5".into()]),
            Row::new(vec!["b".into(), "40".into()]),
        ];
        let text = render(&columns, &rows, &at(80), None, &plain());
        assert_eq!(text, "a   5\nb  40\n");
    }

    #[test]
    fn details_follow_their_row_and_whole_ones_are_never_split() {
        let path = "/a/long/checkout/path/that/runs/well/past/the/width/.worktrees/x";
        let mut first = row("sci-000001");
        first.details.push(("in", Detail::Whole(path.into())));
        let second = row("sci-000002");
        let text = render(&columns(), &[first, second], &at(80), None, &plain());
        let lines: Vec<&str> = text.lines().collect();
        let detail = lines.iter().position(|l| l.contains(path)).unwrap();
        let second_row = lines
            .iter()
            .position(|l| l.starts_with("sci-000002"))
            .unwrap();
        assert!(detail < second_row, "{text}");
        assert_eq!(lines[detail], format!("        in:     {path}"));
    }

    #[test]
    fn two_wrap_columns_wrap_side_by_side_within_the_width() {
        let text = render(&columns(), &[row("sci-000001")], &at(100), None, &plain());
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.len() > 1, "{text}");
        for line in &lines {
            assert!(visible_width(line) <= 100, "{line:?}");
            assert_eq!(line.trim_end(), *line, "trailing whitespace: {line:?}");
        }
        let title = lines[0].find("alpha").unwrap();
        let next = lines[0][title + 5..].find("alpha").unwrap() + title + 5;
        let continuation = lines[1];
        assert!(
            !continuation[title..title + 1].trim().is_empty(),
            "title continues in its column:\n{text}"
        );
        assert!(
            continuation.len() > next && !continuation[next..next + 1].trim().is_empty(),
            "next continues in its column:\n{text}"
        );
    }

    #[test]
    fn the_gap_is_two_spaces_and_fixed_columns_never_wrap() {
        let text = render(&columns(), &[row("sci-000001")], &at(100), None, &plain());
        assert!(text.starts_with("sci-000001  doing  alpha"), "{text}");
    }

    #[test]
    fn a_long_fixed_cell_stays_whole_beside_wrapping_columns_and_details() {
        // fixed 40 + gaps 4 + wrap mins 20 + 30 = 94 <= 100: a table, not the stacked
        // fallback, so an unconstrained fixed column would be squeezed and wrapped here
        // (with the old constraints this panics in row_blocks).
        let long = "a-fixed-cell-that-is-forty-columns-wide!";
        assert_eq!(long.len(), 40);
        let columns = [
            Column::fixed("id"),
            Column::wrap("title", 20, Some(30)),
            Column::wrap("next", 30, None),
        ];
        let mut first = Row::new(vec![long.into(), LONG.into(), LONG.into()]);
        first
            .details
            .push(("note", Detail::Wrap("after the first row".into())));
        let second = Row::new(vec!["sci-000002".into(), LONG.into(), LONG.into()]);
        let text = render(&columns, &[first, second], &at(100), None, &plain());
        assert!(
            !text.contains("next:"),
            "a table, not the stacked fallback:\n{text}"
        );
        assert!(text.lines().next().unwrap().starts_with(long), "{text}");
        assert!(
            text.lines().all(|line| visible_width(line) <= 100),
            "{text}"
        );
        let note = text
            .lines()
            .position(|l| l.contains("after the first row"))
            .unwrap();
        let next_row = text
            .lines()
            .position(|l| l.starts_with("sci-000002"))
            .unwrap();
        assert!(note < next_row, "{text}");
    }

    #[test]
    fn too_narrow_for_both_moves_the_last_wrap_column_under_the_row() {
        // fixed 10 + 5 + gaps 6 + mins 20 + 30 = 71 > 60, but 10 + 5 + 4 + 20 = 39 fits.
        let text = render(&columns(), &[row("sci-000001")], &at(60), None, &plain());
        let lines: Vec<&str> = text.lines().collect();
        let detail = lines
            .iter()
            .position(|l| l.trim_start().starts_with("next:"))
            .unwrap();
        assert!(detail > 0, "{text}");
        assert!(lines[detail].starts_with("        next:   alpha"), "{text}");
        for line in &lines {
            assert!(visible_width(line) <= 60, "{line:?}");
        }
    }

    #[test]
    fn the_moved_columns_header_leaves_with_it() {
        let layout = Layout {
            width: Some(60),
            headers: true,
        };
        let text = render(&columns(), &[row("sci-000001")], &layout, None, &plain());
        let header = text.lines().next().unwrap();
        assert!(
            header.contains("title") && !header.contains("next"),
            "{text}"
        );
    }

    #[test]
    fn narrower_still_renders_unwrapped_and_whole() {
        let text = render(&columns(), &[row("sci-000001")], &at(30), None, &plain());
        assert_eq!(text.lines().count(), 1, "{text}");
        assert_eq!(text.matches("omega").count(), 2, "{text}");
    }

    #[test]
    fn no_width_puts_every_row_on_one_line_with_no_caps() {
        let layout = Layout::default();
        let text = render(
            &columns(),
            &[row("a-000001"), row("b-000002")],
            &layout,
            None,
            &plain(),
        );
        assert_eq!(text.lines().count(), 2, "{text}");
        assert!(
            text.lines().all(|l| l.matches("omega").count() == 2),
            "{text}"
        );
    }

    #[test]
    fn headers_show_only_when_asked_and_never_on_an_empty_table() {
        let layout = Layout {
            width: Some(200),
            headers: true,
        };
        let text = render(&columns(), &[row("sci-000001")], &layout, None, &plain());
        assert!(text.starts_with("id"), "{text}");
        assert!(text.lines().next().unwrap().contains("status"), "{text}");
        assert_eq!(render(&columns(), &[], &layout, None, &plain()), "");
    }

    #[test]
    fn shared_widths_line_up_sections_with_different_content() {
        let a = [Row::new(vec![
            "sci-000001".into(),
            "todo".into(),
            "x".into(),
            "y".into(),
        ])];
        let b = [Row::new(vec![
            "sci-000002".into(),
            "doing".into(),
            "x".into(),
            "y".into(),
        ])];
        let widths = shared_widths(&columns(), &[&a, &b], false);
        let one = render(&columns(), &a, &at(100), Some(&widths), &plain());
        let two = render(&columns(), &b, &at(100), Some(&widths), &plain());
        assert!(one.contains("sci-000001") && one.contains('x'), "{one}");
        assert!(two.contains("sci-000002") && two.contains('x'), "{two}");
        assert_eq!(one.find('x'), two.find('x'), "{one}{two}");
        let piped_one = render(&columns(), &a, &Layout::default(), Some(&widths), &plain());
        let piped_two = render(&columns(), &b, &Layout::default(), Some(&widths), &plain());
        assert_eq!(
            piped_one.find('x'),
            piped_two.find('x'),
            "{piped_one}{piped_two}"
        );
    }

    #[test]
    fn painted_cells_keep_their_alignment() {
        let painter = colored();
        let paint = |s: &str| painter.paint(crate::style::Style::Chrome, s);
        let rows = [
            Row::new(vec![
                paint("sci-000001"),
                "doing".into(),
                paint(LONG),
                paint(LONG),
            ]),
            Row::new(vec![
                paint("sci-2"),
                "todo".into(),
                paint(LONG),
                paint(LONG),
            ]),
        ];
        let text = render(&columns(), &rows, &at(100), None, &painter);
        let plain_text = render(
            &columns(),
            &[
                Row::new(vec![
                    "sci-000001".into(),
                    "doing".into(),
                    LONG.into(),
                    LONG.into(),
                ]),
                Row::new(vec![
                    "sci-2".into(),
                    "todo".into(),
                    LONG.into(),
                    LONG.into(),
                ]),
            ],
            &at(100),
            None,
            &plain(),
        );
        assert!(text.contains("\x1b["), "{text:?}");
        assert!(
            plain_text.contains("sci-000001") && plain_text.contains("alpha"),
            "{plain_text}"
        );
        assert_eq!(strip(&text), plain_text);
        for line in text.lines() {
            assert!(visible_width(line) <= 100, "{line:?}");
        }
    }

    #[test]
    fn leading_id_padding_keeps_wrapped_rows_and_their_details_separate() {
        let columns = [Column::fixed("id"), Column::wrap("title", 20, None)];
        for painter in [plain(), colored()] {
            let mut rows = vec![];
            for (id, next) in [
                ("  sci-000001", "first next"),
                ("  sci-000002", "second next"),
            ] {
                let mut row = Row::new(vec![
                    format!("  {}", painter.paint(Style::Chrome, id.trim())),
                    LONG.into(),
                ]);
                row.details.push(("next", Detail::Wrap(next.into())));
                rows.push(row);
            }
            let text = render(&columns, &rows, &at(40), None, &painter);
            let visible = strip(&text);
            let first = visible.find("  sci-000001").unwrap();
            let first_next = visible.find("next:   first next").unwrap();
            let second = visible.find("  sci-000002").unwrap();
            let second_next = visible.find("next:   second next").unwrap();
            assert!(
                first < first_next && first_next < second && second < second_next,
                "{text}"
            );
            assert_eq!(visible.matches("omega").count(), 2, "{text}");
            assert!(
                visible.lines().all(|line| visible_width(line) <= 40),
                "{text}"
            );
        }
    }

    #[test]
    fn painted_cells_and_details_have_no_visible_trailing_whitespace() {
        let columns = [Column::fixed("id"), Column::wrap("title", 20, None)];
        for layout in [Layout::default(), at(40)] {
            for painter in [plain(), colored()] {
                let paint = |text: &str| painter.paint(Style::Chrome, text);
                let mut row = Row::new(vec!["sci-000001".into(), paint("title  ")]);
                row.details = vec![
                    ("empty", Detail::Wrap(String::new())),
                    ("note", Detail::Wrap(paint("text  "))),
                    ("long", Detail::Wrap(paint(&format!("{LONG}  ")))),
                ];
                let text = render(&columns, &[row], &layout, None, &painter);
                let visible = strip(&text);
                assert!(
                    visible.contains("title") && visible.contains("text"),
                    "{text:?}"
                );
                assert!(visible.contains("empty:"), "{text:?}");
                assert!(visible.contains("omega"), "{text:?}");
                for line in visible.lines() {
                    assert_eq!(line, line.trim_end(), "{layout:?}: {text:?}");
                }
                if painter.enabled() {
                    assert!(
                        text.contains("\x1b[2m") && text.contains("\x1b[0m"),
                        "{text:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn wide_characters_count_by_display_width() {
        let title = "漢字のタイトル ".repeat(8);
        let rows = [Row::new(vec![
            "sci-000001".into(),
            "doing".into(),
            title.clone(),
            title,
        ])];
        let text = render(&columns(), &rows, &at(100), None, &plain());
        assert!(
            text.contains("sci-000001") && text.contains("漢字"),
            "{text}"
        );
        for line in text.lines() {
            assert!(visible_width(line) <= 100, "{line:?}");
        }
    }

    #[test]
    fn columns_overrides_the_terminal_and_validates_input() {
        assert_eq!(wrap_width(Some("80"), Some(120)).unwrap(), Some(80));
        assert_eq!(wrap_width(None, Some(120)).unwrap(), Some(120));
        assert_eq!(wrap_width(None, None).unwrap(), None);
        assert!(wrap_width(Some("wide"), None).is_err());
        assert!(wrap_width(Some("0"), None).is_err());
    }

    #[test]
    fn empty_fixed_columns_use_one_content_cell() {
        let cols = [
            Column::fixed("id"),
            Column::fixed("work"),
            Column::wrap("title", 20, None),
        ];
        let natural = [1, 0, 20];
        let kept = [0, 1, 2];
        assert!(!fits(&cols, &natural, &kept, 25));
        assert!(fits(&cols, &natural, &kept, 26));
        assert_eq!(mode(&cols, &natural, Some(25)), Mode::Unwrapped);
        assert_eq!(mode(&cols, &natural, Some(26)), Mode::Table);

        let rows = [Row::new(vec!["x".into(), String::new(), LONG.into()])];
        let unwrapped = render(&cols, &rows, &at(25), None, &plain());
        assert_eq!(unwrapped.lines().count(), 1, "{unwrapped}");
        let wrapped = render(&cols, &rows, &at(26), None, &plain());
        assert!(wrapped.lines().count() > 1, "{wrapped}");
        assert!(
            wrapped.lines().all(|line| visible_width(line) <= 26),
            "{wrapped}"
        );

        // Shared widths (`Some(0)` on empty fixed column) and headers off/on:
        let shared = shared_widths(&cols, &[&rows], false);
        assert_eq!(shared.0, vec![Some(1), Some(0), None]);
        let shared_25 = render(&cols, &rows, &at(25), Some(&shared), &plain());
        assert_eq!(shared_25.lines().count(), 1, "{shared_25}");
        let shared_26 = render(&cols, &rows, &at(26), Some(&shared), &plain());
        assert!(shared_26.lines().count() > 1, "{shared_26}");
        assert!(
            shared_26.lines().all(|line| visible_width(line) <= 26),
            "{shared_26}"
        );

        let headed_layout = Layout {
            width: Some(31),
            headers: true,
        };
        let shared_headed = shared_widths(&cols, &[&rows], true);
        let headed = render(&cols, &rows, &headed_layout, Some(&shared_headed), &plain());
        assert!(headed.lines().count() > 2, "{headed}");
        assert!(
            headed.lines().all(|line| visible_width(line) <= 31),
            "{headed}"
        );

        // Multiple all-empty fixed columns: 1 + 1 + 1 + 20 + 3*2 = 29.
        let multi_cols = [
            Column::fixed("id"),
            Column::fixed("work"),
            Column::fixed("||"),
            Column::wrap("title", 20, None),
        ];
        let multi_rows = [Row::new(vec![
            "x".into(),
            String::new(),
            String::new(),
            LONG.into(),
        ])];
        assert!(!fits(&multi_cols, &[1, 0, 0, 20], &[0, 1, 2, 3], 28));
        assert!(fits(&multi_cols, &[1, 0, 0, 20], &[0, 1, 2, 3], 29));
        let multi_28 = render(&multi_cols, &multi_rows, &at(28), None, &plain());
        assert_eq!(multi_28.lines().count(), 1, "{multi_28}");
        let multi_29 = render(&multi_cols, &multi_rows, &at(29), None, &plain());
        assert!(multi_29.lines().count() > 1, "{multi_29}");
        assert!(
            multi_29.lines().all(|line| visible_width(line) <= 29),
            "{multi_29}"
        );
    }

    #[test]
    fn visible_width_skips_osc_bel_and_st() {
        assert_eq!(
            visible_width("\x1b]66;s=2:n=5:d=8:w=5:v=2;Tag sema\x07"),
            10
        );
        assert_eq!(visible_width("\x1b]66;s=2;ab\x1b\\"), 4);
        assert_eq!(
            visible_width("\x1b[1m\x1b]66;s=2:n=3:d=4:w=3:v=2;Tag \x07\x1b[0m x"),
            8
        );
        assert_eq!(visible_width("\x1b]8;;https://x\x07link\x1b]8;;\x07"), 4);
        assert_eq!(visible_width("\x1b]0;title\x1b\\ok"), 2);
    }

    #[test]
    fn a_sized_cell_pads_by_the_cells_it_draws() {
        let sized = "\x1b]66;n=3:d=4:w=3:v=2;grai\x07\x1b]66;n=3:d=4:w=1:v=2;n\x07";
        let columns = [Column::fixed("name"), Column::right("n")];
        let rows = [
            Row::new(vec!["yabridge".into(), "1".into()]),
            Row::new(vec![colored().paint(Style::Chrome, sized), "22".into()]),
        ];
        let layout = Layout {
            width: None,
            headers: false,
        };
        let text = render(&columns, &rows, &layout, None, &colored());
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(visible_width(lines[0]), visible_width(lines[1]), "{text:?}");
        assert!(
            lines[1].contains(sized),
            "the runs come back whole: {text:?}"
        );
        assert!(
            !text
                .chars()
                .any(|c| ('\u{F0000}'..='\u{FFFFD}').contains(&c)),
            "no placeholder survives: {text:?}"
        );
    }

    #[test]
    fn trim_visible_end_keeps_osc_intact() {
        let scaled = "\x1b]66;s=2:n=5:d=8:w=5:v=2;Tag sema\x07";
        assert_eq!(trim_visible_end(&format!("{scaled}   ")), scaled);
        assert_eq!(
            trim_visible_end(&format!("ab{scaled}\x1b[0m  ")),
            format!("ab{scaled}\x1b[0m")
        );
        assert_eq!(trim_visible_end("ab  \x1b]8;;\x07"), "ab\x1b]8;;\x07");
    }
}
