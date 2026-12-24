//! Parked and quiet-park table renderers.

use crate::present;
use crate::style::{Painter, Style};

use super::contract::{ParkedOut, ParkedRow};
use super::tables::{append_actions, displayed, project_sections_table, stop_text};

pub(super) fn render(o: &ParkedOut, painter: &Painter, layout: &crate::table::Layout) -> String {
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
    append_actions(
        &mut rendered,
        shown
            .into_iter()
            .map(|row| (row.id.as_str(), row.actions.as_deref())),
        painter,
        layout,
    );
    rendered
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

fn format_park_wait(wait: &crate::park_wait::ParkWait) -> String {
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

pub(super) fn parked_table(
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

pub(super) fn quiet_table(
    rows: &[ParkedRow],
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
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
            // The park's own pins are already listed above.
            for blocked in row.readiness.iter().flat_map(|readiness| {
                readiness.rows.iter().filter(|row| {
                    row.status.blocks()
                        && row.check != crate::quiet_job::CheckKind::ParkPin
                        && row.alternative().is_none()
                })
            }) {
                // One line says an undeclared park cannot run; its unknown inputs add none.
                if blocked.reason == "no_declaration" {
                    continue;
                }
                let shown = match blocked.reason {
                    "undeclared" => "undeclared".to_string(),
                    _ => blocked.describe(),
                };
                built.details.push(("job", Detail::Wrap(shown)));
            }
            built
        })
        .collect();
    crate::table::render(&columns, &built, layout, None, painter)
}

/// `quiet-check`: one line per row, then the declared checks tasks leaves to the caller.
pub(super) fn readiness_table(
    readiness: &crate::quiet_job::Readiness,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
    use crate::table::{Column, Row};
    let columns = [
        Column::fixed("check"),
        Column::fixed("status"),
        Column::fixed("reason"),
        Column::wrap("detail", 40, None),
    ];
    let rows = readiness.rows.iter().map(|row| {
        Row::new(vec![
            row.check.as_str().into(),
            row.status.as_str().into(),
            row.reason.into(),
            match row.alternative() {
                Some(name) => format!("{} [alternative {name}]", row.detail),
                None => row.detail.clone(),
            },
        ])
    });
    let left = readiness.not_answered.iter().map(|left| {
        Row::new(vec![
            left.check.as_str().into(),
            "not answered".into(),
            left.reason.into(),
            format!("{}: tasks runs no declared command", left.name),
        ])
    });
    let built: Vec<Row> = rows.chain(left).collect();
    crate::table::render(&columns, &built, layout, None, painter)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::ParkInfo;
    use crate::output::tables::tests::{long_row, plain};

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
}
