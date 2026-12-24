#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_is_closed_and_terminal() {
        assert!(!Status::Moved.is_open());
        for to in Status::ALL {
            assert_eq!(
                Status::can_transition(Status::Moved, to),
                to == Status::Moved,
                "{to:?}"
            );
        }
    }

    #[test]
    fn parses_valid_id() {
        let id = TaskId::parse("sci-4f2a9c").unwrap();
        assert_eq!(id.prefix, "sci");
        assert_eq!(id.hex, "4f2a9c");
        assert_eq!(id.to_string(), "sci-4f2a9c");
    }

    #[test]
    fn parses_input_trims_trailing_periods_and_commas_only() {
        for (input, expected) in [
            ("tasks-2578c3.", "tasks-2578c3"),
            ("tasks-2578c3..", "tasks-2578c3"),
            ("tasks-2578c3,", "tasks-2578c3"),
            ("tasks-2578c3,,", "tasks-2578c3"),
            ("tasks-2578c3.,", "tasks-2578c3"),
            ("tasks-2578c3,.", "tasks-2578c3"),
            ("tasks-2578c3", "tasks-2578c3"),
        ] {
            assert_eq!(
                TaskId::parse_input(input).unwrap(),
                TaskId::parse(expected).unwrap()
            );
        }
        for bad in [
            "tasks-.2578c3",
            "tasks-2578c3. ",
            " tasks-2578c3.",
            "tasks-2578c3, ",
            "tasks-,2578c3",
            "tasks-2578c3;",
            "tasks-2578. ",
            ".",
            ",",
        ] {
            assert!(
                TaskId::parse_input(bad).is_err(),
                "{bad} should be rejected"
            );
        }
    }

    #[test]
    fn rejects_bad_ids() {
        for bad in [
            "sci-4f2a",
            "SCI-4f2a9c",
            "sci-4F2A9C",
            "4f2a9c",
            "sci_4f2a9c",
            "s-4f2a9c",
            "sci-4f2a9cz",
        ] {
            assert!(TaskId::parse(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn status_roundtrip_and_openness() {
        for s in Status::ALL {
            assert_eq!(Status::parse(s.as_str()).unwrap(), s);
        }
        assert_eq!(Status::ALL.len(), 8);
        assert_eq!(Status::parse("shelved").unwrap(), Status::Shelved);
        assert!(Status::Idea.is_open());
        assert!(Status::Blocked.is_open());
        assert!(
            Status::Shelved.is_open(),
            "shelved keeps blocking dependents"
        );
        assert!(!Status::Done.is_open());
        assert!(!Status::Dropped.is_open());
    }

    #[test]
    fn transition_table() {
        use Status::*;
        assert!(Status::can_transition(Idea, Todo));
        assert!(Status::can_transition(Doing, Blocked));
        assert!(Status::can_transition(Todo, Done));
        assert!(Status::can_transition(Blocked, Dropped));
        assert!(Status::can_transition(Done, Todo));
        assert!(Status::can_transition(Dropped, Todo));
        assert!(Status::can_transition(Idea, Shelved));
        assert!(Status::can_transition(Doing, Shelved));
        assert!(Status::can_transition(Shelved, Idea));
        assert!(Status::can_transition(Shelved, Todo));
        assert!(
            !Status::can_transition(Done, Shelved),
            "closed reopens to todo only"
        );
        assert!(!Status::can_transition(Dropped, Shelved));
        assert!(!Status::can_transition(Done, Doing));
        assert!(!Status::can_transition(Done, Dropped));
        assert!(!Status::can_transition(Dropped, Done));
        assert!(Status::can_transition(Todo, Todo));
    }

    #[test]
    fn size_order() {
        assert!(Size::Xs < Size::Xl);
        assert_eq!(Size::parse("m").unwrap(), Size::M);
        assert!(Size::parse("huge").is_err());
    }

    #[test]
    fn complexity_order_and_parse() {
        assert!(Complexity::Low < Complexity::Mid);
        assert!(Complexity::Mid < Complexity::High);
        for level in Complexity::ALL {
            assert_eq!(Complexity::parse(level.as_str()).unwrap(), level);
        }
        let error = Complexity::parse("medium").unwrap_err().to_string();
        assert!(error.contains("low, mid, high"), "{error}");
    }

    fn task_with(
        status: Status,
        spec: Option<&str>,
        plan: Option<&str>,
        step: Option<&str>,
    ) -> Task {
        Task {
            format: 1,
            open_decisions: Vec::new(),
            entries: Vec::new(),
            note_archives: Vec::new(),
            wake_on: Vec::new(),
            id: TaskId::parse("sci-000001").unwrap(),
            title: "T".into(),
            long_title: None,
            tldr: None,
            status,
            priority: 2,
            size: None,
            complexity: None,
            process: None,
            parallel: false,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs: vec![],
            every: None,
            defer: None,
            owner: None,
            created: "2026-09-09T00:00:00Z".into(),
            updated: "2026-09-09T00:00:00Z".into(),
            started: None,
            completed: None,
            last_done: None,
            depends: vec![],
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec![],
            source: None,
            model: None,
            agent: None,
            origin: None,
            spec: spec.map(Into::into),
            plan: plan.map(Into::into),
            step: step.map(Into::into),
            moved_to: None,
            moved_from: None,
            body: String::new(),
            refs: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn phase_is_derived_first_match_wins() {
        assert_eq!(
            Phase::of(&task_with(Status::Idea, Some("s"), Some("p"), None)),
            Phase::Brainstorming
        );
        assert_eq!(
            Phase::of(&task_with(Status::Todo, None, Some("p"), None)),
            Phase::Implementing
        );
        assert_eq!(
            Phase::of(&task_with(Status::Doing, Some("s"), None, Some("Task 1"))),
            Phase::Implementing
        );
        assert_eq!(
            Phase::of(&task_with(Status::Todo, Some("s"), None, None)),
            Phase::Planning
        );
        assert_eq!(
            Phase::of(&task_with(Status::Todo, None, None, None)),
            Phase::Implementing,
            "scoped work needs no spec"
        );
        assert_eq!(
            Phase::of(&task_with(Status::Blocked, Some("s"), None, None)),
            Phase::Planning
        );
        assert_eq!(Phase::Planning.as_str(), "planning");
    }
}
use crate::error::{Error, Result};
use serde::Serialize;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId {
    pub prefix: String,
    pub hex: String,
}

impl TaskId {
    /// The input form of an id, as typed on the command line: a trailing run of ASCII
    /// periods and commas is sentence punctuation, not part of the id. Embedded or
    /// leading punctuation, other punctuation, and whitespace are left for `parse` to
    /// reject.
    pub fn parse_input(s: &str) -> Result<TaskId> {
        Self::parse(Self::trim_input(s))
    }

    /// Strip the trailing sentence punctuation `parse_input` accepts.
    pub fn trim_input(s: &str) -> &str {
        s.trim_end_matches(['.', ','])
    }

    pub fn parse(s: &str) -> Result<TaskId> {
        let Some((prefix, hex)) = s.rsplit_once('-') else {
            return Err(Error::InvalidId(
                s.into(),
                "expected <prefix>-<hex6>".into(),
            ));
        };
        if !is_valid_prefix(prefix) {
            return Err(Error::InvalidId(
                s.into(),
                "prefix must match [a-z][a-z0-9]{1,7}".into(),
            ));
        }
        let hex_ok = hex.len() == 6
            && hex
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
        if !hex_ok {
            return Err(Error::InvalidId(
                s.into(),
                "suffix must be six lowercase hex digits".into(),
            ));
        }
        Ok(TaskId {
            prefix: prefix.into(),
            hex: hex.into(),
        })
    }
}

pub fn is_valid_prefix(p: &str) -> bool {
    let mut chars = p.chars();
    (2..=8).contains(&p.len())
        && matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.prefix, self.hex)
    }
}

impl Serialize for TaskId {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_string())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Idea,
    Todo,
    Doing,
    Blocked,
    Shelved,
    Done,
    Dropped,
    Moved,
}

impl Status {
    pub const ALL: [Status; 8] = [
        Status::Idea,
        Status::Todo,
        Status::Doing,
        Status::Blocked,
        Status::Shelved,
        Status::Done,
        Status::Dropped,
        Status::Moved,
    ];

    pub fn parse(s: &str) -> Result<Status> {
        Status::ALL
            .into_iter()
            .find(|st| st.as_str() == s)
            .ok_or_else(|| Error::Validation(format!("unknown status {s:?}")))
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Idea => "idea",
            Status::Todo => "todo",
            Status::Doing => "doing",
            Status::Blocked => "blocked",
            Status::Shelved => "shelved",
            Status::Done => "done",
            Status::Dropped => "dropped",
            Status::Moved => "moved",
        }
    }

    pub fn is_open(self) -> bool {
        !matches!(self, Status::Done | Status::Dropped | Status::Moved)
    }

    pub fn can_transition(from: Status, to: Status) -> bool {
        if from == to {
            return true;
        }
        if from == Status::Moved {
            return false;
        }
        match (from.is_open(), to.is_open()) {
            (true, _) => true,
            (false, true) => to == Status::Todo,
            (false, false) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Xs,
    S,
    M,
    L,
    Xl,
}

impl Size {
    pub const ALL: [Size; 5] = [Size::Xs, Size::S, Size::M, Size::L, Size::Xl];
    pub fn parse(s: &str) -> Result<Size> {
        Size::ALL
            .into_iter()
            .find(|z| z.as_str() == s)
            .ok_or_else(|| Error::Validation(format!("unknown size {s:?}")))
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Size::Xs => "xs",
            Size::S => "s",
            Size::M => "m",
            Size::L => "l",
            Size::Xl => "xl",
        }
    }
}

/// The reasoning and judgment a task demands given its current spec, plan, and context.
/// Three levels, ordered; absent means unassessed and is never defaulted. See
/// docs/user-guide.md
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, serde::Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Complexity {
    Low,
    Mid,
    High,
}

impl Complexity {
    pub const ALL: [Complexity; 3] = [Complexity::Low, Complexity::Mid, Complexity::High];

    pub fn parse(s: &str) -> Result<Complexity> {
        Complexity::ALL
            .into_iter()
            .find(|level| level.as_str() == s)
            .ok_or_else(|| {
                Error::Validation(format!(
                    "unknown complexity {s:?}; expected one of low, mid, high"
                ))
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Complexity::Low => "low",
            Complexity::Mid => "mid",
            Complexity::High => "high",
        }
    }
}

/// The explicitly selected workflow; absence means unassessed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Process {
    Direct,
    Planned,
}

impl Process {
    pub const ALL: [Process; 2] = [Process::Direct, Process::Planned];

    pub fn parse(s: &str) -> Result<Process> {
        Self::ALL
            .into_iter()
            .find(|process| process.as_str() == s)
            .ok_or_else(|| {
                Error::Validation(format!(
                    "unknown process {s:?}; expected one of direct, planned"
                ))
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Planned => "planned",
        }
    }
}

/// Where a parked task was left. Derived from its design links.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Brainstorming,
    Planning,
    Implementing,
}

impl Phase {
    pub fn of(task: &Task) -> Phase {
        if task.status == Status::Idea {
            return Phase::Brainstorming;
        }
        if task.plan.is_some() || task.step.is_some() {
            return Phase::Implementing;
        }
        if task.spec.is_some() {
            return Phase::Planning;
        }
        Phase::Implementing
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Brainstorming => "brainstorming",
            Phase::Planning => "planning",
            Phase::Implementing => "implementing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessProvenance {
    pub harness_session: String,
    pub harness_session_source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Note {
    pub at: String,
    pub by: String,
    pub text: String,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<HarnessProvenance>,
    #[serde(flatten)]
    pub occurrence: NoteOccurrence,
}

/// Who supplied a task or an occurrence: the user, an agent, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    User,
    Agent,
    Mixed,
}

impl Origin {
    pub const ALL: [Origin; 3] = [Origin::User, Origin::Agent, Origin::Mixed];

    pub fn parse(s: &str) -> Result<Origin> {
        Self::ALL
            .into_iter()
            .find(|origin| origin.as_str() == s)
            .ok_or_else(|| {
                Error::Validation(format!(
                    "unknown origin {s:?}; expected one of user, agent, mixed"
                ))
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Agent => "agent",
            Self::Mixed => "mixed",
        }
    }

    /// Equal origins stay; anything else is mixed.
    pub fn combine(self, other: Origin) -> Origin {
        if self == other { self } else { Origin::Mixed }
    }
}

/// Occurrence keys of a note's `provenance:` continuation, beyond the session pair.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct NoteOccurrence {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_session: Option<String>,
}

impl NoteOccurrence {
    pub fn is_empty(&self) -> bool {
        self.root_session.is_none() && self.origin.is_none() && self.origin_session.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Relation {
    Context,
    Input,
    Output,
}

impl Relation {
    pub fn parse(s: &str) -> Result<Relation> {
        match s {
            "context" => Ok(Self::Context),
            "input" => Ok(Self::Input),
            "output" => Ok(Self::Output),
            _ => Err(Error::Validation(format!(
                "unknown reference relation {s:?}"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Context => "context",
            Self::Input => "input",
            Self::Output => "output",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Ref {
    pub handle: String,
    pub relation: Relation,
    pub required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    pub reference: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Task {
    /// Physical record schema version: 1 (unversioned), 2, or the titles format.
    #[serde(skip)]
    pub(crate) format: u8,
    /// Open decision UUID pointers in format-2 frontmatter.
    #[serde(skip)]
    pub(crate) open_decisions: Vec<String>,
    /// Typed entries from the format-2 `## Entries` section.
    #[serde(skip)]
    pub(crate) entries: Vec<crate::entries::Entry>,
    #[serde(skip)]
    pub(crate) note_archives: Vec<crate::history::ArchiveDescriptor>,
    pub id: TaskId,
    pub title: String,
    /// The full sentence a concise title was shortened from, kept for the record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_title: Option<String>,
    /// One line, at most 160 display cells, saying what the task is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tldr: Option<String>,
    pub status: Status,
    pub priority: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    /// The judgment the task demands; absent is unassessed. Set by `add`/`edit
    /// --complexity` and by `park --reason capability`. See
    /// docs/user-guide.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complexity: Option<Complexity>,
    /// Chosen explicitly; never inferred from complexity, parentage, or document links.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<Process>,
    /// Marked safe to run beside any other task marked parallel. Hand-set; nothing
    /// infers or validates it. See docs/user-guide.md
    pub parallel: bool,
    /// A goal meant to proceed alongside other lanes; its members are the `parent` tree
    /// below it. Hand-set by `add`/`edit --lane`, cleared by `--no-lane`. See
    /// docs/user-guide.md
    pub lane: bool,
    /// A scope pass has reviewed this idea and recorded its verdict. Meaningful only on an
    /// idea: `save` refuses it elsewhere (parsing accepts it, for `check` and the editor)
    /// and every status transition clears it.
    /// See docs/user-guide.md
    pub reviewed: bool,
    /// The idea waits on the user's answer. Only on a reviewed idea; cleared with
    /// `reviewed` and by every status transition.
    /// See docs/user-guide.md
    pub awaiting_user: bool,
    /// When the latest review was recorded: set and cleared with `reviewed`. Absent on a
    /// review recorded before the field existed. docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// Shared resources the work uses, each declared in the project's `[needs]`
    /// vocabulary. Checked against it on write and by `check`, carried as-is on read.
    /// See docs/user-guide.md
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// The recurrence interval. A closed task carrying one falls due again; an open one is
    /// an ordinary task. See docs/user-guide.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<crate::periodic::Interval>,
    /// A picker deferral, or a shelf's next review checkpoint, due on its UTC day. Set by `add`/`edit --defer`, cleared by `--no-defer` and by every status
    /// transition. See docs/user-guide.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer: Option<crate::defer::Defer>,
    /// Completion evidence for shelf review, independent of execution dependencies.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wake_on: Vec<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub created: String,
    pub updated: String,
    /// When work first began: stamped by the first transition into `doing` and never
    /// moved. See docs/ownership.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// When the task was last completed: stamped by every completing transition and
    /// cleared by any transition out of `done`. Unlike `last_done` it exists on every
    /// record and does not survive a reopen. docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<String>,
    /// When the task last closed (done or dropped): stamped with `completed` on a
    /// completion and alone on a drop, cleared by reopening, never set by `move`.
    /// docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    /// The completion that anchors the current cycle. Stamped only alongside `every`, and
    /// only by a transition that actually completes the task (docs/task-model.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_done: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<TaskId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<TaskId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follows: Vec<TaskId>,
    /// Foreign tasks that are part of this goal; each is also in `depends`
    /// (docs/task-model.md).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pieces: Vec<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<TaskId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Where the task came from: an opaque, single-line reference such as a URL or a
    /// message id. Stored and returned, never interpreted or resolved. See
    /// docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The model id the harness reported (`TASKS_MODEL`) for the session that ran the
    /// latest completion transition; `None` when unknown or cleared. Stored and returned,
    /// never interpreted. See docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The harness and model that filed the task (`<harness>/<model>`, or the harness
    /// alone), from `add --agent` or `TASKS_AGENT` at creation; `None` when unknown.
    /// Stored and returned, never interpreted. Independent of `model`, which is the
    /// completion side. See docs/task-model.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// Who supplied the task: `user`, `agent` or `mixed`; `None` when unknown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<Origin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Set only by `tasks move`; see docs/project-operations.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<TaskId>,
    /// Set only by `tasks move`; see docs/project-operations.md
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<TaskId>,
    pub body: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refs: Vec<Ref>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
}

impl Task {
    /// First structural creation in logical history, including archived notes.
    pub(crate) fn creation_note_index(&self) -> Option<usize> {
        self.notes.iter().position(|note| {
            note.at == self.created
                && note.text == "created"
                && matches!(note.by.as_str(), "add" | "feedback")
        })
    }
}
