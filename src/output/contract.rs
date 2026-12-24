use crate::lanes::LaneRow;
use crate::model::{Complexity, Process, Size, Status, Task, TaskId};
use serde::Serialize;

#[derive(Serialize)]
pub struct InitOut {
    pub prefix: String,
    pub root: String,
    /// The records directory `init --records` paired the checkout with; omitted otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<String>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
}

#[derive(Serialize)]
pub struct MoveOut {
    pub id: String,
    pub from: String,
    pub recovery: String,
    pub attachments: Vec<String>,
    pub park: bool,
    pub inbound: Vec<String>,
    pub paths: std::collections::BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
}

/// One reason a decision list cannot run, and the list key or command that settles it.
#[derive(Serialize)]
pub struct RefusalOut {
    pub id: String,
    pub rule: String,
    pub settle: String,
}

#[derive(Serialize)]
pub struct BodyChange {
    pub id: String,
    pub diff: String,
}

#[derive(Serialize)]
pub struct CarriedOut {
    pub from: String,
    /// Assigned only when a run is being resumed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub parent: Option<String>,
    pub rewrites: Vec<String>,
    pub attachments: Vec<String>,
    pub park: bool,
}

#[derive(Serialize)]
pub struct DroppedOut {
    pub id: String,
    pub reason: String,
    pub released: Vec<String>,
}

#[derive(Serialize)]
pub struct ClosedOut {
    pub id: String,
    pub reason: String,
    pub open_depends: Vec<String>,
    pub released: Vec<String>,
}

#[derive(Serialize)]
pub struct InboundOut {
    pub id: String,
    pub dependents: Vec<String>,
}

#[derive(Serialize)]
pub struct WokenOut {
    pub id: String,
    pub shelves: Vec<String>,
}

/// `tasks migrate <list>` (docs/project-operations.md). `refusals` and `body_changes` appear on `--explain`.
#[derive(Serialize)]
pub struct MigrateOut {
    pub source: String,
    pub successor: String,
    /// `sha256:<64 hex>` of the list file.
    pub list: String,
    pub recovery: String,
    pub carried: Vec<CarriedOut>,
    pub dropped: Vec<DroppedOut>,
    pub closed: Vec<ClosedOut>,
    pub inbound: Vec<InboundOut>,
    pub woken: Vec<WokenOut>,
    pub unread_projects: Vec<String>,
    pub paths: std::collections::BTreeMap<String, Vec<String>>,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub refusals: Vec<RefusalOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub body_changes: Vec<BodyChange>,
    /// Titles for the pretty review, keyed by v1 id and, where assigned, new id. Not JSON.
    #[serde(skip)]
    pub titles: std::collections::BTreeMap<String, String>,
}

#[derive(Serialize)]
pub struct DraftOut {
    pub path: String,
    pub tasks: usize,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct RenameOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    pub prefix: String,
    pub previous: String,
    pub root: String,
    pub tasks: usize,
    pub parks: usize,
    pub escalations: usize,
    pub aliases: Vec<String>,
    pub recovery: String,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct IdOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim_fence_v1: Option<crate::claims::fence::Publication>,
    pub id: String,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct ExportOut {
    pub id: String,
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    pub integrity: crate::multipart::publication::Integrity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<crate::multipart::validate::Validation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct RawOut {
    pub bytes: Vec<u8>,
    pub warnings: Vec<String>,
}

/// Verified open blob handle streamed directly to stdout in bounded chunks.
pub struct RawStreamOut {
    pub obj: crate::attachments::blob::cache::VerifiedCacheObject,
    pub warnings: Vec<String>,
}

/// `doc <id>` with no target: the task's document inventory, in `show`'s row shape.
#[derive(Serialize)]
pub struct DocListOut {
    pub id: String,
    pub inventory: Vec<InventoryRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct DocOut {
    pub body: String,
    pub warnings: Vec<String>,
}

#[derive(Debug, serde::Serialize)]
pub struct CommitOut {
    pub committed: usize,
    pub paths: Vec<String>,
    pub warnings: Vec<String>,
}

/// `add`'s own shape: the id plus what happened to it. `add` is the one write that can
/// decline to write -- a sourced add whose origin and title already exist reuses that
/// record -- so the caller needs to tell a fresh id from an old one without parsing
/// warnings. Same `id, action, warnings` shape `feedback` already returns.
#[derive(Serialize)]
pub struct AddOut {
    pub id: String,
    /// `created`, or `reused` when `--source` matched an existing task.
    pub action: String,
    /// The creation note's timestamp; absent when `reused` wrote nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct RootOut {
    pub prefix: String,
    pub root: String,
    pub warnings: Vec<String>,
}

/// `tasks where` (docs/project-operations.md). Every project object carries `root`,
/// `checkout` and `records`; `linked` equals `kind == "linked"`.
#[derive(Serialize)]
pub struct WhereOut {
    pub project: Option<WhereProject>,
    pub holds_records: bool,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct WhereProject {
    pub prefix: String,
    pub root: String,
    pub checkout: String,
    pub records: String,
    pub kind: crate::repo::Kind,
    pub linked: bool,
    pub registered: bool,
    pub retired: bool,
    pub stage: Option<crate::repo::ProjectStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::palette::Rgb>,
    /// The truecolor shade for task IDs, present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_color: Option<crate::palette::Rgb>,
}

/// `tasks register`: one row per discovered entry it registered, or with `--explain`
/// would register.
#[derive(Serialize)]
pub struct RegisterOut {
    pub explain: bool,
    pub results: Vec<RegisterRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct RegisterRow {
    pub prefix: String,
    /// `in-tree`, `detached` or `linked`.
    pub kind: &'static str,
    pub records: String,
    pub checkout: String,
    /// The `tasks init` this row runs, as a person would type it.
    pub command: String,
    /// `would_register` (explain), `registered`, or `error`.
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// `tasks notices`: what this host must run to take up its synced records.
#[derive(Serialize)]
pub struct NoticesOut {
    pub notices: Vec<NoticeRow>,
}

#[derive(Serialize)]
pub struct NoticeRow {
    /// `unregistered` or `unadopted_rename`.
    pub kind: &'static str,
    /// The entry's prefix; for a rename, the new one.
    pub prefix: String,
    /// The prefix this host still registers, for a rename.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    pub command: String,
    pub detail: String,
}

#[derive(Serialize)]
pub struct ResolveOut {
    pub results: Vec<ResolveRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct IdentityRefreshOut {
    pub results: Vec<RefreshRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize, Default)]
pub struct RefreshRow {
    pub prefix: String,
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<EntrySnapshotRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Where the records of a project this host does not register are kept.
#[derive(Serialize)]
pub struct RoutedRow {
    pub prefix: String,
    pub records_host: String,
}

/// One input's answer (docs/task-model.md). Fields that do not apply are omitted.
#[derive(Serialize, Default)]
pub struct ResolveRow {
    pub input: String,
    pub kind: &'static str,
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<String>,
    /// The project's records directory; set whenever `root` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records: Option<String>,
    /// A named prefix's code checkout on this host, when its config, a registration whose
    /// records are gone, or the records route says where it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// A named prefix is registered here and its root does not exist.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// A named prefix is not registered here because its records moved to another host.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routed: Option<RoutedRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<EntryRow>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub records_store: Option<String>,
    /// The resolved project's identity color, when its config sets one and was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::palette::Rgb>,
    /// Derived xterm-256 stand-in; present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_256: Option<u8>,
    /// The truecolor shade for task IDs, present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<crate::locations::Via>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relpath: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<crate::locations::Candidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Serialize)]
pub struct EntryRow {
    pub config: String,
    pub records: String,
    pub checkout: String,
    pub kind: crate::repo::Kind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<EntrySnapshotRow>,
    pub shorthand: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    pub stage: Option<crate::repo::ProjectStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::palette::Rgb>,
    /// Derived xterm-256 stand-in; present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_256: Option<u8>,
    /// The truecolor shade for task IDs, present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retired: Option<crate::repo::Retirement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feedback: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freshness: Option<crate::catalogue::source::Freshness>,
}

#[derive(Serialize)]
pub struct EntrySnapshotRow {
    pub source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blob: Option<String>,
    pub refreshed: String,
}

#[derive(Serialize)]
pub struct ProjectRow {
    pub prefix: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    /// The project's identity color. Absent when it sets none or was not read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<crate::palette::Rgb>,
    /// Derived xterm-256 stand-in; present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_256: Option<u8>,
    /// The truecolor shade for task IDs, present exactly when color is present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id_color: Option<crate::palette::Rgb>,
    pub root: String,
    /// The registry's records pairing, else the root. Always present.
    pub records: String,
    /// In-tree, detached or linked; absent when the config could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<crate::repo::Kind>,
    pub reachable: bool,
    /// Present only for a reachable project.
    pub counts: Option<Counts>,
    /// Every task whatever its status, so it exceeds the sum of the open counts on
    /// purpose: this is the project's size. Absent for an unreachable project, the way
    /// `counts` is - nothing was scanned, which is not the same as a zero.
    pub total: Option<usize>,
    /// The most recent `updated` across every task, closed ones included: closing a task
    /// is activity. Absent when nothing was scanned, and when a scanned project holds no
    /// tasks at all.
    pub last_activity: Option<String>,
    /// The project's `[retired]` table, when it has one. Its counts stay in the row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retired: Option<crate::repo::Retirement>,
    /// The project's code checkout. Absent when the config could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checkout: Option<String>,
    /// Present only when `projects --sort focus` ranked the row.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub(crate) focus: Option<crate::activity::focus::ProjectScore>,
}

/// `group set` and `group rm`: the group, and the members it now has (set) or had (rm).
#[derive(Serialize)]
pub struct GroupOut {
    pub name: String,
    pub members: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct GroupMember {
    pub prefix: String,
    /// The registered root exists and holds a config: the test `projects` applies.
    pub reachable: bool,
    /// Pretty-only: the colour the member's config sets.
    #[serde(skip)]
    pub color: Option<crate::palette::Rgb>,
}

#[derive(Serialize)]
pub struct GroupRow {
    pub name: String,
    pub members: Vec<GroupMember>,
}

#[derive(Serialize)]
pub struct GroupsOut {
    pub groups: Vec<GroupRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct ProjectsOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) focus: Option<crate::activity::focus::Report>,
    pub projects: Vec<ProjectRow>,
    pub warnings: Vec<String>,
    /// Which columns the table shows. JSON carries every field either way, so column
    /// visibility never reaches the contract.
    #[serde(skip)]
    pub closed: bool,
    #[serde(skip)]
    pub paths: bool,
}

/// The weight columns a pretty links row shows between status and date, mirroring the
/// list table's priority, size, complexity and process. Unset fields render `-`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkWeight {
    pub priority: u8,
    pub size: Option<Size>,
    pub complexity: Option<Complexity>,
    pub process: Option<Process>,
}

impl LinkWeight {
    /// A resolved target's weight, read straight from its record.
    pub fn of(task: &Task) -> Self {
        Self {
            priority: task.priority,
            size: task.size,
            complexity: task.complexity,
            process: task.process,
        }
    }
}

#[derive(Serialize)]
pub struct DepInfo {
    pub id: String,
    #[serde(skip)]
    pub(crate) canonical_parent: Option<TaskId>,
    /// The single-hop lookup identity, including for an unresolved stored spelling.
    #[serde(skip)]
    pub canonical_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Typed, but serde still emits the same lowercase strings as before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    pub resolved: bool,
    /// Pretty-only: this dependency is one of the task's declared pieces.
    #[serde(skip)]
    pub piece: bool,
    /// Pretty-only: the target's weight columns; `None` when unresolved.
    #[serde(skip)]
    pub weight: Option<LinkWeight>,
}

#[derive(Serialize)]
pub struct Related {
    pub id: String,
    #[serde(skip)]
    pub(crate) canonical_parent: Option<TaskId>,
    pub title: String,
    /// Typed, but serde still emits the same lowercase strings as before.
    pub status: Status,
    pub updated: String,
    /// Pretty-only: the target's weight columns.
    #[serde(skip)]
    pub weight: LinkWeight,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Spec,
    Plan,
    Ref,
    Source,
    Attachment,
}

impl Origin {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec",
            Self::Plan => "plan",
            Self::Ref => "ref",
            Self::Source => "source",
            Self::Attachment => "attachment",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RowLocation {
    Path,
    Attachment,
    External,
    Opaque,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowStatus {
    Present,
    NotLocal,
    Missing,
    Pending,
    Special,
    Available,
    Unavailable,
    Unchecked,
}

impl RowStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::NotLocal => "not_local",
            Self::Missing => "missing",
            Self::Pending => "pending",
            Self::Special => "special",
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::Unchecked => "unchecked",
        }
    }
}

#[derive(Serialize)]
pub struct InventoryRow {
    pub origin: Origin,
    pub required: bool,
    pub reference: String,
    pub location: RowLocation,
    pub status: RowStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<crate::model::Relation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_found: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multipart: Option<MultipartRefOut>,
}

#[derive(Serialize)]
pub struct MultipartRefOut {
    pub name: String,
    pub parts: usize,
}

/// A command-time explanation over the existing task and host observations.
#[derive(Clone, Serialize)]
pub struct ActionExplanation {
    pub action: ActionKind,
    pub actor: ActionActor,
    pub available: bool,
    pub reasons: Vec<ActionEvidence>,
    pub signals: Vec<ActionEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<AnswerSubject>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<CurateWindow>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    PickUp,
    Resume,
    Assess,
    Reconsider,
    Curate,
    Answer,
    CloseGoal,
}

impl ActionKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::PickUp => "pick_up",
            Self::Resume => "resume",
            Self::Assess => "assess",
            Self::Reconsider => "reconsider",
            Self::Curate => "curate",
            Self::Answer => "answer",
            Self::CloseGoal => "close_goal",
        }
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionActor {
    Agent,
    Human,
}

impl ActionActor {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Human => "human",
        }
    }
}

#[derive(Clone, Serialize)]
pub struct ActionEvidence {
    pub code: &'static str,
    pub evidence: serde_json::Value,
}

#[derive(Clone, Serialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum AnswerSubject {
    Decision {
        task: TaskId,
        entry: String,
        kind: crate::entries::DecisionKind,
    },
    LatestNote {
        task: TaskId,
        note_index: usize,
    },
    AwaitingUser {
        task: TaskId,
    },
    Park {
        task: TaskId,
        host: String,
        at: String,
        next_step: String,
    },
}

#[derive(Clone, Serialize)]
pub struct LogicalResolution {
    pub id: String,
    #[serde(rename = "type")]
    pub entry_type: &'static str,
    pub at: String,
    pub by: String,
    pub subject: crate::entries::Subject,
    pub data: crate::entries::ResolutionData,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<crate::model::HarnessProvenance>,
}

#[derive(Clone, Serialize)]
pub struct OpenDependentRow {
    pub id: String,
    pub title: String,
}

#[derive(Clone, Serialize)]
pub struct OpenDependentsOut {
    pub tasks: Vec<OpenDependentRow>,
    pub complete: bool,
    pub unavailable_projects: Vec<String>,
    pub observed_at: String,
}

#[derive(Clone, Serialize)]
pub struct LogicalDecision {
    pub id: String,
    #[serde(rename = "type")]
    pub entry_type: &'static str,
    pub at: String,
    pub by: String,
    pub subject: crate::entries::Subject,
    pub data: crate::entries::DecisionData,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<crate::model::HarnessProvenance>,
    pub state: &'static str,
    pub resolution: Option<LogicalResolution>,
    pub seen_scope: Option<String>,
    pub scope_changed_since_open: Option<bool>,
    pub open_dependents: OpenDependentsOut,
}

#[derive(Serialize)]
pub struct DecisionOut {
    pub id: String,
    pub action: &'static str,
    pub replayed: bool,
    pub decision: LogicalDecision,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<LogicalResolution>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct PendingCoverage {
    pub complete: bool,
    pub unavailable_projects: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct PendingTaskRef {
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tldr: Option<String>,
    pub status: Status,
    pub project: String,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PendingItem {
    Decision {
        task: PendingTaskRef,
        opened_at: Option<String>,
        age_seconds: Option<u64>,
        decision: Box<LogicalDecision>,
    },
    LegacyWait {
        task: PendingTaskRef,
        opened_at: Option<String>,
        age_seconds: Option<u64>,
        source: &'static str,
        host: Option<String>,
        reason: Option<String>,
        text: Option<String>,
    },
}

#[derive(Serialize)]
pub struct PendingOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_projects: Option<crate::activity::focus::TopProjects>,
    pub observed_at: String,
    pub coverage: PendingCoverage,
    pub items: Vec<PendingItem>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Serialize)]
pub struct CurateWindow {
    pub older_than_days: i64,
}

/// Everything `show` says about one task, without the warnings, so `next` can embed it.
#[derive(Serialize)]
pub struct ShowFields {
    #[serde(skip)]
    pub(crate) links: super::links::LinkView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ActionExplanation>>,
    pub task: Task,
    /// SHA-256 of the physical task record read for this view.
    pub task_revision: String,
    pub needs_review: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<crate::review::ReviewReason>,
    #[serde(skip)]
    pub(crate) tag_colors: crate::tags::Colors,
    /// Pretty-only project colors by canonical prefix.
    #[serde(skip)]
    pub project_colors: ProjectColors,
    /// Move pointers display their stored IDs, so each uses its own resolved color.
    #[serde(skip)]
    pub moved_to_color: Option<crate::palette::Rgb>,
    #[serde(skip)]
    pub moved_from_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_found: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<DepInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_to: Vec<DepInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub follows_tasks: Vec<DepInfo>,
    /// Tasks whose `depends` names this one, open and closed; moved tombstones omitted.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dependents: Vec<Related>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub followed_by: Vec<Related>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wake_targets: Vec<DepInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_task: Option<DepInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<Related>,
    /// Pretty-only canonical ID of a missing parent.
    #[serde(skip)]
    pub unresolved_parent: Option<String>,
    /// The nearest lane at or above the task; omitted when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_lane: Option<TaskId>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Related>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub park: Option<ParkInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<crate::claims::Escalation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub periodic: Option<PeriodicInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<DeferredInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blobs: Vec<BlobInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub multipart: Vec<MultipartOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inventory: Vec<InventoryRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<LogicalDecision>,
}

#[derive(Serialize)]
pub struct ShowOut {
    #[serde(flatten)]
    pub fields: ShowFields,
    pub warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<ShowSummary>,
}

#[derive(Serialize)]
pub struct ShowSummary {
    pub byte_limit: usize,
    pub complete: bool,
    pub notes: ShowSummaryNotes,
    pub full: Vec<String>,
}

#[derive(Serialize)]
pub struct ShowSummaryNotes {
    pub total: usize,
    pub shown: usize,
    pub omitted: usize,
}

#[derive(Serialize)]
pub struct NextOut {
    pub next: Option<ShowFields>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub halts: Vec<HaltRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct HaltRow {
    pub id: String,
    pub title: String,
    pub owner: Option<String>,
    pub priority: u8,
    #[serde(skip)]
    pub present_locally: bool,
}

/// Each in-scope prefix's configured colour (docs/user-guide.md).
pub type ProjectColors = std::collections::HashMap<String, crate::palette::Rgb>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalWork {
    pub pieces: crate::goals::Pieces,
    pub unresolved_pieces: usize,
}

#[derive(Serialize, Clone)]
pub(crate) struct SearchMatch {
    pub score: f64,
    pub matched_fields: Vec<&'static str>,
}

/// Why a ranked read placed a row where it did. A row has one `score` at most, so the
/// two kinds are alternatives; JSON carries the payload's keys and no tag.
#[derive(Serialize, Clone)]
#[serde(untagged)]
pub(crate) enum RankEvidence {
    Focus(crate::activity::focus::Score),
    Search(SearchMatch),
}

#[derive(Serialize, Clone)]
pub struct TaskSummary {
    /// `None` on every row of a read that does not rank.
    #[serde(flatten)]
    pub(crate) evidence: Option<RankEvidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ActionExplanation>>,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tldr: Option<String>,
    #[serde(skip)]
    pub project_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<crate::style::Activity>,
    #[serde(skip)]
    pub goal_work: Option<GoalWork>,
    /// `hierarchy::is_goal` against the scan the row came from; always present, like
    /// `lane`, so a consumer need not rederive it from child counts.
    pub goal: bool,
    pub status: Status,
    pub priority: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complexity: Option<Complexity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<Process>,
    pub parallel: bool,
    /// Marked as a lane; always present, like `parallel`.
    pub lane: bool,
    /// The stored review flag; always present, like `parallel`.
    pub reviewed: bool,
    /// The stored wait-on-user marker; always present, like `reviewed`.
    pub awaiting_user: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// The row needs a look (docs/user-guide.md). Computed from the scan, never stored.
    pub needs_review: bool,
    /// Why the row needs a look (docs/user-guide.md); present exactly when
    /// `needs_review` is true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<crate::review::ReviewReason>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub created: String,
    pub updated: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip)]
    pub(crate) tag_colors: crate::tags::Colors,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::model::Origin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wake_on: Vec<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// The nearest lane at or above this task: its own id when it is a lane. Computed
    /// from the scan, never stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_lane: Option<TaskId>,
    pub child_count: usize,
    pub open_descendant_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub park: Option<ParkInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<crate::claims::Escalation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub periodic: Option<PeriodicInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<DeferredInfo>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClaimInfo {
    pub owner: String,
    pub session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    pub worktree: String,
    pub started: String,
    pub seen: String,
    pub live: bool,
    /// Why a held claim could not be judged from here (docs/ownership.md). `live`
    /// stays `true` for it, so consumers that read `false` as "free" stay safe.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unverified: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<String>,
}

/// One row of `tasks claims`: the claim as `prime` shows it, plus the id and the prefix
/// whose store holds it.
#[derive(Serialize)]
pub struct ClaimRow {
    pub id: String,
    pub prefix: String,
    #[serde(skip)]
    pub project_color: Option<crate::palette::Rgb>,
    #[serde(flatten)]
    pub claim: ClaimInfo,
}

/// `tasks claims`. No `warnings`: every store is read or the command fails, so there is
/// nothing partial to warn about (docs/ownership.md).
#[derive(Serialize)]
pub struct ClaimsOut {
    pub claims: Vec<ClaimRow>,
}

/// The park entry as JSON: everything but the title snapshot, which is the row's own
/// `title` (docs/task-model.md).
#[derive(Debug, Clone, Serialize)]
pub struct ParkInfo {
    pub at: String,
    pub next_step: String,
    pub waiting_on: crate::claims::WaitingOn,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<crate::claims::Reason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conditions: Option<crate::conditions::RunConditions>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<crate::pin::RefPin>,
    /// Present whenever the park declares pins; absent when it declares no check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validity: Option<crate::pin::ParkValidity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub awaited_decision: Option<crate::claims::AwaitedDecision>,
    pub session: String,
    pub owner: String,
    pub host: String,
    pub worktree: String,
}

/// A record's cadence and where it sits in the cycle (docs/task-model.md). `due_now` is carried
/// explicitly because an absent `due` cannot distinguish "not applicable" from "due now with
/// no anchor".
#[derive(Debug, Clone, Serialize)]
pub struct PeriodicInfo {
    pub every: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_done: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    pub due_now: bool,
}

/// One attachment as `show`, `next`, and `attach` report it. `path` is absolute.
#[derive(Serialize)]
pub struct FileInfo {
    pub name: String,
    pub path: String,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub member_of: Option<String>,
}

#[derive(Serialize)]
pub struct MultipartOut {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub parts: usize,
    pub catalog: String,
    pub caption: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BlobInfo {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub store: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached: Option<bool>,
}

#[derive(Serialize)]
pub struct AttachOut {
    pub id: String,
    pub files: Vec<FileInfo>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blobs: Vec<BlobInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multipart: Option<MultipartOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication: Option<crate::multipart::publication::Publication>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub validation: Option<crate::multipart::validate::Validation>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct ArchivePreview {
    pub id: String,
    pub source_sha256: String,
    pub archive_name: String,
    pub archive_bytes: u64,
    pub note_count: usize,
    pub record_bytes_before: u64,
    pub record_bytes_after: u64,
    pub eligible: bool,
    pub reasons: Vec<String>,
}

#[derive(Serialize)]
pub struct ArchiveApplyOut {
    pub id: String,
    pub source_sha256: String,
    pub archive_name: String,
    pub record_bytes_before: u64,
    pub record_bytes_after: u64,
    pub action: &'static str,
    pub verified: ArchiveVerified,
    pub warnings: Vec<String>,
}

/// What an apply proved about its own result, and the paths it wrote.
#[derive(Serialize)]
pub struct ArchiveVerified {
    pub invariants: Vec<&'static str>,
    pub written: Vec<String>,
}

#[derive(Serialize)]
pub struct DetachOut {
    pub id: String,
    pub name: String,
    pub path: String,
    /// False when the ledger alone recorded the detach: no file was present.
    pub removed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub publication: Option<crate::multipart::publication::Publication>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct BlobCheckOut {
    pub id: String,
    pub name: String,
    pub store: String,
    pub sha256: String,
    pub bytes: u64,
    pub state: &'static str,
    pub local_state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local_detail: Option<String>,
    pub remote_state: &'static str,
    pub remote_candidates: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ambiguous_names: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_detail: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct BlobRepairOut {
    pub id: String,
    pub name: String,
    pub store: String,
    pub sha256: String,
    pub bytes: u64,
    pub repaired_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preserved_path: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct BlobPruneOut {
    pub store: String,
    pub sha256: String,
    pub mode: &'static str,
    pub removed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified_remote_candidate: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct BlobGcOut {
    pub store: String,
    pub complete: bool,
    pub bases: Vec<crate::attachments::blob::reachability::ScanBasis>,
    pub gaps: Vec<String>,
    pub referenced_digests: Vec<String>,
    pub candidate_orphans: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ambiguous_names: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct BlobMigrateOut {
    pub id: String,
    pub name: String,
    pub store: String,
    pub sha256: String,
    pub bytes: u64,
    pub from_commit: String,
    pub publication: crate::multipart::publication::Publication,
    pub warnings: Vec<String>,
}

/// A record's deferral and whether the clock has spent it (docs/task-model.md). Named apart from
/// the raw `Task.defer` string so the two shapes never collide.
#[derive(Debug, Clone, Serialize)]
pub struct DeferredInfo {
    pub until: String,
    pub due: bool,
}

#[derive(Serialize, Clone)]
pub struct ParkedRow {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actions: Option<Vec<ActionExplanation>>,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tldr: Option<String>,
    #[serde(skip)]
    pub project_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<crate::style::Activity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Status>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<Size>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complexity: Option<Complexity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process: Option<Process>,
    pub parallel: bool,
    /// Marked as a lane; always present, like `parallel`.
    pub lane: bool,
    /// As on `TaskSummary`; omitted on an unresolved row, whose record is unread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<bool>,
    /// From the record; omitted on an unresolved row (docs/user-guide.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_review: Option<bool>,
    /// Omitted on an unresolved row, as `needs_review` is (docs/user-guide.md).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_reason: Option<crate::review::ReviewReason>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<crate::model::Origin>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub depends: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wake_on: Vec<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_lane: Option<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub child_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_descendant_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub park: Option<ParkInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wait: Option<crate::park_wait::ParkWait>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub escalation: Option<crate::claims::Escalation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub phase: Option<crate::model::Phase>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deferred: Option<DeferredInfo>,
    /// The quiet job's rows, on `quiet` alone; absent on an unresolved row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readiness: Option<crate::quiet_job::Readiness>,
}

#[derive(Serialize)]
pub struct ParkedOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_projects: Option<crate::activity::focus::TopProjects>,
    pub tasks: Vec<ParkedRow>,
    pub warnings: Vec<String>,
    /// `--by-project`: the pretty view's sections; JSON stays the flat `tasks`.
    #[serde(skip)]
    pub sections: Option<Vec<ProjectSection>>,
}

/// One section of a pretty listing grouped by project (`--by-project`): its heading and
/// the positions of its rows in the listing's own order.
pub struct ProjectSection {
    pub heading: String,
    pub color: Option<crate::palette::Rgb>,
    pub rows: Vec<usize>,
}

impl ProjectSection {
    /// The heading of the trailing section of park keys that are not task ids.
    pub const UNRESOLVED: &'static str = "unresolved (invalid id)";
}

#[derive(Serialize)]
pub struct QuietOut {
    pub tasks: Vec<ParkedRow>,
    pub warnings: Vec<String>,
}

/// `tasks quiet-check` (docs/quiet-jobs.md). `status` is the task's own; the rows say
/// nothing about a closed one.
#[derive(Serialize)]
pub struct QuietCheckOut {
    pub id: String,
    pub title: String,
    pub status: Status,
    /// The host the rows were observed on.
    pub host: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub park: Option<ParkInfo>,
    #[serde(flatten)]
    pub readiness: crate::quiet_job::Readiness,
    pub warnings: Vec<String>,
}

/// `tasks goals` (docs/user-guide.md).
#[derive(Serialize)]
pub struct GoalsOut {
    pub observed_at: String,
    pub park_evidence: ParkEvidence,
    pub goals: Vec<crate::goals::GoalRow>,
    pub warnings: Vec<String>,
}

/// Which date a pretty row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateColumn {
    Updated,
    Created,
    Due,
}

#[derive(Serialize)]
pub(crate) struct RecentOut {
    pub(crate) tasks: Vec<crate::recent::RecentRow>,
    pub(crate) warnings: Vec<String>,
    #[serde(skip)]
    pub(crate) colors: ProjectColors,
    #[serde(skip)]
    pub(crate) activity: Option<crate::activity::ActivityIndex>,
}

#[derive(Default, Serialize)]
pub struct SampleCounts {
    pub eligible: usize,
    pub drawn: usize,
}

#[derive(Serialize)]
pub struct ListOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) top_projects: Option<crate::activity::focus::TopProjects>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) focus: Option<crate::activity::focus::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample: Option<std::collections::BTreeMap<String, SampleCounts>>,
    pub tasks: Vec<TaskSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub halts: Vec<HaltRow>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub date: DateColumn,
    /// `--by-project`: the pretty view's sections; JSON stays the flat `tasks`.
    #[serde(skip)]
    pub sections: Option<Vec<ProjectSection>>,
}

#[derive(Serialize)]
pub struct TreeNode {
    #[serde(flatten)]
    pub summary: TaskSummary,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<TreeNode>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum TreeLayout {
    Ordinary,
    Filtered,
}

#[derive(Serialize)]
pub struct TreeOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) focus: Option<crate::activity::focus::Report>,
    pub nodes: Vec<TreeNode>,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub(crate) layout: TreeLayout,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeEdge {
    Child,
    Dependency,
}

impl TreeEdge {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Child => "child",
            Self::Dependency => "dependency",
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DependencyTreeState {
    Expanded {
        title: String,
        status: Status,
        children: Vec<DependencyTreeNode>,
    },
    Reference {
        title: String,
        status: Status,
    },
    Unresolved,
}

#[derive(Serialize)]
pub struct DependencyTreeNode {
    pub id: TaskId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<TreeEdge>,
    #[serde(flatten)]
    pub state: DependencyTreeState,
    #[serde(skip)]
    pub project_color: Option<crate::palette::Rgb>,
    #[serde(skip)]
    pub(crate) execution: Vec<ActionExplanation>,
}

#[derive(Serialize)]
pub struct DependencyTreeOut {
    pub root: Option<DependencyTreeNode>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontierOwner {
    User,
    Agent,
    Host,
}

impl FrontierOwner {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::User => "User",
            Self::Agent => "Agent",
            Self::Host => "Host",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontierEdgeKind {
    Child,
    Dependency,
    ParentContext,
    Piece,
}

#[derive(Serialize)]
pub(crate) struct FrontierEdge {
    pub from: TaskId,
    pub to: TaskId,
    pub kinds: std::collections::BTreeSet<FrontierEdgeKind>,
}

#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum FrontierEvidence {
    TaskField {
        task: TaskId,
        field: &'static str,
    },
    Park {
        task: TaskId,
        host: String,
        at: String,
        next_step: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<crate::claims::Reason>,
        #[serde(skip_serializing_if = "Option::is_none")]
        decision_id: Option<String>,
    },
    Decision {
        task: TaskId,
        entry: String,
        decision_kind: crate::entries::DecisionKind,
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pin: Option<crate::entries::Subject>,
    },
    Legacy(AnswerSubject),
    Evaluator(ActionEvidence),
}

#[derive(Serialize)]
pub(crate) struct FrontierRow {
    pub kind: &'static str,
    pub subject: TaskId,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<FrontierOwner>,
    pub evidence: Vec<FrontierEvidence>,
    pub affected: Vec<TaskId>,
    pub goals: Vec<TaskId>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FrontierGapCategory {
    Structural,
    HostEvidence,
}

#[derive(Serialize)]
pub(crate) struct FrontierGap {
    pub subject: TaskId,
    pub category: FrontierGapCategory,
    pub source: ActionEvidence,
}

#[derive(Serialize)]
pub(crate) struct FrontierCoverage {
    pub complete: bool,
    pub gaps: Vec<FrontierGap>,
}

#[derive(Serialize)]
pub struct FrontierOut {
    pub(crate) root: TaskId,
    pub(crate) host: String,
    pub(crate) observed_at: String,
    pub(crate) actions: Vec<FrontierRow>,
    pub(crate) waits: Vec<FrontierRow>,
    pub(crate) edges: Vec<FrontierEdge>,
    pub(crate) coverage: FrontierCoverage,
    pub(crate) warnings: Vec<String>,
    #[serde(skip)]
    pub(crate) colors: std::collections::BTreeMap<String, crate::palette::Rgb>,
}

#[derive(Serialize)]
pub struct TagRow {
    pub tag: String,
    /// An agreed meaning among contributors, or null when absent or disputed.
    pub meaning: Option<String>,
    #[serde(skip)]
    pub(crate) color: Option<crate::palette::Rgb>,
    pub count: usize,
    /// Count per project; one key in local scope.
    pub projects: std::collections::BTreeMap<String, usize>,
}

#[derive(Serialize)]
pub struct TagsOut {
    pub tags: Vec<TagRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct TagDefinitionRow {
    pub(crate) tag: String,
    #[serde(flatten)]
    pub(crate) definition: crate::tags::Definition,
}

#[derive(Serialize)]
pub struct TagDefinitionsOut {
    pub(crate) checked: bool,
    pub(crate) definitions: Vec<TagDefinitionRow>,
    pub(crate) warnings: Vec<String>,
}

/// One task's link to a document: through its `spec`, its `plan`, or a `--ref` entry,
/// which names its handle.
#[derive(Serialize)]
pub struct DocLink {
    pub id: String,
    pub status: String,
    pub via: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
}

#[derive(Serialize)]
pub struct DocRow {
    pub project: String,
    /// Document kind from the configured root or the stored path. See `docs --kind`.
    pub kind: &'static str,
    /// Relative to the project's records directory, as a task stores the link.
    pub path: String,
    /// The absolute path, to open the document.
    pub file: String,
    /// The first level-one heading, else the file's stem.
    pub title: String,
    /// Tasks of every status, in id order.
    pub tasks: Vec<DocLink>,
}

#[derive(Serialize)]
pub struct DocsOut {
    pub docs: Vec<DocRow>,
    pub warnings: Vec<String>,
    /// A registry-wide scope: pretty paths then name their project.
    #[serde(skip)]
    pub wide: bool,
}

#[derive(Serialize, Default)]
pub struct Counts {
    pub idea: usize,
    pub todo: usize,
    pub doing: usize,
    pub blocked: usize,
    pub shelved: usize,
    pub done: usize,
    pub dropped: usize,
    pub moved: usize,
}

/// What `prime` says about the cadences that are not yet due (docs/task-model.md). Due records are
/// work, not schedule, and are counted nowhere here.
#[derive(Serialize, Default)]
pub struct PeriodicSummary {
    pub scheduled: usize,
    pub next_due: Option<String>,
    /// Pretty-only, like `PrimeOut::closed`: calendar days from the command's captured
    /// `now` to `next_due` (docs/task-model.md), so the line can say "in 7d" without reaching for a
    /// second clock.
    #[serde(skip)]
    pub in_days: Option<i64>,
}

/// The `prime` line for deferrals: what is waiting, the soonest date, and
/// what has come due but still carries its date — the revisit queue.
#[derive(Serialize, Default)]
pub struct DeferredSummary {
    pub waiting: usize,
    pub next: Option<String>,
    pub in_days: Option<i64>,
    pub due: usize,
}

#[derive(Serialize)]
pub struct PrimeSummary {
    pub byte_limit: usize,
    pub complete: bool,
    pub sections: std::collections::BTreeMap<&'static str, PrimeSection>,
    pub full: Vec<String>,
}

#[derive(Serialize)]
pub struct PrimeSection {
    pub total: usize,
    pub shown: usize,
    pub omitted: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_omitted: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub descendants_omitted: Option<usize>,
}

#[derive(Serialize)]
pub struct PrimeOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<PrimeSummary>,
    /// The local project; null under --all-projects and --group.
    pub prefix: Option<String>,
    /// The group under --group; absent otherwise. `prefix` is then null.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Every prefix in scope; one entry locally.
    pub projects: Vec<String>,
    #[serde(skip)]
    pub project_colors: ProjectColors,
    pub counts: Counts,
    pub periodic: PeriodicSummary,
    pub deferred: DeferredSummary,
    pub(crate) recent: Vec<crate::recent::PrimeRecentRow>,
    /// Pretty-only, like `ProjectsOut`: JSON always carries every count.
    #[serde(skip)]
    pub closed: bool,
    pub ready: Vec<TaskSummary>,
    pub parked: Vec<ParkedRow>,
    pub doing: Vec<TaskSummary>,
    /// Every open lane in scope; always present, `[]` without lanes.
    pub lanes: Vec<LaneRow>,
    pub roadmap: Vec<TreeNode>,
    pub closeout: Vec<TaskSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub halts: Vec<HaltRow>,
    pub warnings: Vec<String>,
}

/// `tasks lanes` (docs/user-guide.md).
#[derive(Serialize)]
pub struct LanesOut {
    pub lanes: Vec<LaneRow>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct GraphOut {
    pub format: String,
    pub text: String,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct Finding {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub id: Option<String>,
    pub file: String,
    pub kind: String,
    pub detail: String,
}

/// `tasks retire` / `tasks unretire`: the project and its declaration after the command.
#[derive(Serialize)]
pub struct RetireOut {
    pub prefix: String,
    pub retired: Option<crate::repo::Retirement>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct FeedbackOut {
    pub id: String,
    pub action: String,
    pub path: String,
    /// The `at` of the occurrence note this run wrote (`created` or `feedback from`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct CheckOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub growth: Option<Vec<crate::growth::GrowthRow>>,
    pub errors: Vec<Finding>,
    pub warnings: Vec<Finding>,
}

/// Whether a blockers row needs the person: `user` only on recorded evidence (a park
/// waiting on the user, or a reviewed idea marked awaiting the user); never "actionable".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Attention {
    User,
    Unknown,
}

/// Where the park and claim evidence on blockers rows came from: this host's stores only.
#[derive(Serialize)]
pub struct ParkEvidence {
    pub host: String,
    pub scope: &'static str,
}

/// One ranked prerequisite (blocker-ranking spec, initial output contract).
#[derive(Serialize)]
pub struct BlockerRow {
    pub rank: usize,
    pub id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tldr: Option<String>,
    #[serde(skip)]
    pub project_color: Option<crate::palette::Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub activity: Option<crate::style::Activity>,
    pub status: Status,
    pub priority: u8,
    /// Null for an out-of-scope target that is not a lane: its children were not scanned.
    pub goal: Option<bool>,
    pub cycle: bool,
    pub direct_work_count: usize,
    pub transitive_work_count: usize,
    pub direct_goal_count: usize,
    pub transitive_goal_count: usize,
    pub direct_work_by_status: crate::blockers::WorkByStatus,
    pub transitive_work_by_status: crate::blockers::WorkByStatus,
    pub dependencies_cleared_direct_count: usize,
    /// Committed (todo, doing, blocked) transitive work: the rank's first impact key.
    pub transitive_committed_count: usize,
    /// Committed direct dependents whose dependency set this row alone still holds open.
    pub committed_cleared_count: usize,
    /// The most urgent priority among the committed work waiting on this row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_waiting_priority: Option<u8>,
    pub unmet_dependency_count: usize,
    pub unresolved_dependency_count: usize,
    /// Rows this in-scope row waits on, whose counts already include its impact; absent
    /// on a root blocker, a cycle member and an out-of-scope row.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub counted_through: Vec<TaskId>,
    pub attention: Attention,
    pub awaiting_user: bool,
    /// The task's declared resource needs; never the park's host requirement.
    pub task_needs: Vec<String>,
    /// A deferral still in the future.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub park: Option<ParkInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub direct_examples: Vec<TaskId>,
}

#[derive(Serialize)]
pub struct BlockersOut {
    pub observed_at: String,
    pub coverage: crate::blockers::Coverage,
    pub park_evidence: ParkEvidence,
    pub goal_detection: &'static str,
    pub ranking: &'static str,
    pub total: usize,
    /// Rows that wait on no other row; they rank ahead of every folded row.
    pub roots: usize,
    /// Rows that count through another row (`counted_through`).
    pub folded: usize,
    pub shown: usize,
    pub omitted: usize,
    pub limit: usize,
    pub blockers: Vec<BlockerRow>,
    pub unresolved: Vec<crate::blockers::UnresolvedDependency>,
    pub cycles: Vec<Vec<TaskId>>,
    pub warnings: Vec<String>,
    /// The warnings pretty output prints: `warnings` less those its footer restates.
    #[serde(skip)]
    pub pretty_warnings: Vec<String>,
}

#[derive(Serialize)]
pub struct AttachmentEligibilityOut {
    pub version: u8,
    pub records: std::path::PathBuf,
    pub prefix: String,
    pub config_sha256: String,
    pub attachments: Vec<crate::attachments::EligibilityRow>,
}

#[derive(Serialize, serde::Deserialize)]
pub struct IntentOut {
    #[serde(flatten)]
    pub fields: serde_json::Value,
    pub warnings: Vec<String>,
}

/// One variant per command payload. Later tasks add variants; `pretty` grows with them.
#[derive(Serialize)]
#[serde(untagged)]
pub enum Output {
    Intent(IntentOut),
    Decay(crate::decay::report::DecayReport),
    Revive(crate::decay::report::ReviveReport),
    RecordsPush(crate::records_sync::PushReceipt),
    RecordsRoute(crate::records_sync::route::Receipt),
    RecordsBackup(crate::records_sync::BackupReceipt),
    RetainedState(crate::retained::state::RetainedState),
    RetainedMutation(crate::retained::model::MutationResult),
    AttachmentEligibility(AttachmentEligibilityOut),
    Init(InitOut),
    Rename(RenameOut),
    Move(MoveOut),
    MigrateDraft(DraftOut),
    Migrate(MigrateOut),
    Id(IdOut),
    Commit(CommitOut),
    Add(AddOut),
    Root(RootOut),
    Where(WhereOut),
    Resolve(ResolveOut),
    Register(RegisterOut),
    Notices(NoticesOut),
    IdentityRefresh(IdentityRefreshOut),
    Projects(ProjectsOut),
    Group(GroupOut),
    Groups(GroupsOut),
    Show(Box<ShowOut>),
    Doc(DocOut),
    DocList(DocListOut),
    Raw(RawOut),
    #[serde(skip)]
    RawStream(RawStreamOut),
    Export(ExportOut),
    Next(Box<NextOut>),
    Recent(RecentOut),
    List(ListOut),
    Pending(PendingOut),
    Decision(Box<DecisionOut>),
    Parked(ParkedOut),
    Quiet(QuietOut),
    QuietCheck(Box<QuietCheckOut>),
    Goals(GoalsOut),
    Claims(ClaimsOut),
    Prime(Box<PrimeOut>),
    Lanes(LanesOut),
    Blockers(Box<BlockersOut>),
    Graph(GraphOut),
    Check(CheckOut),
    Tree(TreeOut),
    DependencyTree(DependencyTreeOut),
    Frontier(FrontierOut),
    Tags(TagsOut),
    TagDefinitions(TagDefinitionsOut),
    Docs(DocsOut),
    Feedback(FeedbackOut),
    Attach(AttachOut),
    ArchivePreview(ArchivePreview),
    ArchiveApply(ArchiveApplyOut),
    Detach(DetachOut),
    BlobCheck(BlobCheckOut),
    BlobRepair(BlobRepairOut),
    BlobPrune(BlobPruneOut),
    BlobGc(BlobGcOut),
    BlobMigrate(BlobMigrateOut),
    Retire(RetireOut),
}
