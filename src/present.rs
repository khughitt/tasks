//! The look of each task field, decided once (docs/pretty-output.md). Views ask this module
//! for a field's text and role, then pad and paint the result; none of them names a
//! field's role itself, so a field reads the same in every view.

use crate::model::{Complexity, Process, Size, Status};
use crate::output::ClaimInfo;
use crate::palette::Rgb;
use crate::style::{Activity, Painter, Style, When};

/// A field's text and the role it paints in. Pad the text first, paint last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Option<Style>,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            style: None,
        }
    }

    fn styled(text: impl Into<String>, style: Style) -> Span {
        Span {
            text: text.into(),
            style: Some(style),
        }
    }

    /// Left-aligned to `width` visible columns, before painting.
    pub fn left(self, width: usize) -> Span {
        Span {
            text: format!("{:<width$}", self.text),
            ..self
        }
    }

    pub fn paint(&self, painter: &Painter) -> String {
        match self.style {
            Some(style) => painter.paint(style, &self.text),
            None => self.text.clone(),
        }
    }
}

/// A task id, wherever it appears: the shade of its project's colour when it has one,
/// else chrome.
pub fn id(id: &str, project: Option<Rgb>) -> Span {
    Span::styled(id, project.map_or(Style::Chrome, Style::Id))
}

/// A goal id: bold, in its project's fixed id shade when assigned, else bold alone.
pub fn goal_id(id: &str, project: Option<Rgb>) -> Span {
    Span::styled(id, Style::GoalId(project))
}

/// One tree connector segment painted at its column depth.
pub fn tree_guide(segment: &str, project: Option<Rgb>, depth: usize) -> Span {
    Span::styled(
        segment,
        Style::TreeGuide {
            color: project,
            depth,
        },
    )
}

/// Compact `work` cell for a goal row (`4/7`, `4/7 +3`, `-`, `- ?1`, `- +3 ?1`, etc.).
pub fn goal_work(work: &crate::output::GoalWork) -> Span {
    let mut text = if work.pieces.total == 0 {
        "-".to_string()
    } else {
        format!("{}/{}", work.pieces.done, work.pieces.total)
    };
    if work.pieces.ideas > 0 {
        text.push_str(&format!(" +{}", work.pieces.ideas));
    }
    if work.unresolved_pieces > 0 {
        text.push_str(&format!(" ?{}", work.unresolved_pieces));
    }
    Span::plain(text)
}

/// The review prefix of an id cell: marked, reserved, or absent.
pub fn review_mark(needs_review: bool, reserved: bool) -> Span {
    let text = match (reserved, needs_review) {
        (false, _) => "",
        (true, true) => "* ",
        (true, false) => "  ",
    };
    Span {
        text: text.into(),
        style: needs_review.then_some(Style::Emphasis),
    }
}

/// A title in a row: the project's color when it has one (modulated by `activity` when
/// supplied), else plain.
pub fn title(title: &str, project: Option<Rgb>, activity: Option<Activity>) -> Span {
    Span {
        text: title.into(),
        style: project.map(|color| match activity {
            Some(activity) => Style::Title { color, activity },
            None => Style::Project(color),
        }),
    }
}

/// Text shown as a heading: bold, in the project's color when it has one.
pub fn heading(text: &str, project: Option<Rgb>) -> Span {
    Span::styled(text, Style::Heading(project))
}

/// A project prefix: its color when assigned, else dim.
pub fn project(prefix: &str, color: Option<Rgb>) -> Span {
    Span::styled(prefix, color.map(Style::Project).unwrap_or(Style::Chrome))
}

/// A `projects` row's prefix: brighter the more recently the project changed when it has
/// a colour and a last change, at the cold end when retired, else as [`project`].
pub fn project_by_activity(
    prefix: &str,
    color: Option<Rgb>,
    last_activity: Option<&str>,
    retired: bool,
) -> Span {
    match (color, last_activity) {
        (Some(color), _) if retired => Span::styled(
            prefix,
            Style::Title {
                color,
                activity: Activity::COLD,
            },
        ),
        (Some(color), Some(at)) => Span::styled(
            prefix,
            Style::ProjectActivity {
                color,
                when: When::On(local_day(at)),
            },
        ),
        _ => project(prefix, color),
    }
}

pub fn status(status: Status) -> Span {
    Span::styled(status.as_str(), Style::Status(status))
}

/// A status that may be unknown: an unresolved dependency, or a park whose record is gone.
pub fn status_of(status: Option<Status>) -> Span {
    match status {
        Some(known) => self::status(known),
        None => Span::styled("?", Style::Chrome),
    }
}

pub fn priority(priority: u8) -> Span {
    Span::styled(format!("P{priority}"), Style::Priority(priority))
}

pub fn size(size: Option<Size>) -> Span {
    Span::plain(size.map(Size::as_str).unwrap_or("-"))
}

pub fn complexity(complexity: Option<Complexity>) -> Span {
    Span::plain(complexity.map(Complexity::as_str).unwrap_or("-"))
}

/// `unset` is what an unassessed task shows: `-` in a column, `unassessed` in `show`.
pub fn process(process: Option<Process>, unset: &str) -> Span {
    Span::plain(process.map(Process::as_str).unwrap_or(unset))
}

pub fn owner(owner: &str) -> Span {
    Span::styled(owner, Style::Chrome)
}

pub fn tag(name: &str, color: Option<Rgb>) -> Span {
    Span::styled(name, color.map_or(Style::Chrome, Style::Identity))
}

/// Comma-separated label spans. Delimiters retain their ordinary Chrome style.
pub fn tags(names: &[String], colors: &crate::tags::Colors) -> Vec<Span> {
    let mut spans = Vec::new();
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(", ", Style::Chrome));
        }
        spans.push(tag(name, colors.get(name).copied()));
    }
    spans
}

/// A validated timestamp or `YYYY-MM-DD` day, shown as the viewer's local calendar day
/// and painted by that day's distance from today, starting from `project`'s title color
/// when it has one.
pub fn date(value: &str, project: Option<Rgb>) -> Span {
    Span::styled(
        crate::time::display_day(value),
        Style::Date {
            when: When::On(local_day(value)),
            project,
        },
    )
}

/// A validated timestamp, shown as the exact stored stamp and painted by its local day's
/// age. The full stamp matters where revalidation compares it: two reads on the same day
/// can differ only in the time.
pub fn stamp(timestamp: &str, project: Option<Rgb>) -> Span {
    Span::styled(
        timestamp,
        Style::Date {
            when: When::On(local_day(timestamp)),
            project,
        },
    )
}

fn local_day(value: &str) -> ::time::Date {
    crate::time::local_day(value)
        .expect("records carry validated dates, and this platform reports local offsets")
}

/// The due column's `now`, which names no date.
pub fn today(project: Option<Rgb>) -> Span {
    Span::styled(
        "now",
        Style::Date {
            when: When::Today,
            project,
        },
    )
}

/// `<owner> [<session>]`, with ` stale` or ` unverifiable: <why>` inside the brackets
/// when the claim is not plainly live.
fn identity(text: &str, color: Option<Rgb>) -> Span {
    match color {
        Some(color) => Span::styled(text, Style::Identity(color)),
        None => Span::styled(text, Style::Chrome),
    }
}

pub fn agent(label: &str) -> Vec<Span> {
    if let Some((harness, model_label)) = label.split_once('/') {
        let raw = model_label
            .split_once('@')
            .map_or(model_label, |(model, _)| model);
        vec![
            identity(harness, crate::hq_palette::harness(harness)),
            Span::plain("/"),
            identity(model_label, crate::hq_palette::model(raw)),
        ]
    } else {
        vec![identity(label, crate::hq_palette::harness(label))]
    }
}

pub fn model(label: &str) -> Span {
    let raw = label.split_once('@').map_or(label, |(model, _)| model);
    identity(label, crate::hq_palette::model(raw))
}

fn claim_harness(claim: &ClaimInfo) -> Option<Rgb> {
    claim
        .root_session
        .as_deref()
        .unwrap_or(&claim.session)
        .split_once(':')
        .and_then(|(harness, _)| crate::hq_palette::harness(harness))
}

pub fn claim_session(claim: &ClaimInfo) -> Span {
    identity(&claim.session, claim_harness(claim))
}

pub fn claim(claim: &ClaimInfo) -> Span {
    let state = match (&claim.unverified, claim.live) {
        (Some(why), _) => format!(" unverifiable: {why}"),
        (None, true) => String::new(),
        (None, false) => " stale".into(),
    };
    let text = format!("{} [{}{state}]", claim.owner, claim.session);
    identity(&text, claim_harness(claim))
}

/// A status count, dimmed at zero whatever its status: a red `0` under `blocked` reads
/// as an alarm.
pub fn count(status: Status, value: usize) -> Span {
    let style = if value == 0 {
        Style::Chrome
    } else {
        Style::Status(status)
    };
    Span::styled(value.to_string(), style)
}

/// `── name ` in the heading role, then a dim rule out to `width` (show layout).
pub fn rule(name: &str, painter: &Painter, width: usize) -> String {
    let head = format!("── {name} ");
    let fill = width.saturating_sub(head.chars().count());
    let mut line = heading(&head, None).paint(painter);
    if fill > 0 {
        line.push_str(&painter.paint(Style::Chrome, &"─".repeat(fill)));
    }
    line.push('\n');
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_carry_their_roles() {
        assert_eq!(id("xx-000001", None).style, Some(Style::Chrome));
        let rgb = Rgb { r: 1, g: 2, b: 3 };
        assert_eq!(id("xx-000001", Some(rgb)).style, Some(Style::Id(rgb)));
        assert_eq!(goal_id("xx-000001", None).style, Some(Style::GoalId(None)));
        assert_eq!(
            goal_id("xx-000001", Some(rgb)).style,
            Some(Style::GoalId(Some(rgb)))
        );
        assert_eq!(
            tree_guide("├─ ", Some(rgb), 2).style,
            Some(Style::TreeGuide {
                color: Some(rgb),
                depth: 2,
            })
        );
        assert_eq!(title("T", Some(rgb), None).style, Some(Style::Project(rgb)));
        assert_eq!(
            title("T", Some(rgb), Some(crate::style::Activity(128))).style,
            Some(Style::Title {
                color: rgb,
                activity: crate::style::Activity(128),
            })
        );
        assert_eq!(
            title("T", None, Some(crate::style::Activity::HOT)),
            Span::plain("T")
        );
        assert_eq!(owner("me").style, Some(Style::Chrome));
        assert_eq!(
            status(Status::Doing).style,
            Some(Style::Status(Status::Doing))
        );
        assert_eq!(status_of(None), Span::styled("?", Style::Chrome));
        assert_eq!(priority(1), Span::styled("P1", Style::Priority(1)));
        assert_eq!(size(None), Span::plain("-"));
        assert_eq!(complexity(Some(Complexity::Low)), Span::plain("low"));
        assert_eq!(process(None, "unassessed"), Span::plain("unassessed"));
        assert_eq!(process(Some(Process::Direct), "-"), Span::plain("direct"));
        assert_eq!(
            tags(&["a".into(), "b".into()], &crate::tags::Colors::new()),
            vec![
                Span::styled("a", Style::Chrome),
                Span::styled(", ", Style::Chrome),
                Span::styled("b", Style::Chrome),
            ]
        );
        assert_eq!(
            today(None),
            Span::styled(
                "now",
                Style::Date {
                    when: When::Today,
                    project: None
                }
            )
        );
        assert_eq!(title("T", None, None), Span::plain("T"));
        assert_eq!(project("xx", None).style, Some(Style::Chrome));
        assert_eq!(count(Status::Blocked, 0).style, Some(Style::Chrome));
        assert_eq!(
            count(Status::Blocked, 2).style,
            Some(Style::Status(Status::Blocked))
        );
    }

    #[test]
    fn a_date_shows_the_day_and_paints_by_it_and_its_project() {
        let teal = Rgb::parse_hex("#2a9d8f");
        let stamp = "2026-09-25T12:00:00Z";
        let span = date(stamp, teal);
        let day = crate::time::local_day(stamp).unwrap();
        assert_eq!(span.text, day.to_string());
        assert_eq!(
            span.style,
            Some(Style::Date {
                when: When::On(day),
                project: teal
            })
        );
        assert_eq!(date("2026-09-25", None).text, "2026-09-25");
    }

    #[test]
    fn a_stamp_shows_the_exact_timestamp_and_paints_by_its_day() {
        let timestamp = "2026-09-25T12:00:00Z";
        let span = stamp(timestamp, None);
        assert_eq!(span.text, timestamp);
        let day = crate::time::local_day(timestamp).unwrap();
        assert_eq!(
            span.style,
            Some(Style::Date {
                when: When::On(day),
                project: None
            })
        );
    }

    #[test]
    fn left_pads_before_painting() {
        assert_eq!(id("ab", None).left(4).text, "ab  ");
    }

    #[test]
    fn claim_carries_state_and_unverifiable_reason() {
        let base = |live: bool, unverified: Option<&str>| ClaimInfo {
            owner: "someone".into(),
            session: "sandboxed".into(),
            root_session: None,
            host: "h".into(),
            pid: Some(7),
            worktree: "/elsewhere".into(),
            started: "2026-01-01T00:00:00Z".into(),
            seen: "2026-01-01T00:00:00Z".into(),
            live,
            unverified: unverified.map(Into::into),
            holds: vec![],
        };
        assert_eq!(
            claim(&base(true, None)),
            Span::styled("someone [sandboxed]", Style::Chrome)
        );
        assert_eq!(
            claim(&base(false, None)),
            Span::styled("someone [sandboxed stale]", Style::Chrome)
        );
        assert_eq!(
            claim(&base(true, Some("recorded in another PID view"))),
            Span::styled(
                "someone [sandboxed unverifiable: recorded in another PID view]",
                Style::Chrome
            )
        );
    }

    /// Current contract (docs/task-model.md): the views ask this module, so a field cannot look different in two
    /// of them. Test code is exempt.
    #[test]
    fn field_roles_are_built_only_here() {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let output_dir = src_dir.join("output");
        let mut files = Vec::new();
        fn collect_rs(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let mut entries: Vec<_> = std::fs::read_dir(dir)
                .unwrap_or_else(|err| panic!("read {}: {err}", dir.display()))
                .map(|entry| entry.expect("dir entry").path())
                .collect();
            entries.sort();
            for path in entries {
                if path.is_dir() {
                    collect_rs(&path, out);
                } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }
        collect_rs(&output_dir, &mut files);
        for required in [
            "output/mod.rs",
            "output/pretty.rs",
            "output/tables.rs",
            "output/links.rs",
        ] {
            assert!(
                files.iter().any(|path| path.ends_with(required)),
                "expected {required} under {}, got {files:?}",
                output_dir.display()
            );
        }
        files.push(src_dir.join("blockers_text.rs"));
        files.push(src_dir.join("show_text.rs"));

        for path in files {
            let file = path.strip_prefix(&src_dir).unwrap_or(&path).display();
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
            let code = text.split("#[cfg(test)]").next().unwrap();
            for role in [
                "Style::Status(",
                "Style::Priority(",
                "Style::Date(",
                "Style::Project(",
                "Style::ProjectActivity",
                "Style::Id(",
                "Style::GoalId(",
                "Style::TreeGuide",
                "Style::Title",
            ] {
                assert!(
                    !code.contains(role),
                    "{file} builds {role} itself; ask present instead"
                );
            }
        }
    }
    #[test]
    fn a_projects_prefix_warms_with_change_and_stays_cold_once_retired() {
        let teal = Rgb {
            r: 42,
            g: 157,
            b: 143,
        };
        let at = "2026-09-06T10:00:00Z";
        assert_eq!(
            project_by_activity("p", Some(teal), Some(at), false).style,
            Some(Style::ProjectActivity {
                color: teal,
                when: When::On(local_day(at)),
            })
        );
        assert_eq!(
            project_by_activity("p", Some(teal), Some(at), true).style,
            Some(Style::Title {
                color: teal,
                activity: Activity::COLD,
            })
        );
        assert_eq!(
            project_by_activity("p", Some(teal), None, false).style,
            Some(Style::Project(teal))
        );
        assert_eq!(
            project_by_activity("p", None, Some(at), true).style,
            Some(Style::Chrome)
        );
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    use crate::output::Format;
    use crate::style::ColorMode;

    #[test]
    fn named_agent_parts_follow_the_hq_harness_and_model_colors() {
        let painter = Painter::new(ColorMode::Always, Format::Pretty, false);
        let spans = agent("codex/gpt-6.1-sol@high");
        let rendered: String = spans.iter().map(|span| span.paint(&painter)).collect();
        assert!(rendered.contains("\x1b[38;2;75;153;215mcodex\x1b[0m"));
        assert!(rendered.contains("\x1b[38;2;62;157;202mgpt-6.1-sol@high\x1b[0m"));
        assert_eq!(agent("person")[0].text, "person");
    }
}
