//! Frontier and dependency-tree renderers.

use crate::palette::Rgb;
use crate::present;
use crate::style::Painter;

use super::contract::{
    ActionKind, DependencyTreeNode, DependencyTreeOut, DependencyTreeState, FrontierEdgeKind,
    FrontierEvidence, FrontierOut,
};
use super::tables::{TreeGuides, tree_guides};

pub(super) fn frontier(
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

pub(super) fn dependency_tree(
    o: &DependencyTreeOut,
    painter: &Painter,
    layout: &crate::table::Layout,
) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::tables::tests::{line_with, plain};
    use crate::output::{Format, Output};
    use crate::style::ColorMode;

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
        let text = frontier(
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

        let rendered =
            super::super::pretty::pretty(&tree, &plain(), &crate::table::Layout::default());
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
        let colored =
            super::super::pretty::pretty(&tree, &painter, &crate::table::Layout::default());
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
            let rendered = super::super::pretty::pretty(&tree, &painter, &layout);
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
        let piped = super::super::pretty::pretty(&tree, &plain(), &crate::table::Layout::default());
        assert_eq!(piped.lines().count(), 4, "{piped}");
    }
}
