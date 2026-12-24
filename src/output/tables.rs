//! Shared table, tree, lane, and cross-view formatting primitives.

use crate::lanes::{Causes, LaneRow, LaneState};
use crate::palette::Rgb;
use crate::present;
use crate::style::{Painter, Role, Style};

use super::contract::{
    DateColumn, GoalWork, HaltRow, ProjectSection, RankEvidence, TaskSummary, TreeLayout, TreeNode,
    TreeOut,
};

pub(super) fn collect_tree_goal_work<'a>(nodes: &'a [TreeNode], out: &mut Vec<&'a GoalWork>) {
    for node in nodes {
        if let Some(work) = &node.summary.goal_work {
            out.push(work);
        }
        collect_tree_goal_work(&node.children, out);
    }
}

pub(super) fn is_grouped_root(node: &TreeNode) -> bool {
    node.summary.goal && node.summary.parent.is_none()
}

pub(super) fn ungrouped_heading(
    marks: Marks,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    let heading = crate::table::Heading {
        prefix: present::review_mark(false, marks.review).text,
        title: "Ungrouped tasks:".into(),
        role: Role::LaneHeading,
        color: None,
        rail: String::new(),
    };
    crate::table::heading_lines(&heading, marks.leading_type_width(), layout.width, painter)
}

pub(super) fn render_goal_legend(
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

pub(super) fn halt_line(halts: &[HaltRow]) -> String {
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

pub(super) fn append_actions<'a>(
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

/// What a parked row waits on, as `describe_stop` writes it.
pub(super) fn stop_text(park: &crate::output::ParkInfo) -> String {
    crate::claims::describe_stop(
        park.waiting_on,
        park.reason,
        park.conditions.as_ref(),
        park.minutes,
        &park.pins,
    )
}

/// One row per lane: id, priority, title, then its state with the pick or its main
/// cause (docs/user-guide.md). `detail` adds the guidance and the active claims under each
/// row, as `tasks lanes` prints them; `prime` leaves them out.
pub(super) fn lane_table(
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
pub(super) struct Marks {
    /// The `* ` prefix on the id cell (docs/user-guide.md).
    pub(super) review: bool,
    /// The `||` column.
    pub(super) parallel: bool,
    pub(super) kind: Option<TypeColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeColumn {
    Leading,
    Labeled,
}

impl Marks {
    pub(super) fn of(rows: &[TaskSummary]) -> Marks {
        Marks {
            review: rows.iter().any(|row| row.needs_review),
            parallel: any_parallel(rows),
            kind: any_type(rows).then_some(TypeColumn::Labeled),
        }
    }

    pub(super) fn of_tree(nodes: &[TreeNode], kind: TypeColumn) -> Marks {
        Marks {
            review: any_needs_review_tree(nodes),
            parallel: any_parallel_tree(nodes),
            kind: any_type_tree(nodes).then_some(kind),
        }
    }

    pub(super) fn or(self, other: Marks) -> Marks {
        Marks {
            review: self.review || other.review,
            parallel: self.parallel || other.parallel,
            kind: self.kind.or(other.kind),
        }
    }

    pub(super) fn leading_type_width(self) -> usize {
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

pub(super) fn task_columns(marks: Marks, show_work: bool) -> Vec<crate::table::Column> {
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

pub(super) fn task_row(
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

pub(super) struct TreeRender<'a> {
    pub(super) painter: &'a Painter,
    pub(super) marks: Marks,
    pub(super) width: Option<usize>,
    pub(super) layout: TreeLayout,
}

/// `rails` holds, per ancestor depth, whether that ancestor has later siblings and the
/// colour of the rail connecting them (its parent's): a lane's rails take the project
/// colour, rails inside a top-level goal's subtree that goal's hue. Headed goals among
/// `nodes` take the recipe's goal turns in display order, counted in `goal_headings`, which
/// a caller rendering sibling roots one at a time shares across them.
pub(super) fn tree_rows(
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

pub(super) fn tree(o: &TreeOut, painter: &Painter, layout: &crate::table::Layout) -> String {
    if o.nodes.is_empty() {
        return String::new();
    }
    let marks = Marks::of_tree(&o.nodes, TypeColumn::Leading);
    let columns = task_columns(marks, true);
    let mut rows = Vec::new();
    let mut ungrouped = Vec::new();
    let render = TreeRender {
        painter,
        marks,
        width: layout.width,
        layout: o.layout,
    };
    let mut root_goal_headings = 0;
    for node in &o.nodes {
        let grouped = match o.layout {
            TreeLayout::Ordinary => is_grouped_root(node),
            // Focus ranks standalone roots alongside goals, just like siblings below them.
            TreeLayout::Filtered => o.focus.is_some() || node.summary.goal || node.summary.lane,
        };
        let section = if grouped { &mut rows } else { &mut ungrouped };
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

/// `--by-project`: each section's heading, then its table, with one blank line between
/// sections and every fixed column sized once across all of them so they line up. A
/// section left without rows (`row_of` gives none) prints nothing.
pub(super) fn project_sections_table(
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
pub(super) fn displayed<'a, T>(rows: &'a [T], sections: Option<&[ProjectSection]>) -> Vec<&'a T> {
    match sections {
        None => rows.iter().collect(),
        Some(sections) => sections
            .iter()
            .flat_map(|section| section.rows.iter().map(|&index| &rows[index]))
            .collect(),
    }
}

pub(super) fn task_table(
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
        && rows
            .first()
            .is_some_and(|row| matches!(row.evidence, Some(RankEvidence::Search(_))));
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
        if let Some(RankEvidence::Search(found)) = &row.evidence {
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
                .push(("score", Detail::Wrap(format!("{:.3}", found.score))));
            rendered.details.push((
                "matched_fields",
                Detail::Wrap(found.matched_fields.join(", ")),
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

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::model::Status;
    use crate::output::{Format, ListOut, Output, ParkInfo, PeriodicInfo};
    use crate::style::ColorMode;

    pub(in super::super) fn row(id: &str, parallel: bool) -> TaskSummary {
        TaskSummary {
            evidence: None,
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

    pub(in super::super) fn plain() -> Painter {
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
            top_projects: None,
            focus: None,
            sample: None,
            tasks: vec![row("forge-0e720e", false), row("nrp-8e8fde", false)],
            halts: vec![],
            warnings: vec![],
            date: DateColumn::Updated,
            sections: None,
        });
        let text = super::super::pretty::pretty(&out, &plain(), &crate::table::Layout::default());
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

    pub(in super::super) fn long_row() -> TaskSummary {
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

    // ---- headings (titles-and-headings spec, Display) ----

    #[derive(Clone, Copy, PartialEq)]
    pub(in super::super) enum Kind {
        Lane,
        Goal,
        Leaf,
    }

    pub(in super::super) fn hnode(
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

    /// Only search evidence shows in the table: it folds the metadata columns up to width
    /// 100, while a focus score leaves the ordinary row alone at any width.
    #[test]
    fn task_table_shows_search_evidence_and_leaves_focus_rows_plain() {
        use crate::output::SearchMatch;

        let table = |evidence: Option<RankEvidence>, width: usize| {
            let mut found = row("sci-000001", false);
            found.evidence = evidence;
            task_table(
                &[found],
                None,
                DateColumn::Updated,
                &Painter::new(ColorMode::Never, Format::Pretty, false),
                &crate::table::Layout {
                    width: Some(width),
                    headers: false,
                },
            )
        };
        let search = || {
            Some(RankEvidence::Search(SearchMatch {
                score: 1.23456,
                matched_fields: vec!["title", "notes"],
            }))
        };
        for width in [100, 101] {
            let found = table(search(), width);
            assert_eq!(found.contains("details"), width == 100, "{found}");
            assert!(found.contains("1.235"), "{found}");
            assert!(found.contains("title, notes"), "{found}");

            let tasks = [crate::hierarchy::tests::task(
                "sci-000001",
                None,
                Status::Todo,
            )];
            let registry = crate::registry::Registry::default();
            let now = crate::time::parse("2026-12-08T12:00:00Z").unwrap();
            let scan = crate::activity::Scan::new(&tasks, &registry, now);
            let mut membership = crate::membership::Membership::new(&registry, &[], &tasks);
            let score = crate::activity::focus::Index::new(&scan)
                .score(&tasks[0], &mut membership)
                .unwrap();
            assert_eq!(
                table(Some(RankEvidence::Focus(score)), width),
                table(None, width)
            );
        }
    }

    fn tree_text(nodes: Vec<TreeNode>, painter: &Painter, width: Option<usize>) -> String {
        tree(
            &TreeOut {
                focus: None,
                layout: TreeLayout::Ordinary,
                nodes,
                warnings: vec![],
            },
            painter,
            &crate::table::Layout {
                width,
                headers: false,
            },
        )
    }

    pub(in super::super) fn line_with<'a>(text: &'a str, needle: &str) -> (usize, &'a str) {
        text.lines()
            .enumerate()
            .find(|(_, line)| line.contains(needle))
            .unwrap_or_else(|| panic!("no line with {needle}:\n{text}"))
    }

    pub(in super::super) fn sized() -> Painter {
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
}
