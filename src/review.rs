//! Review state: the stored `reviewed` flag on ideas and the derived `needs_review` mark
//! with its `review_reason`. See docs/user-guide.md and
//! docs/user-guide.md

use crate::dependency::Verdict;
use crate::error::{Error, Result};
use crate::model::TaskId;
use crate::model::{Status, Task};
use std::collections::HashMap;
use time::OffsetDateTime;

/// Why a row needs a look (docs/user-guide.md). Absent when it does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewReason {
    Unreviewed,
    Woken,
    Stranded,
    Unassessed,
}

/// What one dependency edge says once resolved (docs/user-guide.md). An edge that cannot be
/// resolved is `Unresolved`: ideas wait on it, shelves need repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepState {
    Open,
    Unresolved,
    Closed { closed: Option<String> },
}

/// The wait and wake edges in one scan, resolved against that scan (docs/user-guide.md).
/// Built once per scan and never shared: a parked row read from its recorded checkout is
/// judged with that checkout's view, so one id can be open in one view and done in
/// another.
pub struct Deps {
    states: HashMap<TaskId, DepState>,
}

impl Deps {
    /// Resolves reviewed ideas' dependencies and shelves' wake targets once per distinct id.
    /// `resolve` follows `moved_to` chains and returns `None` for an unresolvable edge.
    pub fn of_scan(
        scan: &[Task],
        mut resolve: impl FnMut(&TaskId) -> Result<Option<Task>>,
    ) -> Result<Deps> {
        let mut states = HashMap::new();
        for task in scan {
            let edges = match task.status {
                Status::Idea if task.reviewed => &task.depends,
                Status::Shelved => &task.wake_on,
                _ => continue,
            };
            for dependency in edges {
                if states.contains_key(dependency) {
                    continue;
                }
                let found = resolve(dependency)?;
                let state = match crate::dependency::verdict(found.as_ref()) {
                    Verdict::Satisfied => DepState::Closed {
                        closed: found.as_ref().and_then(crate::dependency::satisfied_at),
                    },
                    Verdict::Open => DepState::Open,
                    Verdict::Unresolved => DepState::Unresolved,
                };
                states.insert(dependency.clone(), state);
            }
        }
        Ok(Deps { states })
    }

    /// Missing wake targets need a repair warning, even if another signal wakes the shelf.
    pub fn warnings(&self, scan: &[Task]) -> Vec<String> {
        scan.iter()
            .filter(|task| task.status == Status::Shelved)
            .flat_map(|task| {
                task.wake_on
                    .iter()
                    .filter(|target| *self.state(target) == DepState::Unresolved)
                    .map(|target| {
                        format!(
                            "{}: wake target {target} is unreachable; repair the shelf condition",
                            task.id
                        )
                    })
            })
            .collect()
    }

    /// A view from given states, for unit fixtures.
    #[cfg(test)]
    pub fn from_states(states: impl IntoIterator<Item = (TaskId, DepState)>) -> Deps {
        Deps {
            states: states.into_iter().collect(),
        }
    }

    fn state(&self, dependency: &TaskId) -> &DepState {
        self.states.get(dependency).unwrap_or_else(|| {
            panic!("{dependency} is not in this view: a row is judged with the view of the scan it came from")
        })
    }
}

/// The derived review state (docs/user-guide.md ; todos docs/user-guide.md).
pub fn state(
    task: &Task,
    child_count: usize,
    deps: &Deps,
    now: OffsetDateTime,
) -> Option<ReviewReason> {
    if matches!(task.status, Status::Idea | Status::Todo | Status::Blocked)
        && !crate::decisions::holds_assess(task).is_empty()
    {
        return None;
    }
    match task.status {
        Status::Idea if !task.reviewed => Some(ReviewReason::Unreviewed),
        Status::Idea if waits(task, deps, now) => None,
        Status::Idea if woken(task, deps) => Some(ReviewReason::Woken),
        Status::Idea => Some(ReviewReason::Stranded),
        Status::Shelved => {
            if task
                .wake_on
                .iter()
                .any(|id| matches!(deps.state(id), DepState::Closed { .. }))
                || crate::defer::is_due(task, now)
            {
                Some(ReviewReason::Woken)
            } else if task.defer.is_none()
                || task
                    .wake_on
                    .iter()
                    .any(|id| *deps.state(id) == DepState::Unresolved)
            {
                Some(ReviewReason::Stranded)
            } else {
                None
            }
        }
        Status::Todo | Status::Blocked
            if task.process.is_none() && !crate::hierarchy::is_goal(task, child_count > 0) =>
        {
            Some(ReviewReason::Unassessed)
        }
        _ => None,
    }
}

/// Current contract (docs/user-guide.md): a recorded wait.
fn waits(task: &Task, deps: &Deps, now: OffsetDateTime) -> bool {
    task.awaiting_user
        || crate::defer::is_deferred(task, now)
        || crate::proposal::pending(task).is_some()
        || task.depends.iter().any(|dependency| {
            matches!(
                deps.state(dependency),
                DepState::Open | DepState::Unresolved
            )
        })
}

/// Current contract (docs/user-guide.md): new evidence since the review. Called only when nothing waits, so a
/// deferral here has come due. Equal stamps count as woken; the deferral test is strict.
fn woken(task: &Task, deps: &Deps) -> bool {
    let Some(reviewed_at) = task.reviewed_at.as_deref().map(stamp) else {
        return false;
    };
    let closed_since = task.depends.iter().any(|dependency| {
        matches!(deps.state(dependency), DepState::Closed { closed: Some(closed) } if stamp(closed) >= reviewed_at)
    });
    closed_since
        || task
            .defer
            .is_some_and(|defer| defer.date() > reviewed_at.date())
}

/// Record stamps were validated by `parse_physical`.
fn stamp(text: &str) -> OffsetDateTime {
    crate::time::parse(text).expect("record stamps are validated at parse")
}

/// An invalid review-metadata combination on a stored record, classified once for writers
/// and `check` (docs/task-model.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MetadataIssue {
    ReviewedNonIdea(Status),
    AwaitingUserWithoutReviewed,
    ReviewedAtWithoutReviewed,
}

/// Returns every invalid review-metadata combination on `task` in the canonical order:
/// `ReviewedNonIdea`, `AwaitingUserWithoutReviewed`, `ReviewedAtWithoutReviewed`.
pub(crate) fn metadata_issues(task: &Task) -> impl Iterator<Item = MetadataIssue> {
    [
        (task.reviewed && task.status != Status::Idea)
            .then_some(MetadataIssue::ReviewedNonIdea(task.status)),
        (task.awaiting_user && !task.reviewed)
            .then_some(MetadataIssue::AwaitingUserWithoutReviewed),
        (task.reviewed_at.is_some() && !task.reviewed)
            .then_some(MetadataIssue::ReviewedAtWithoutReviewed),
    ]
    .into_iter()
    .flatten()
}

/// The refusal for `reviewed` on anything but an idea (docs/user-guide.md).
fn not_an_idea(id: &TaskId, status: Status) -> Error {
    Error::Validation(format!(
        "{id} is {}; only an idea carries reviewed",
        status.as_str()
    ))
}

/// The refusal for `awaiting_user` without `reviewed` (docs/user-guide.md).
fn not_reviewed(id: &TaskId) -> Error {
    Error::Validation(format!(
        "{id} is not reviewed; only a reviewed idea carries awaiting_user"
    ))
}

fn validation_error(id: &TaskId, issue: MetadataIssue) -> Error {
    match issue {
        MetadataIssue::ReviewedNonIdea(status) => not_an_idea(id, status),
        MetadataIssue::AwaitingUserWithoutReviewed => not_reviewed(id),
        MetadataIssue::ReviewedAtWithoutReviewed => {
            Error::Validation(format!("{id} carries reviewed_at without reviewed"))
        }
    }
}

/// The write-time rule (docs/user-guide.md docs/user-guide.md). Never called
/// from parsing: `parse_physical` must accept a hand-edited record so `check` can report it
/// and an editor save can transition it.
pub(crate) fn validate(task: &Task) -> Result<()> {
    if !task.wake_on.is_empty() && task.status != Status::Shelved {
        return Err(Error::Validation(format!(
            "{} is {}; only a shelved task carries wake_on",
            task.id,
            task.status.as_str()
        )));
    }
    if let Some(issue) = metadata_issues(task).next() {
        return Err(validation_error(&task.id, issue));
    }
    Ok(())
}

/// What a write does to the `reviewed` flag (docs/user-guide.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Review {
    Keep,
    Set,
    Clear,
}

impl Review {
    /// clap's `conflicts_with` keeps both from arriving together.
    pub fn from_flags(set: bool, clear: bool) -> Review {
        match (set, clear) {
            (true, _) => Review::Set,
            (_, true) => Review::Clear,
            _ => Review::Keep,
        }
    }
}

/// What a write does to the `awaiting_user` marker (docs/user-guide.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Awaiting {
    Keep,
    Set,
    Clear,
}

impl Awaiting {
    /// clap's `conflicts_with` keeps both from arriving together.
    pub fn from_flags(set: bool, clear: bool) -> Awaiting {
        match (set, clear) {
            (true, _) => Awaiting::Set,
            (_, true) => Awaiting::Clear,
            _ => Awaiting::Keep,
        }
    }
}

/// Applies `review`, then `awaiting`, before anything is written, so a refusal leaves the
/// file untouched. Reminds the caller when a plain note leaves an explicit user wait in place.
pub fn apply(
    task: &mut Task,
    review: Review,
    awaiting: Awaiting,
    warnings: &mut Vec<String>,
) -> Result<()> {
    if task.format >= 2 && awaiting != Awaiting::Keep {
        return Err(Error::Validation(format!(
            "{} is format {}; awaiting_user is derived from open decisions (use `tasks decision open|answer|withdraw`)",
            task.id, task.format
        )));
    }
    match review {
        Review::Set => {
            if task.status != Status::Idea {
                return Err(not_an_idea(&task.id, task.status));
            }
            task.reviewed = true;
            task.reviewed_at = Some(crate::time::now());
        }
        Review::Clear => {
            task.reviewed = false;
            task.reviewed_at = None;
            task.awaiting_user = false;
        }
        Review::Keep => {}
    }
    match awaiting {
        Awaiting::Set => {
            if task.status != Status::Idea {
                return Err(not_an_idea(&task.id, task.status));
            }
            if !task.reviewed {
                return Err(not_reviewed(&task.id));
            }
            task.awaiting_user = true;
        }
        Awaiting::Clear => task.awaiting_user = false,
        Awaiting::Keep => {
            if review == Review::Set && task.awaiting_user {
                task.awaiting_user = false;
                warnings.push(format!(
                    "{} no longer awaits the user; add --awaiting-user to keep it",
                    task.id
                ));
            }
        }
    }
    if review == Review::Keep && awaiting == Awaiting::Keep && task.reviewed && task.awaiting_user {
        warnings.push(format!(
            "{} stays reviewed and awaiting the user; add --no-reviewed to readmit it for scope",
            task.id
        ));
    } else if review == Review::Keep && awaiting == Awaiting::Keep {
        let holding = crate::decisions::holds_assess(task);
        if !holding.is_empty() {
            let ids: Vec<&str> = holding.iter().map(|(e, _)| e.id.as_str()).collect();
            warnings.push(format!(
                "{} stays held from scope by open decision(s): {}",
                task.id,
                ids.join(", ")
            ));
        }
    }
    Ok(())
}

/// The editor's half docs/user-guide.md: `reviewed_at` follows a save's change to
/// `reviewed`. `check_invariants` has already refused a direct change to the stamp.
pub fn stamp_edited(original: &Task, edited: &mut Task) {
    match (original.reviewed, edited.reviewed) {
        (false, true) => edited.reviewed_at = Some(crate::time::now()),
        (true, false) => edited.reviewed_at = None,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_refuses_marker_or_stamp_without_reviewed() {
        let parse = |extra: &str| {
            crate::history::fixture(
                &format!(
                    "---\nid: sci-000001\ntitle: T\nstatus: idea\npriority: 2\n{extra}\
                     created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                     depends: []\ntags: []\n---\n"
                ),
                "sci-000001.md",
            )
            .unwrap()
        };
        let error = validate(&parse("awaiting_user: true\n"))
            .unwrap_err()
            .to_string();
        assert!(
            error
                .contains("sci-000001 is not reviewed; only a reviewed idea carries awaiting_user"),
            "{error}"
        );
        let error = validate(&parse("reviewed_at: 2026-10-17T09:00:00Z\n"))
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("sci-000001 carries reviewed_at without reviewed"),
            "{error}"
        );
        assert!(
            validate(&parse(
                "reviewed: true\nawaiting_user: true\nreviewed_at: 2026-10-17T09:00:00Z\n"
            ))
            .is_ok()
        );
        assert!(
            validate(&parse("reviewed: true\n")).is_ok(),
            "a legacy review has no stamp"
        );
    }

    fn idea(extra: &str, depends: &str) -> Task {
        crate::history::fixture(
            &format!(
                "---\nid: sci-000001\ntitle: T\nstatus: idea\npriority: 2\n{extra}\
                 created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                 depends: [{depends}]\ntags: []\n---\n"
            ),
            "sci-000001.md",
        )
        .unwrap()
    }

    fn at(text: &str) -> OffsetDateTime {
        crate::time::parse(text).unwrap()
    }

    fn id(text: &str) -> TaskId {
        TaskId::parse(text).unwrap()
    }

    fn closed(stamp: &str) -> DepState {
        DepState::Closed {
            closed: Some(stamp.into()),
        }
    }

    const REVIEWED: &str = "reviewed: true\nreviewed_at: 2026-10-17T09:00:00Z\n";
    const NOW: &str = "2026-10-20T00:00:00Z";

    #[test]
    fn shelf_review_precedence_and_utc_boundary() {
        use ReviewReason::*;
        let a = id("sci-0000aa");
        let b = id("sci-0000bb");
        let mut shelf = idea("defer: 2026-10-21\n", "sci-0000cc");
        shelf.status = Status::Shelved;
        shelf.wake_on = vec![a.clone(), b.clone()];
        let open = Deps::from_states([(a.clone(), DepState::Open), (b.clone(), DepState::Open)]);
        let closed = Deps::from_states([
            (a.clone(), closed("2026-10-01T00:00:00Z")),
            (b.clone(), DepState::Open),
        ]);
        let missing = Deps::of_scan(&[shelf.clone()], |_| Ok(None)).unwrap();
        assert_eq!(state(&shelf, 0, &open, at(NOW)), None);
        assert_eq!(state(&shelf, 0, &closed, at(NOW)), Some(Woken));
        assert_eq!(state(&shelf, 0, &missing, at(NOW)), Some(Stranded));
        assert_eq!(state(&shelf, 0, &open, at("2026-10-20T23:59:59Z")), None);
        assert_eq!(
            state(&shelf, 0, &open, at("2026-10-21T00:00:00Z")),
            Some(Woken)
        );
        assert_eq!(
            state(&shelf, 0, &missing, at("2026-10-21T00:00:00Z")),
            Some(Woken)
        );
        shelf.defer = None;
        assert_eq!(state(&shelf, 0, &closed, at(NOW)), Some(Woken));
        assert_eq!(state(&shelf, 0, &open, at(NOW)), Some(Stranded));
        shelf.wake_on.clear();
        assert_eq!(state(&shelf, 0, &open, at(NOW)), Some(Stranded));
        shelf.defer = Some(crate::defer::Defer::parse("2026-10-21").unwrap());
        assert_eq!(state(&shelf, 0, &open, at(NOW)), None);
        shelf.wake_on = vec![a];
        assert!(Deps::of_scan(&[shelf], |_| Err(Error::Validation("hard read".into()))).is_err());
    }

    #[test]
    fn state_follows_spec_section_4() {
        use ReviewReason::*;
        let none = Deps::from_states([]);
        let now = at(NOW);
        assert_eq!(state(&idea("", ""), 0, &none, now), Some(Unreviewed));
        assert_eq!(state(&idea(REVIEWED, ""), 0, &none, now), Some(Stranded));
        assert_eq!(
            state(&idea("reviewed: true\n", ""), 0, &none, now),
            Some(Stranded),
            "legacy"
        );
        let marked = format!("{REVIEWED}awaiting_user: true\n");
        assert_eq!(state(&idea(&marked, ""), 0, &none, now), None);
        // Todos keep review-state.
        let todo = |extra: &str| {
            crate::history::fixture(
                &format!(
                    "---\nid: sci-000002\ntitle: T\nstatus: todo\npriority: 2\n{extra}\
                     created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                     depends: []\ntags: []\n---\n"
                ),
                "sci-000002.md",
            )
            .unwrap()
        };
        assert_eq!(state(&todo(""), 0, &none, now), Some(Unassessed));
        assert_eq!(state(&todo("process: direct\n"), 0, &none, now), None);
        assert_eq!(state(&todo(""), 2, &none, now), None, "a goal");
        assert_eq!(state(&todo("lane: true\n"), 0, &none, now), None, "a lane");
    }

    #[test]
    fn dependencies_wait_wake_or_strand() {
        use ReviewReason::*;
        let now = at(NOW);
        let one = |dep: DepState| Deps::from_states([(id("sci-0000aa"), dep)]);
        let task = idea(REVIEWED, "sci-0000aa");
        assert_eq!(state(&task, 0, &one(DepState::Open), now), None);
        assert_eq!(
            state(&task, 0, &one(closed("2026-10-18T00:00:00Z")), now),
            Some(Woken)
        );
        assert_eq!(
            state(&task, 0, &one(closed("2026-10-17T09:00:00Z")), now),
            Some(Woken),
            "equal stamps count as woken"
        );
        assert_eq!(
            state(&task, 0, &one(closed("2026-10-17T08:59:59Z")), now),
            Some(Stranded)
        );
        assert_eq!(
            state(&task, 0, &one(DepState::Closed { closed: None }), now),
            Some(Stranded),
            "a close from before the stamp existed"
        );
        let legacy = idea("reviewed: true\n", "sci-0000aa");
        assert_eq!(
            state(&legacy, 0, &one(closed("2026-10-18T00:00:00Z")), now),
            Some(Stranded)
        );
        // Review Focus 1 and 4: any open edge keeps it waiting, whatever else closed.
        let two = idea(REVIEWED, "sci-0000aa, sci-0000bb");
        let mixed = Deps::from_states([
            (id("sci-0000aa"), closed("2026-10-18T00:00:00Z")),
            (id("sci-0000bb"), DepState::Open),
        ]);
        assert_eq!(state(&two, 0, &mixed, now), None);
    }

    #[test]
    fn deferrals_and_proposals_wait() {
        use ReviewReason::*;
        let none = Deps::from_states([]);
        let now = at(NOW);
        assert_eq!(
            state(
                &idea(&format!("{REVIEWED}defer: 2026-11-01\n"), ""),
                0,
                &none,
                now
            ),
            None
        );
        assert_eq!(
            state(
                &idea(&format!("{REVIEWED}defer: 2026-10-18\n"), ""),
                0,
                &none,
                now
            ),
            Some(Woken),
            "came due after the review"
        );
        assert_eq!(
            state(
                &idea(&format!("{REVIEWED}defer: 2026-10-17\n"), ""),
                0,
                &none,
                now
            ),
            Some(Stranded),
            "due on the review's own date: the review saw it"
        );
        let mut proposed = idea(REVIEWED, "");
        proposed.notes.push(crate::model::Note {
            at: "2026-10-17T09:00:00Z".into(),
            by: "scope".into(),
            text: "scope: drop; landed; proposal: drop it".into(),
            provenance: None,
            occurrence: Default::default(),
        });
        assert_eq!(state(&proposed, 0, &none, now), None);
        proposed.notes.push(crate::model::Note {
            at: "2026-10-17T10:00:00Z".into(),
            by: "keith".into(),
            text: "keep it".into(),
            provenance: None,
            occurrence: Default::default(),
        });
        assert_eq!(state(&proposed, 0, &none, now), Some(Stranded));
    }

    #[test]
    fn a_view_resolves_only_reviewed_ideas_edges_once_each() {
        let reviewed = idea(REVIEWED, "sci-0000aa");
        let unreviewed = {
            let mut task = idea("", "sci-0000bb");
            task.id = id("sci-000003");
            task
        };
        let mut calls = Vec::new();
        let deps = Deps::of_scan(&[reviewed.clone(), reviewed.clone(), unreviewed], |dep| {
            calls.push(dep.to_string());
            Ok(None)
        })
        .unwrap();
        assert_eq!(calls, ["sci-0000aa"]);
        assert_eq!(
            state(&reviewed, 0, &deps, at(NOW)),
            None,
            "an unresolvable edge counts as open"
        );
    }

    #[test]
    fn validate_refuses_reviewed_on_a_non_idea_only() {
        let mut task = crate::history::fixture(
            "---\nid: sci-000001\ntitle: T\nstatus: todo\npriority: 2\nreviewed: true\n\
             created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
             depends: []\ntags: []\n---\n",
            "sci-000001.md",
        )
        .unwrap();
        let error = validate(&task).unwrap_err().to_string();
        assert!(
            error.contains("sci-000001 is todo; only an idea carries reviewed"),
            "{error}"
        );
        task.status = crate::model::Status::Idea;
        assert!(validate(&task).is_ok());
        task.status = crate::model::Status::Todo;
        task.reviewed = false;
        assert!(validate(&task).is_ok());
    }

    #[test]
    fn metadata_issues_orders_simultaneous_and_status_violations() {
        let parse = |status: &str, extra: &str| {
            crate::history::fixture(
                &format!(
                    "---\nid: sci-000001\ntitle: T\nstatus: {status}\npriority: 2\n{extra}\
                     created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                     depends: []\ntags: []\n---\n"
                ),
                "sci-000001.md",
            )
            .unwrap()
        };
        for valid in [
            parse("idea", ""),
            parse("idea", "reviewed: true\n"),
            parse(
                "idea",
                "reviewed: true\nawaiting_user: true\nreviewed_at: 2026-10-17T09:00:00Z\n",
            ),
            parse("todo", ""),
        ] {
            assert_eq!(metadata_issues(&valid).collect::<Vec<_>>(), []);
            assert!(validate(&valid).is_ok());
        }

        let reviewed_todo = parse(
            "todo",
            "reviewed: true\nawaiting_user: true\nreviewed_at: 2026-10-17T09:00:00Z\n",
        );
        assert_eq!(
            metadata_issues(&reviewed_todo).collect::<Vec<_>>(),
            [MetadataIssue::ReviewedNonIdea(Status::Todo)]
        );
        assert_eq!(
            validate(&reviewed_todo).unwrap_err().to_string(),
            "sci-000001 is todo; only an idea carries reviewed"
        );

        for status in ["idea", "todo"] {
            let both = parse(
                status,
                "awaiting_user: true\nreviewed_at: 2026-10-17T09:00:00Z\n",
            );
            assert_eq!(
                metadata_issues(&both).collect::<Vec<_>>(),
                [
                    MetadataIssue::AwaitingUserWithoutReviewed,
                    MetadataIssue::ReviewedAtWithoutReviewed,
                ],
                "{status}"
            );
            assert_eq!(
                validate(&both).unwrap_err().to_string(),
                "sci-000001 is not reviewed; only a reviewed idea carries awaiting_user",
                "{status}"
            );
        }
    }
}
