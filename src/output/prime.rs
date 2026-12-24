//! Session-prime overview renderer.

use crate::present;
use crate::style::{Painter, Style};

use super::activity::{event_counts, recent_line};
use super::contract::{DateColumn, GoalWork, PrimeOut, TaskSummary, TreeLayout};
use super::parked::parked_table;
use super::project::count_columns;
use super::tables::{
    Marks, TreeRender, TypeColumn, collect_tree_goal_work, halt_line, is_grouped_root, lane_table,
    render_goal_legend, task_columns, task_row, tree_rows, ungrouped_heading,
};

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

pub(super) fn render(o: &PrimeOut, painter: &Painter, layout: &crate::table::Layout) -> String {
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
                &mut rails,
                None,
                false,
                &mut root_goal_headings,
                &TreeRender {
                    painter,
                    marks,
                    width: layout.width,
                    layout: TreeLayout::Ordinary,
                },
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
    let projects = o
        .projects
        .iter()
        .map(|prefix| project(prefix))
        .collect::<Vec<_>>()
        .join(", ");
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
        rendered.push_str(&format!(
            "\n{}\n",
            painter.paint(Style::Emphasis, "recent:")
        ));
        for row in &o.recent {
            rendered.push_str(&prime_recent_line(
                row,
                &o.project_colors,
                painter,
                layout.width.unwrap_or(crate::show_text::MEASURE),
            ));
            rendered.push('\n');
        }
    }
    if let Some(legend) = render_goal_legend(&displayed_works, true, painter, layout) {
        rendered.push('\n');
        rendered.push_str(&legend);
    }
    rendered
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Status;
    use crate::output::tables::tests::{Kind, hnode, line_with, plain, row};
    use crate::output::{Counts, Format, ListOut, Output, TreeNode};
    use crate::style::ColorMode;

    fn empty_prime() -> PrimeOut {
        PrimeOut {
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
            top_projects: None,
            focus: None,
            sample: None,
            tasks: vec![leaf.clone()],
            halts: vec![],
            warnings: vec![],
            date: DateColumn::Updated,
            sections: None,
        });
        let list_text = super::super::pretty::pretty(&list_out, &plain(), &headed);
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
            super::super::pretty::pretty(
                &Output::Tree(crate::output::TreeOut {
                    focus: None,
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
            focus: None,
            layout: TreeLayout::Ordinary,
            nodes: vec![TreeNode {
                summary: leaf.clone(),
                children: vec![],
            }],
            warnings: vec![],
        });
        let tree_text = super::super::pretty::pretty(&tree_out, &plain(), &headed);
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
        prime_lane.goal_work = Some(GoalWork {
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
        let prime_text =
            super::super::pretty::pretty(&Output::Prime(Box::new(p)), &plain(), &headed);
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
        let lanes_text = super::super::pretty::pretty(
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
            let prime_rendered = super::super::pretty::pretty(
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
            let lanes_rendered = super::super::pretty::pretty(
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

        let rendered = super::super::pretty::pretty(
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
            focus: None,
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
        let d3_rendered =
            super::super::pretty::pretty(&d3_tree, &painter, &crate::table::Layout::default());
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
        lane.goal_work = Some(GoalWork {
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
        let lanes = super::super::pretty::pretty(
            &Output::Lanes(crate::output::LanesOut {
                lanes: vec![lane_row.clone()],
                warnings: vec![],
            }),
            &plain(),
            &layout,
        );
        let mut prime = empty_prime();
        prime.lanes = vec![lane_row];
        let prime =
            super::super::pretty::pretty(&Output::Prime(Box::new(prime)), &plain(), &layout);
        for text in [lanes, prime] {
            let (heading, heading_line) = line_with(&text, "Vocabulary and presentation");
            let (row, row_line) = line_with(&text, "xx-00000a");
            assert_eq!(row, heading + 1, "{text}");
            assert!(!heading_line.contains("xx-00000a"), "{heading_line}");
            assert!(row_line.contains("empty"), "{row_line}");
        }
    }
}
