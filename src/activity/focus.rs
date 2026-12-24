//! Recent attention inferred from distinct stamped sessions in task histories.

use super::{Scan, direct_score, recency};
use crate::error::Result;
use crate::membership::Membership;
use crate::model::{Origin, Status, Task, TaskId};
use std::collections::{BTreeMap, HashMap};
use time::OffsetDateTime;

const SPREAD_WEIGHT: f64 = 0.5;
const EFFORT_WEIGHT: f64 = 0.1;
const COVERAGE: &str = "Stamped sessions include workers. Human initiation is unknown. Unstamped events and note-only sessions add no visits.";

#[derive(serde::Serialize)]
pub(crate) struct Report {
    pub(crate) omitted: usize,
    pub(crate) coverage: &'static str,
}

impl Report {
    pub(crate) fn new(omitted: usize) -> Self {
        Self {
            omitted,
            coverage: COVERAGE,
        }
    }
}

#[derive(serde::Serialize)]
pub(crate) struct TopProjects {
    pub(crate) limit: usize,
    pub(crate) selected: Vec<String>,
    pub(crate) excluded: usize,
    pub(crate) coverage: &'static str,
}

impl TopProjects {
    pub(crate) fn new(limit: usize, selected: Vec<String>, excluded: usize) -> Self {
        Self {
            limit,
            selected,
            excluded,
            coverage: COVERAGE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub(crate) struct ProjectScore {
    pub(crate) score: f64,
    pub(crate) visits: f64,
    pub(crate) sessions: usize,
    pub(crate) unstamped: usize,
}

impl ProjectScore {
    /// Distinct qualifying sessions across a project's tasks, weighted by recency of
    /// each session's first touch (5-day half-life), with no spread or effort term.
    pub(crate) fn of_tasks(tasks: &[Task], now: OffsetDateTime) -> Self {
        let mut pooled = Evidence::default();
        for task in tasks {
            pooled.include(&Evidence::capture_sessions(task, now));
        }
        let visits = pooled
            .first
            .values()
            .fold(0.0, |acc, &at| acc + recency(now, at));
        Self {
            score: visits,
            visits,
            sessions: pooled.first.len(),
            unstamped: pooled.unstamped,
        }
    }
}

/// Deterministic project focus order: highest score first, then canonical prefix A-Z.
pub(crate) fn cmp_project_score(
    a_score: f64,
    a_prefix: &str,
    b_score: f64,
    b_prefix: &str,
) -> std::cmp::Ordering {
    b_score
        .total_cmp(&a_score)
        .then_with(|| a_prefix.cmp(b_prefix))
}

#[derive(Clone, Copy, serde::Serialize)]
pub(crate) struct Score {
    pub(crate) score: f64,
    pub(crate) sessions: usize,
    pub(crate) unstamped: usize,
    pub(crate) unresolved_pieces: usize,
    visits: f64,
    spread: f64,
    effort: f64,
}

// Stable iteration keeps floating-point ties reproducible across commands.
type Sessions = BTreeMap<String, OffsetDateTime>;

#[derive(Default, Clone)]
struct Evidence {
    first: Sessions,
    unstamped: usize,
    effort: f64,
}

impl Evidence {
    fn capture(task: &Task, now: OffsetDateTime, effort: f64) -> Self {
        let mut evidence = Self::capture_sessions(task, now);
        evidence.effort = effort;
        evidence
    }

    fn capture_sessions(task: &Task, now: OffsetDateTime) -> Self {
        let mut evidence = Self::default();
        if task.status == Status::Moved {
            return evidence;
        }
        let creation = task.creation_note_index();
        for (index, note) in task.notes.iter().enumerate() {
            let stamp = note.provenance.as_ref().map(|p| p.harness_session.as_str());
            match note.text.as_str() {
                "started" | "resumed" => {}
                "created"
                    if Some(index) == creation
                        && matches!(note.occurrence.origin, Some(Origin::User | Origin::Mixed))
                        && note
                            .occurrence
                            .origin_session
                            .as_deref()
                            .is_none_or(|source| Some(source) == stamp) => {}
                _ => continue,
            }
            let at = crate::time::parse(&note.at).expect("validated note timestamp");
            if at > now {
                continue;
            }
            if let Some(session) = stamp {
                let first = evidence.first.entry(session.to_owned()).or_insert(at);
                *first = (*first).min(at);
            } else {
                evidence.unstamped += 1;
            }
        }
        evidence
    }

    fn include(&mut self, other: &Self) {
        self.unstamped += other.unstamped;
        self.effort = self.effort.max(other.effort);
        for (session, &at) in &other.first {
            let first = self.first.entry(session.clone()).or_insert(at);
            *first = (*first).min(at);
        }
    }
}

pub(crate) struct Index<'a> {
    scan: &'a Scan<'a>,
    positions: HashMap<TaskId, usize>,
    direct: Vec<Evidence>,
}

impl<'a> Index<'a> {
    pub(crate) fn new(scan: &'a Scan<'a>) -> Self {
        let mut positions = HashMap::new();
        let mut direct = Vec::with_capacity(scan.all.len());
        for (i, task) in scan.all.iter().enumerate() {
            positions.insert(task.id.clone(), i);
            direct.push(Evidence::capture(task, scan.now, scan.direct[i]));
        }
        Self {
            scan,
            positions,
            direct,
        }
    }

    pub(crate) fn score(&self, task: &Task, membership: &mut Membership<'_>) -> Result<Score> {
        let i = self.positions[&task.id];
        let mut own = self.direct[i].clone();
        let (spread, unresolved_pieces) =
            if crate::hierarchy::is_goal(task, !self.scan.children_of[i].is_empty()) {
                for member in membership.members(task)? {
                    if let Some(&j) = self.positions.get(&member.id) {
                        own.include(&self.direct[j]);
                    } else {
                        // A declared piece may be outside the selected projects.
                        own.include(&Evidence::capture(
                            &member,
                            self.scan.now,
                            direct_score(&member, self.scan.now),
                        ));
                    }
                }
                (0., membership.unresolved_pieces(task)?)
            } else {
                (self.spread(i), 0)
            };
        let visits = own
            .first
            .values()
            .map(|&at| recency(self.scan.now, at))
            .sum::<f64>();
        let effort = own.effort;
        Ok(Score {
            score: visits + SPREAD_WEIGHT * spread + EFFORT_WEIGHT * effort,
            visits,
            spread,
            effort,
            sessions: own.first.len(),
            unstamped: own.unstamped,
            unresolved_pieces,
        })
    }

    fn spread(&self, i: usize) -> f64 {
        let scan = self.scan;
        let parent = scan.parent_of[i];
        let siblings = parent
            .filter(|&p| !scan.all[p].lane)
            .map_or(&[][..], |p| scan.children_of[p].as_slice());
        let mut spread = 0.;
        for group in [
            parent.as_slice(),
            siblings,
            &scan.depends_of[i],
            &scan.dependents_of[i],
            &scan.related_of[i],
        ] {
            let mut first = BTreeMap::new();
            let mut degree = 0;
            for &j in group {
                if i == j {
                    continue;
                }
                degree += 1;
                for (session, &at) in &self.direct[j].first {
                    if !self.direct[i].first.contains_key(session) {
                        let time = first.entry(session).or_insert(at);
                        *time = (*time).min(at);
                    }
                }
            }
            if degree > 0 {
                spread += first.values().map(|&at| recency(scan.now, at)).sum::<f64>()
                    / (degree as f64).sqrt();
            }
        }
        spread
    }
}

#[cfg(test)]
mod tests {
    use crate::activity::{Note, Registry, Scan, Status, Task, focus};
    use crate::hierarchy::tests::task;
    use crate::membership::Membership;
    use crate::model::{HarnessProvenance, Origin};

    const THEN: &str = "2026-12-20T23:59:59Z";
    const NOW: &str = "2026-12-25T23:59:59Z";
    fn touch(text: &str, session: &str, at: &str) -> Note {
        Note {
            at: at.into(),
            by: "main".into(),
            text: text.into(),
            provenance: (!session.is_empty()).then(|| HarnessProvenance {
                harness_session: session.into(),
                harness_session_source: "CODEX_THREAD_ID".into(),
            }),
            occurrence: Default::default(),
        }
    }
    fn scores(all: &[Task]) -> Vec<focus::Score> {
        let registry = Registry::default();
        let mut membership = Membership::new(&registry, &[], all);
        let scan = Scan::new(all, &registry, crate::time::parse(NOW).unwrap());
        let focus = focus::Index::new(&scan);
        all.iter()
            .map(|t| focus.score(t, &mut membership).unwrap())
            .collect()
    }

    #[test]
    fn focus_first_touch_across_midnight_workers_and_missing_stamps() {
        let mut x = task("aa-000001", None, Status::Todo);
        let mut creation = touch("created", "codex:one", THEN);
        x.created = THEN.into();
        creation.by = "add".into();
        creation.occurrence.origin = Some(Origin::Mixed);
        let mut later = touch("created", "codex:later", NOW);
        later.by = "add".into();
        later.occurrence.origin = Some(Origin::Mixed);
        let mut wrong_author = touch("created", "codex:author", THEN);
        wrong_author.occurrence.origin = Some(Origin::User);
        let mut duplicate = touch("created", "codex:extra", THEN);
        duplicate.by = "feedback".into();
        duplicate.occurrence.origin = Some(Origin::User);
        let mut imported = touch("created", "codex:two", THEN);
        imported.by = "feedback".into();
        imported.occurrence.origin = Some(Origin::User);
        imported.occurrence.origin_session = Some("codex:other".into());
        x.notes = vec![
            wrong_author,
            creation,
            later,
            duplicate,
            touch("resumed", "codex:one", NOW),
            touch("started", "codex:worker", NOW),
            touch("started", "", NOW),
            touch("created", "codex:unlabelled", NOW),
            touch("started", "codex:future", "2026-12-26T00:00:00Z"),
        ];
        let mut busy = task("aa-000002", None, Status::Todo);
        busy.created = THEN.into();
        busy.notes = vec![touch("notes", "codex:two", NOW); 100];
        busy.notes.insert(0, imported);
        let result = scores(&[x, busy]);
        let a = &result[0];
        assert_eq!((a.sessions, a.unstamped), (2, 1));
        assert_eq!(a.visits, 1.5);
        assert_eq!(a.score, 1.5 + 0.1 * a.effort);
        assert_eq!(result[1].sessions, 0);
        assert!(a.score > result[1].score);
    }

    #[test]
    fn focus_relations_deduplicate_per_group_and_goal() {
        let mut all = vec![task("aa-000000", None, Status::Todo)];
        for i in 1..=5 {
            let mut x = task(&format!("aa-00000{i}"), Some("aa-000000"), Status::Todo);
            x.notes
                .push(touch("started", "codex:a", if i == 1 { THEN } else { NOW }));
            all.push(x);
        }
        let mut hub = task("aa-000006", None, Status::Todo);
        hub.related = all[1..].iter().map(|t| t.id.clone()).collect();
        hub.wake_on = hub.related.clone();
        all.push(hub);
        let first = scores(&all);
        assert_eq!(first[0].sessions, 1);
        assert_eq!(first[0].visits, 0.5);
        assert_eq!(first[0].spread, 0.);
        assert_eq!(first[1].spread, 0.);
        assert_eq!(first[6].spread, 0.5 / 5f64.sqrt());
        all[2].notes.push(touch("resumed", "codex:b", NOW));
        let after = scores(&all);
        assert_eq!(after[0].visits, 1.5);
        assert_eq!(after[0].effort, after[2].effort);
        assert_eq!(after[1].spread, 0.5);
        assert_eq!(
            after[6].score,
            0.5 * 1.5 / 5f64.sqrt() + 0.1 * after[6].effort
        );
        all[0].lane = true;
        assert_eq!(scores(&all)[1].spread, 0.);
    }

    #[test]
    fn focus_foreign_pieces_include_descendants_once_and_report_gaps() {
        let mut goal = task("aa-000001", None, Status::Todo);
        let piece = task("bb-000001", None, Status::Todo);
        let mut child = task("bb-000002", Some("bb-000001"), Status::Done);
        goal.pieces = vec![
            piece.id.clone(),
            child.id.clone(),
            crate::model::TaskId::parse("cc-000001").unwrap(),
        ];
        child.notes = vec![touch("started", "codex:a", THEN), touch("resumed", "", NOW)];
        let registry = Registry::default();
        let mut membership = Membership::preloaded(
            &registry,
            vec![
                ("aa", Some(vec![goal.clone()])),
                ("bb", Some(vec![piece, child])),
                ("cc", None),
            ],
        );
        let all = [goal];
        let scan = Scan::new(&all, &registry, crate::time::parse(NOW).unwrap());
        let result = focus::Index::new(&scan)
            .score(&all[0], &mut membership)
            .unwrap();
        assert_eq!(
            (result.sessions, result.unstamped, result.unresolved_pieces),
            (1, 1, 1)
        );
        assert_eq!(result.visits, 0.5);
    }

    #[test]
    fn project_focus_deduplicates_sessions_across_tasks_and_keeps_first_touch() {
        let now = crate::time::parse(NOW).unwrap();
        let mut t1 = task("aa-000001", None, Status::Todo);
        t1.created = THEN.into();
        let mut creation = touch("created", "codex:split", THEN);
        creation.by = "add".into();
        creation.occurrence.origin = Some(Origin::User);
        t1.notes = vec![creation, touch("started", "", NOW)];

        // Splitting the same session across more tasks (even with newer touches) leaves
        // both session count and first-touch recency unchanged.
        let mut tasks = vec![t1];
        for i in 2..=5 {
            let mut t = task(&format!("aa-00000{i}"), None, Status::Done);
            t.notes = vec![
                touch("started", "codex:split", NOW),
                touch("resumed", "codex:split", NOW),
                touch("ordinary work note", "codex:note-only", NOW),
            ];
            tasks.push(t);
        }
        // Moved tombstones and future notes contribute nothing.
        let mut moved = task("aa-000006", None, Status::Moved);
        moved.notes = vec![touch("started", "codex:moved", NOW)];
        let mut future = task("aa-000007", None, Status::Todo);
        future.notes = vec![touch("started", "codex:future", "2026-12-26T00:00:00Z")];
        tasks.push(moved);
        tasks.push(future);

        let single = focus::ProjectScore::of_tasks(&tasks[..1], now);
        let split = focus::ProjectScore::of_tasks(&tasks, now);
        assert_eq!(single, split);
        assert_eq!((split.sessions, split.unstamped), (1, 1));
        assert_eq!(split.visits, 0.5);
        assert_eq!(split.score, split.visits);

        // An independent session adds its own recency weight.
        tasks[2].notes.push(touch("resumed", "codex:second", NOW));
        let two = focus::ProjectScore::of_tasks(&tasks, now);
        assert_eq!((two.sessions, two.unstamped), (2, 1));
        assert_eq!(two.visits, 1.5);
        assert_eq!(two.score, 1.5);
    }

    #[test]
    fn project_focus_ties_break_by_canonical_prefix() {
        assert_eq!(
            focus::cmp_project_score(1.5, "bb", 1.5, "aa"),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            focus::cmp_project_score(2.0, "zz", 1.0, "aa"),
            std::cmp::Ordering::Less
        );
    }
}
