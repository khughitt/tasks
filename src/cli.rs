use clap::{Args, Parser, Subcommand};
use clap_complete::{ArgValueCandidates, ArgValueCompleter};
use std::path::PathBuf;

use crate::complete::ValueSet;

/// Whether `arg` names a task or project: its value name is `ID` or `REF`, the CLI
/// surface's `ref` kind. A tombstone's retry hint rewrites only these.
pub fn takes_ref(arg: &clap::Arg) -> bool {
    arg.get_value_names()
        .and_then(|names| names.first())
        .is_some_and(|name| matches!(name.as_str(), "ID" | "REF"))
}

#[derive(Parser, Debug)]
#[command(
    name = "tasks",
    version = env!("TASKS_VERSION"),
    about = "File-based task tracker for projects and agents"
)]
pub struct Cli {
    /// Run as if started in this directory.
    #[arg(short = 'C', global = true, value_name = "DIR")]
    pub dir: Option<PathBuf>,
    /// JSON output (the default; the explicit form of TASKS_FORMAT=json).
    #[arg(long, global = true, conflicts_with = "pretty")]
    pub json: bool,
    /// Human-readable output instead of JSON (also TASKS_FORMAT=pretty).
    #[arg(long, global = true)]
    pub pretty: bool,
    /// Color pretty output: auto (when the stream is a terminal), always, or never.
    /// Also TASKS_COLOR. Off unless asked for; never applies to JSON.
    #[arg(
        long,
        global = true,
        value_name = "WHEN",
        add = ArgValueCandidates::new(crate::complete::colors),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub color: Option<String>,
    /// Show pretty table headers, overriding TASKS_HEADERS and config output.headers (default: false).
    /// TASKS_HEADERS accepts true or false. Never decorates JSON.
    #[arg(long, global = true, conflicts_with = "no_headers")]
    pub headers: bool,
    /// Hide pretty table headers, overriding TASKS_HEADERS and config output.headers.
    #[arg(long, global = true)]
    pub no_headers: bool,
    #[command(subcommand)]
    pub command: Command,
}

/// The key the pretty goals table leaves out: sort orders, columns and attention flags,
/// in clap's header and literal styles, each flag painted as the table paints it.
fn goals_after_help() -> String {
    use clap::builder::styling::{AnsiColor, Style, Styles};
    let styles = Styles::default();
    let header = |text: &str| {
        format!(
            "{}{text}{}",
            styles.get_header().render(),
            styles.get_header().render_reset()
        )
    };
    let literal = |text: &str, width: usize| {
        let style = styles.get_literal();
        format!(
            "{}{text}{}{}",
            style.render(),
            style.render_reset(),
            " ".repeat(width.saturating_sub(text.chars().count()))
        )
    };
    let flag = |text: &str, style: Style, width: usize| {
        format!(
            "{}{text}{}{}",
            style.render(),
            style.render_reset(),
            " ".repeat(width - text.len())
        )
    };
    let stall_days = crate::goals::STALL_AFTER.whole_days();
    let closed_days = crate::goals::CLOSED_WINDOW.whole_days();
    let yellow = Style::new().fg_color(Some(AnsiColor::Yellow.into()));
    let red = Style::new().fg_color(Some(AnsiColor::Red.into()));
    let urgent = red.bold();
    format!(
        "{sort} (--reverse flips every key; closed goals stay last)
  {project}project A–Z, then newest activity first (default)
  {activity}newest activity first
  {priority}priority P0 first, then newest activity first
  Open ties: larger work total, then id; closed ties: id. --closed adds the goals
  closed in the last {closed_days} days, ordered and dated by closure.

{columns}
  {work}done/total committed descendants and declared pieces
  {ideas}+N uncommitted ideas among them
  {deps}satisfied/total prerequisites outside the goal
  {unres}?N prerequisites no record answers
  {active}newest update on the goal or any member (closed rows: closure date)
  Counter columns appear only when some row has a value; narrow terminals move
  columns into labelled lines under each row.

{attention}
  {stalled}doing work with no update for {stall_days} days, nothing held, no named wait
  {blocked}blocked members, or a paused lane around them
  {you}parked waiting on you, or awaiting your decision
  Parks and claims are this host's evidence; other hosts' are not seen.",
        sort = header("Sort orders"),
        project = literal("project", 10),
        activity = literal("activity", 10),
        priority = literal("priority", 10),
        columns = header("Columns"),
        work = literal("work", 8),
        ideas = literal("ideas", 8),
        deps = literal("deps", 8),
        unres = literal("unres", 8),
        active = literal("active", 8),
        attention = header("Attention"),
        stalled = flag("N stalled (id, Nd)", yellow, 21),
        blocked = flag("N blocked (id)", red, 21),
        you = flag("N you (id)", urgent, 21),
    )
}

fn parse_task_revision(value: &str) -> Result<String, String> {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Ok(value.to_owned());
    }
    Err("task revision must be a lowercase SHA-256 digest".into())
}

#[derive(Args, Debug)]
pub(crate) struct AttachArgs {
    /// The files to copy, or a single `-` for stdin (which needs --name).
    #[arg(required_unless_present = "clipboard", conflicts_with = "clipboard")]
    pub(crate) source: Vec<String>,
    /// Read an image from the Wayland clipboard through wl-paste.
    #[arg(long)]
    pub(crate) clipboard: bool,
    /// Store one UTF-8 text source as bounded parts and a catalog.
    #[arg(long, conflicts_with = "clipboard")]
    pub(crate) multipart: bool,
    /// Single source only: [A-Za-z0-9._-], at most 128 bytes, not starting with '.'.
    #[arg(long)]
    pub(crate) name: Option<String>,
    /// One line saying what the file shows, kept in the ledger note.
    #[arg(long)]
    pub(crate) caption: Option<String>,
    /// Append one note after the attachment ledger entries. Repeat to append more in order.
    #[arg(long = "note", value_name = "TEXT")]
    pub(crate) notes: Vec<String>,
    #[command(flatten)]
    pub(crate) revisions: WriteRevisions,
    /// Stamp each caller note with this session's harness provenance.
    #[arg(long)]
    pub(crate) stamp: bool,
}

/// Optimistic preconditions for a guarded publication.
#[derive(clap::Args, Debug, Default)]
pub struct WriteRevisions {
    /// Write only if the task revision from show --json still matches.
    #[arg(long, value_name = "SHA256", value_parser = parse_task_revision)]
    pub(crate) expect_task_revision: Option<String>,
    /// Also require the same set and revisions of direct child records.
    #[arg(long, value_name = "SHA256", value_parser = parse_task_revision, requires = "expect_task_revision")]
    pub(crate) expect_task_children_revision: Option<String>,
}

/// A task note can additionally depend on its direct parent's record.
#[derive(clap::Args, Debug)]
pub struct NoteRevisions {
    #[command(flatten)]
    pub(crate) task: WriteRevisions,
    /// Also require the same revision of the task's direct same-project parent.
    #[arg(long, value_name = "SHA256", value_parser = parse_task_revision, requires = "expect_task_revision")]
    pub(crate) expect_task_parent_revision: Option<String>,
}

/// The four read scopes: the current project (no flag), one named registered project,
/// the members of a project group, or every reachable one. `--project` opens the registered root through the
/// same path `add --project` uses, so a worktree of that prefix does not displace it.
#[derive(Args, Debug)]
pub struct ScopeArgs {
    /// Read this registered project instead of the current one; needs no local project.
    #[arg(
        long,
        conflicts_with = "all_projects",
        add = ArgValueCandidates::new(crate::complete::prefixes)
    )]
    pub project: Option<String>,
    /// Every reachable registered project; needs no local project.
    #[arg(long)]
    pub all_projects: bool,
    /// The members of this project group (`tasks groups`); needs no local project.
    #[arg(
        long,
        value_name = "NAME",
        conflicts_with_all = ["project", "all_projects"],
        add = ArgValueCandidates::new(crate::complete::groups)
    )]
    pub group: Option<String>,
}

#[derive(Args, Debug)]
pub(crate) struct TagsArgs {
    /// Count over tasks of this status instead (repeatable).
    #[arg(
        long = "status",
        add = ArgValueCandidates::new(crate::complete::statuses),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub(crate) statuses: Vec<String>,
    /// List every effective definition in this project, including unused tags.
    #[arg(long, conflicts_with_all = ["statuses", "all_projects", "group"])]
    pub(crate) definitions: bool,
    #[command(flatten)]
    pub(crate) scope: ScopeArgs,
}

#[derive(Args, Debug)]
pub(crate) struct RecentArgs {
    /// Look back this many days or weeks; 0d includes all recorded history.
    #[arg(long, value_name = "AGE", default_value = "14d", value_parser = crate::defer::parse_age)]
    pub(crate) since: i64,
    /// At most this many tasks.
    #[arg(short = 'n', long, value_name = "N", default_value_t = 10)]
    pub(crate) limit: usize,
    #[command(flatten)]
    pub(crate) scope: ScopeArgs,
}

/// Global selection before projecting an ordinary tree.
#[derive(Args, Debug, Default)]
pub(crate) struct TreeSelection {
    /// Select this status (repeatable); an explicit status can select closed tasks.
    #[arg(
        long = "status",
        value_name = "STATUS",
        add = ArgValueCandidates::new(crate::complete::statuses),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub(crate) statuses: Vec<String>,
    /// Rank by recent sessions and effort before nesting selected tasks.
    #[arg(long, value_parser = ["focus"], conflicts_with = "deps")]
    pub(crate) sort: Option<String>,
    /// Reverse the chosen order before limiting.
    #[arg(long, conflicts_with = "deps")]
    pub(crate) reverse: bool,
    /// At most this many matches across all projects.
    #[arg(short = 'n', long, value_name = "N", conflicts_with = "deps")]
    pub(crate) limit: Option<usize>,
}

/// `quiet`: the parked runs waiting on a quiet host, and the conditions they are filtered by.
#[derive(Args, Debug)]
pub struct QuietArgs {
    /// At most this many briefs.
    #[arg(short = 'n', long, value_name = "N")]
    pub limit: Option<usize>,
    /// One registered project instead of all of them.
    #[arg(
        long,
        conflicts_with_all = ["all_projects", "group"],
        add = ArgValueCandidates::new(crate::complete::prefixes)
    )]
    pub project: Option<String>,
    /// The default; accepted for consistency with other read commands.
    #[arg(long)]
    pub all_projects: bool,
    /// The members of this project group instead of all of them.
    #[arg(
        long,
        value_name = "NAME",
        conflicts_with = "all_projects",
        add = ArgValueCandidates::new(crate::complete::groups)
    )]
    pub group: Option<String>,
    /// Only runs an unattended session can carry out here tonight: no person present,
    /// no desktop session, not every harness session closed, this host covered, and no
    /// invalidated pin.
    #[arg(long, conflicts_with = "stale")]
    pub overnight: bool,
    /// Only runs declaring this condition, in `park --require`'s grammar (repeatable);
    /// a run must declare every one.
    #[arg(long, value_name = "COND", add = ArgValueCompleter::new(crate::complete::require))]
    pub require: Vec<String>,
    /// Only runs that cover this host.
    #[arg(long, value_name = "NAME")]
    pub host: Option<String>,
    /// Only runs with an invalidated pin.
    #[arg(long, conflicts_with_all = ["valid_only", "overnight"])]
    pub stale: bool,
    /// Leave out runs with an invalidated pin.
    #[arg(long)]
    pub valid_only: bool,
}

/// `park`: set a task down with its next step, waiting party, reason, and optional linked decision.
#[derive(Args, Debug)]
pub struct ParkArgs {
    #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
    pub id: String,
    /// The one concrete next step, on one line.
    pub next_step: String,
    /// Who the task waits on: user or agent.
    #[arg(
        long,
        default_value = "agent",
        value_name = "WHO",
        add = ArgValueCandidates::new(crate::complete::waiting_on),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub waiting_on: String,
    /// Why the work stopped: review, decision, approval, environment, dependency,
    /// session, capability, or quiet. Optional; absent means not recorded.
    #[arg(
        long,
        value_name = "WHY",
        add = ArgValueCandidates::new(crate::complete::reason),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub reason: Option<String>,
    /// With --reason capability: the rating the work actually needs. Written to the
    /// record and, when waiting on the agent, to the shared store as an escalation.
    #[arg(
        long,
        value_name = "LEVEL",
        add = ArgValueCandidates::new(crate::complete::complexities),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub complexity: Option<String>,
    /// With --reason quiet: a condition the queued run needs (repeatable). Without any,
    /// the run needs an idle host and no person. Tokens: idle, unattended, user-present,
    /// tty, tty-preferred, wayland, records-exclusive, sessions-idle[=all|HARNESS,...],
    /// sessions-exited[=all|HARNESS,...], stop-service=NAME,..., host=current|all|NAME.
    #[arg(long, value_name = "COND", add = ArgValueCompleter::new(crate::complete::require))]
    pub require: Vec<String>,
    /// A ref the queued work was prepared against (repeatable), as
    /// [PROJECT:]REF@COMMIT[:PATH,...]. The park is flagged stale when the ref moves past
    /// COMMIT, or touches a PATH when paths are given. For an exact quiet main pin
    /// use [PROJECT:]refs/heads/main@COMMIT+hold=TASK-ID with a blocked merge-hold
    /// related to this run in the target project (detached records only).
    #[arg(long, value_name = "SPEC")]
    pub pin: Vec<String>,
    /// With --reason quiet: expected wall-clock minutes once started, 1 to 1440.
    /// Required with that reason unless --declaration states them; refused with any other.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=1440))]
    pub minutes: Option<u32>,
    /// With --reason quiet: the job's quiet-job.v1 file, validated, attached and bound to
    /// the task record. A later park without this keeps the bound declaration.
    #[arg(long, value_name = "PATH")]
    pub declaration: Option<PathBuf>,
    /// Linked decision UUIDv4 (required on --waiting-on user --reason review|decision|approval unless opening inline).
    #[arg(long, value_name = "UUID")]
    pub decision: Option<String>,
    /// Inline-open decision kind when parking on a human request.
    #[arg(
        long,
        value_name = "KIND",
        add = ArgValueCandidates::new(crate::complete::decision_kinds),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub decision_kind: Option<String>,
    /// Inline-open decision origin when parking on a human request.
    #[arg(long, value_name = "ORIGIN")]
    pub decision_origin: Option<String>,
    /// Inline-open decision text when parking on a human request.
    #[arg(long, value_name = "TEXT")]
    pub decision_text: Option<String>,
    /// Artifact pin repository label for an inline-open or verified decision link.
    #[arg(long, value_name = "REPO")]
    pub artifact_repo: Option<String>,
    /// Artifact pin normalized relative path for an inline-open or verified decision link.
    #[arg(long, value_name = "RELPATH")]
    pub artifact_path: Option<String>,
    /// Artifact pin Git commit hash for an inline-open or verified decision link.
    #[arg(long, value_name = "COMMIT")]
    pub artifact_commit: Option<String>,
    /// Artifact pin SHA-256 digest for an inline-open or verified decision link.
    #[arg(long, value_name = "SHA256")]
    pub artifact_sha256: Option<String>,
    /// Actor attributed to an inline-open decision; defaults to configured owner when direct.
    #[arg(long, value_name = "ACTOR")]
    pub by: Option<String>,
    /// Source citation for a relayed inline-open decision; requires explicit --by.
    #[arg(long, value_name = "SOURCE")]
    pub source: Option<String>,
    /// With --waiting-on agent --reason dependency: watch one open decision on a foreign task,
    /// formatted as `<task-id>:<decision-uuid>`.
    #[arg(long, value_name = "TARGET")]
    pub on_decision: Option<String>,
}

/// `blockers`: the scope it counts dependents in, and how many ranked rows to show.
#[derive(Args, Debug)]
pub struct BlockersArgs {
    /// At most this many ranked rows; 0 keeps only the totals, coverage and diagnostics.
    #[arg(short = 'n', long, value_name = "N", default_value_t = 20)]
    pub limit: usize,
    #[command(flatten)]
    pub scope: ScopeArgs,
}

/// Everything `list` selects by, shared with `search`: statuses, record filters, order,
/// the parked/periodic/deferred modes, and scope.
#[derive(Args, Debug)]
#[command(group(clap::ArgGroup::new("multi_project_scope").args(["all_projects", "group"])))]
pub struct ListArgs {
    /// Include a read-only explanation of available actions on each task.
    #[arg(long)]
    pub actions: bool,
    /// Only pending human decisions and legacy human waits, oldest first.
    #[arg(long, conflicts_with_all = ["sort", "reverse", "parked", "waiting_on", "periodic", "deferred", "actions"])]
    pub pending: bool,
    /// Only tasks with an entry whose stored reference exactly matches this value.
    #[arg(long = "ref")]
    pub reference: Option<String>,
    /// Only tasks whose stored plan exactly matches this value; never fetched or resolved.
    #[arg(long)]
    pub plan: Option<String>,
    /// Filter by status (repeatable): idea, todo, doing, blocked, shelved, done, dropped, or moved.
    #[arg(
        long = "status",
        value_name = "STATUS",
        add = ArgValueCandidates::new(crate::complete::statuses),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub statuses: Vec<String>,
    #[command(flatten)]
    pub filter: FilterArgs,
    /// Order: priority (then last activity), updated, or created (most recent
    /// first). Use focus for recent sessions and effort. Pretty rows show
    /// the date sorted on, else last activity.
    #[arg(
        long,
        default_value = "priority",
        add = ArgValueCandidates::new(crate::complete::sorts),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub sort: String,
    /// Reverse the chosen order.
    #[arg(long)]
    pub reverse: bool,
    /// Group rows into sections by project, A-Z by prefix, after the order and -n apply
    /// (--pretty only).
    #[arg(long, conflicts_with = "pending")]
    pub by_project: bool,
    /// Only parked tasks, most recently parked first.
    #[arg(long, conflicts_with_all = ["sort", "reverse"])]
    pub parked: bool,
    /// With --parked, only parks waiting on this party: user or agent.
    #[arg(
        long,
        requires = "parked",
        conflicts_with_all = ["sort", "reverse"],
        value_name = "WHO",
        add = ArgValueCandidates::new(crate::complete::waiting_on),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub waiting_on: Option<String>,
    /// Only tasks with a cadence, soonest due first, at any status.
    #[arg(long, conflicts_with_all = ["sort", "reverse", "parked"])]
    pub periodic: bool,
    /// Only deferred tasks, soonest date first; due ones lead.
    #[arg(long, conflicts_with_all = ["sort", "reverse", "parked", "periodic"])]
    pub deferred: bool,
    /// At most this many, after every filter and the chosen order.
    #[arg(short = 'n', long, value_name = "N")]
    pub limit: Option<usize>,
    /// Narrow --all-projects or --group to its N highest-focus projects before filtering.
    #[arg(
        long,
        value_name = "N",
        requires = "multi_project_scope",
        conflicts_with = "project"
    )]
    pub top_projects: Option<usize>,

    #[command(flatten)]
    pub scope: ScopeArgs,
}

impl ListArgs {
    /// The pretty-only display switches given, in canonical order.
    pub fn active_pretty_flags(&self) -> Vec<&'static str> {
        [("--by-project", self.by_project)]
            .into_iter()
            .filter_map(|(flag, on)| on.then_some(flag))
            .collect()
    }

    /// The refusal for pretty-only display switches under JSON output, naming each one.
    pub fn pretty_only_error(&self) -> Option<crate::error::Error> {
        let flags = self.active_pretty_flags();
        let (last, rest) = flags.split_last()?;
        let (named, verb) = if rest.is_empty() {
            (last.to_string(), "requires")
        } else {
            (format!("{} and {last}", rest.join(", ")), "require")
        };
        Some(crate::error::Error::RequiresPretty(format!(
            "{named} {verb} --pretty (or TASKS_FORMAT=pretty); JSON output stays flat"
        )))
    }
}

/// Selection over record fields, shared by `list` and `ready`. Repeats of one flag widen
/// (any of them); different flags narrow (all of them); `--tag` is all-of.
#[derive(Args, Debug, Default, Clone)]
pub struct PriorityFilterArgs {
    /// Only tasks of this priority (repeatable). Repeats of one filter widen; different
    /// filters narrow.
    #[arg(
        short = 'p',
        long = "priority",
        value_name = "N",
        value_parser = clap::value_parser!(u8).range(0..=4),
        add = ArgValueCandidates::new(crate::complete::priorities),
        add = ValueSet
    )]
    pub priorities: Vec<u8>,
    /// Include priorities P0 through N (P0 is highest); intersects with --priority.
    #[arg(
        long,
        value_name = "N",
        value_parser = clap::value_parser!(u8).range(0..=4),
        add = ArgValueCandidates::new(crate::complete::priorities),
        add = ValueSet
    )]
    pub min_priority: Option<u8>,
}

#[derive(Args, Debug, Default, Clone)]
pub struct TimeFilterArgs {
    /// Inclusive lower time bound. Accepts a UTC date YYYY-MM-DD, RFC3339 with explicit offset
    /// and up to nine fractional digits, a positive rolling duration (<n>h, <n>d, <n>w), now,
    /// or unbounded.
    #[arg(long, value_name = "TIME", value_parser = crate::when::parse_when)]
    pub since: Option<crate::when::WhenExpr>,
    /// Upper time bound. Exclusive for instants, rolling durations and now. Includes the
    /// entire named UTC day for YYYY-MM-DD. Use unbounded to disable it.
    #[arg(long, value_name = "TIME", value_parser = crate::when::parse_when)]
    pub until: Option<crate::when::WhenExpr>,
    /// Timestamp tested by an active time bound (default: updated).
    ///
    /// `closed` uses stored `closed`, falling back to stored `completed` on `done` tasks.
    /// `completed` uses stored `completed` on `done` tasks. Records missing the applicable timestamp
    /// fall outside every window. Reopened tasks have both closure timestamps cleared.
    #[arg(
        long,
        value_name = "FIELD",
        add = ArgValueCandidates::new(crate::complete::date_fields),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub date_field: Option<String>,
}

#[derive(Args, Debug, Default, Clone)]
pub struct FilterArgs {
    #[command(flatten)]
    pub priority: PriorityFilterArgs,
    #[command(flatten)]
    pub time: TimeFilterArgs,
    /// Only tasks of this size (repeatable); `none` selects unsized tasks.
    #[arg(
        long = "size",
        value_name = "SIZE",
        add = ArgValueCandidates::new(crate::complete::filter_sizes),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub sizes: Vec<String>,
    /// Only tasks at this effective complexity (repeatable); `none` selects unassessed
    /// tasks. A selection, not the session cutoff.
    #[arg(
        long = "complexity",
        value_name = "LEVEL",
        add = ArgValueCandidates::new(crate::complete::filter_complexities),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub complexities: Vec<String>,
    /// Only tasks with this process (repeatable); `none` selects unassessed tasks.
    #[arg(
        long = "process",
        value_name = "PROCESS",
        add = ArgValueCandidates::new(crate::complete::filter_processes),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub processes: Vec<String>,
    /// Only tasks with this origin (repeatable); `none` selects tasks of unknown origin.
    #[arg(
        long = "origin",
        value_name = "ORIGIN",
        add = ArgValueCandidates::new(crate::complete::filter_origins),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub origins: Vec<String>,
    /// Filter by tag (repeatable); a task must carry every one.
    #[arg(long = "tag", value_name = "TAG")]
    pub tags: Vec<String>,
    /// Exclude tasks carrying any named tag (repeatable).
    #[arg(long = "exclude-tag", value_name = "TAG")]
    pub(crate) excluded_tags: Vec<String>,
    /// Filter by need (repeatable); a task must need every one.
    #[arg(long = "need", value_name = "NEED")]
    pub needs: Vec<String>,
    /// Only tasks owned by this value.
    #[arg(long)]
    pub owner: Option<String>,
    /// Only tasks whose source is exactly this reference; matched byte for byte,
    /// never interpreted, so it answers "what came from here" for any origin.
    #[arg(long)]
    pub source: Option<String>,
    /// Only direct children of this task, or use `none` for unparented tasks.
    /// An ID selects the project unless an explicit scope is set.
    #[arg(long, value_name = "REF", add = ArgValueCompleter::new(crate::complete::parent_filter))]
    pub parent: Option<String>,
    /// Only descendants of this task, at any depth (`--parent` is direct children only).
    /// Its ID selects the project unless an explicit scope is set.
    #[arg(long, value_name = "REF", add = ArgValueCompleter::new(crate::complete::scoped))]
    pub under: Option<String>,
    /// Only tasks marked safe to run beside each other.
    #[arg(long)]
    pub parallel: bool,
    /// Only rows that need review: ideas no scope pass has reviewed, and leaf todo or
    /// blocked tasks with no process.
    #[arg(long)]
    pub needs_review: bool,
}

/// The needs this session cannot meet, shared by the pickers (docs/user-guide.md).
#[derive(Args, Debug, Default, Clone)]
pub struct WithoutArgs {
    /// Hide tasks that need this (repeatable), in the projects that declare it; adds to
    /// TASKS_WITHOUT. Refused when no project in scope declares it.
    #[arg(long = "without", value_name = "NEED")]
    pub without: Vec<String>,
}

#[derive(Args, Debug, Default, Clone)]
pub struct FieldArgs {
    /// Add or replace a reference entry (repeatable).
    #[arg(long = "ref", value_name = "ENTRY")]
    pub refs: Vec<String>,
    /// Body text, or `-` to read it from stdin.
    #[arg(short = 'b', long)]
    pub body: Option<String>,
    /// One line, at most 160 display cells, saying what the task is about.
    #[arg(long)]
    pub tldr: Option<String>,
    /// The full sentence a concise title was shortened from, kept for the record.
    #[arg(long)]
    pub long_title: Option<String>,
    /// Urgency, 0 (most urgent) to 4.
    #[arg(
        short = 'p',
        long,
        value_parser = clap::value_parser!(u8).range(0..=4),
        add = ArgValueCandidates::new(crate::complete::priorities),
        add = ValueSet
    )]
    pub priority: Option<u8>,
    /// Effort: xs, s, m, l, or xl.
    #[arg(
        long,
        add = ArgValueCandidates::new(crate::complete::sizes),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub size: Option<String>,
    /// The judgment the task demands: low, mid, or high. Absent is unassessed.
    #[arg(
        long,
        add = ArgValueCandidates::new(crate::complete::complexities),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub complexity: Option<String>,
    /// The chosen workflow: direct or planned. Absent is unassessed.
    #[arg(
        long,
        add = ArgValueCandidates::new(crate::complete::processes),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub process: Option<String>,
    /// Whose ask the task is: user, agent or mixed. Absent is unknown. On `add` it also
    /// labels the creation note; on `edit` it corrects the field and leaves notes alone.
    #[arg(
        long,
        add = ArgValueCandidates::new(crate::complete::origins),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub origin: Option<String>,
    /// Mark as safe to run beside other tasks marked parallel. On `edit` this sets the
    /// flag; see `--no-parallel` to clear it.
    #[arg(long)]
    pub parallel: bool,
    /// Mark this goal as a lane: an effort meant to proceed alongside other lanes. On
    /// `edit` this sets the flag; see `--no-lane` to clear it.
    #[arg(long)]
    pub lane: bool,
    /// Make this a recurrence: `<n>d` or `<n>w`, measured from each completion.
    #[arg(long, value_name = "AGE", add = ArgValueCandidates::new(crate::complete::intervals))]
    pub every: Option<String>,
    /// Hide this task until a date: `YYYY-MM-DD`, or `<n>d`/`<n>w` from today.
    #[arg(long, value_name = "WHEN", add = ArgValueCandidates::new(crate::complete::defer_dates))]
    pub defer: Option<String>,
    /// Add a tag (repeatable). On `edit` this appends; see `--rm-tag` and `--no-tags`.
    #[arg(long = "tag")]
    pub tags: Vec<String>,
    /// Need a shared resource declared in `[needs]` (repeatable). On `edit` this
    /// appends; see `--rm-need` and `--no-needs`.
    #[arg(long = "need", value_name = "NEED")]
    pub needs: Vec<String>,
    /// Depend on another task (repeatable). On `edit` this appends; see `--no-depends`
    /// and `dep --rm`.
    #[arg(long = "depends", value_name = "REF", add = ArgValueCompleter::new(crate::complete::resolvable))]
    pub depends: Vec<String>,
    /// Relate to another task (repeatable). On `edit` this appends; see `--rm-related`
    /// and `--no-related`.
    #[arg(long = "related", value_name = "REF", add = ArgValueCompleter::new(crate::complete::resolvable))]
    pub related: Vec<String>,
    /// Continue earlier work (repeatable); edit appends to the list.
    #[arg(long = "follows", value_name = "REF", add = ArgValueCompleter::new(crate::complete::resolvable))]
    pub follows: Vec<String>,
    /// Declare a foreign task part of this goal (repeatable); it also becomes a
    /// dependency. On `edit` this appends; see `--rm-piece` and `--no-pieces`.
    #[arg(long = "piece", value_name = "REF", add = ArgValueCompleter::new(crate::complete::foreign_resolvable))]
    pub pieces: Vec<String>,
    #[arg(long)]
    pub spec: Option<String>,
    #[arg(long)]
    pub plan: Option<String>,
    #[arg(long)]
    pub step: Option<String>,
    /// Make this task part of another task (same project).
    #[arg(long, value_name = "REF", add = ArgValueCompleter::new(crate::complete::destination_ids))]
    pub parent: Option<String>,
    /// Where the task came from: an opaque, single-line reference such as a URL or a
    /// message id. Never interpreted. On `edit` this replaces; see `--no-source`.
    #[arg(long)]
    pub source: Option<String>,
    /// The agent filing the task, `<harness>[/<model>[@<effort>]]` with only the known parts.
    /// On `add` this overrides `TASKS_AGENT`; on `edit` it replaces the stamp. Never
    /// interpreted; see `--no-agent`.
    #[arg(long)]
    pub agent: Option<String>,
}

/// The flags `edit` adds to the shared field flags.
#[derive(Args, Debug)]
pub struct EditArgs {
    /// Open $EDITOR even without a terminal; cannot be combined with field flags.
    #[arg(long, conflicts_with_all = [
        "title", "status", "force", "reason", "rm_refs", "no_refs", "no_parent",
        "no_parallel", "no_lane", "reviewed", "no_reviewed", "awaiting_user",
        "no_awaiting_user", "no_every", "no_defer", "no_source", "no_agent",
        "no_spec", "no_plan", "no_step", "no_complexity", "no_process", "no_origin", "model",
        "no_model", "rm_tags", "no_tags", "rm_needs", "no_needs", "no_depends",
        "rm_related", "no_related", "follows", "rm_follows", "no_follows", "pieces",
        "rm_pieces", "no_pieces",
        "refs", "body", "priority", "size", "complexity", "process", "origin", "parallel",
        "lane", "every", "defer", "tags", "needs", "depends", "related", "spec", "plan",
        "step", "parent", "source", "agent", "tldr", "long_title", "no_tldr"
    ])]
    pub editor: bool,
    /// Remove a reference by handle (repeatable).
    #[arg(long = "rm-ref", value_name = "HANDLE")]
    pub rm_refs: Vec<String>,
    /// Clear every reference entry.
    #[arg(long, conflicts_with_all = ["refs", "rm_refs"])]
    pub no_refs: bool,
    /// A short title, at most 48 display cells.
    #[arg(long)]
    pub title: Option<String>,
    /// Clear the tldr.
    #[arg(long, conflicts_with = "tldr")]
    pub no_tldr: bool,
    /// Move to a status: idea, todo, doing, blocked, done, or dropped. Shelved is
    /// entered with `shelve`, never here.
    /// Status, defer, and needs change in separate operations.
    #[arg(
        long,
        conflicts_with_all = ["defer", "needs", "rm_needs", "no_needs"],
        add = ArgValueCandidates::new(crate::complete::edit_statuses),
        add = ValueSet,
        value_parser = ValueSet
    )]
    pub status: Option<String>,
    #[arg(long)]
    pub force: bool,
    /// With --force and --need: why the need is added while another session holds it.
    /// Noted on the task, and on the holder when it is in this project.
    #[arg(long)]
    pub reason: Option<String>,
    /// Detach from the parent.
    #[arg(long, conflicts_with = "parent")]
    pub no_parent: bool,
    /// Clear the parallel marker.
    #[arg(long, conflicts_with = "parallel")]
    pub no_parallel: bool,
    /// Clear the lane marker.
    #[arg(long, conflicts_with = "lane")]
    pub no_lane: bool,
    /// Mark this idea reviewed: a scope pass has recorded its verdict. Ideas only.
    #[arg(long, conflicts_with = "no_reviewed")]
    pub reviewed: bool,
    /// Readmit this idea for review.
    #[arg(long)]
    pub no_reviewed: bool,
    /// Mark this reviewed idea as waiting on the user's answer.
    #[arg(long, conflicts_with_all = ["no_reviewed", "no_awaiting_user"])]
    pub awaiting_user: bool,
    /// Clear the wait on the user, leaving the idea reviewed.
    #[arg(long)]
    pub no_awaiting_user: bool,
    /// Stop the recurrence, clearing both the cadence and its anchor.
    #[arg(long, conflicts_with = "every")]
    pub no_every: bool,
    /// Clear the deferral.
    #[arg(long, conflicts_with = "defer")]
    pub no_defer: bool,
    /// Clear the source.
    #[arg(long, conflicts_with = "source")]
    pub no_source: bool,
    /// Clear the agent stamp.
    #[arg(long, conflicts_with = "agent")]
    pub no_agent: bool,
    /// Clear the spec link.
    #[arg(long, conflicts_with = "spec")]
    pub no_spec: bool,
    /// Clear the plan link. A step needs a plan, so a linked step goes with `--no-step`.
    #[arg(long, conflicts_with = "plan")]
    pub no_plan: bool,
    /// Clear the plan-step link.
    #[arg(long, conflicts_with = "step")]
    pub no_step: bool,
    /// Clear the complexity rating (back to unassessed).
    #[arg(long, conflicts_with = "complexity")]
    pub no_complexity: bool,
    /// Clear the process decision (back to unassessed).
    #[arg(long, conflicts_with = "process")]
    pub no_process: bool,
    /// Clear the origin (back to unknown). Notes keep their labels.
    #[arg(long, conflicts_with = "origin")]
    pub no_origin: bool,
    /// Replace the model stamp recorded at completion; see `--no-model`.
    #[arg(long)]
    pub model: Option<String>,
    /// Clear the model stamp.
    #[arg(long, conflicts_with = "model")]
    pub no_model: bool,
    /// Remove a tag (repeatable); `--tag` adds one.
    #[arg(long = "rm-tag", value_name = "TAG", conflicts_with = "no_tags")]
    pub rm_tags: Vec<String>,
    /// Clear every tag; with `--tag`, replaces the list wholesale.
    #[arg(long)]
    pub no_tags: bool,
    /// Remove a need (repeatable); `--need` adds one.
    #[arg(long = "rm-need", value_name = "NEED", conflicts_with = "no_needs")]
    pub rm_needs: Vec<String>,
    /// Clear every need; with `--need`, replaces the list wholesale.
    #[arg(long)]
    pub no_needs: bool,
    /// Clear every dependency; with `--depends`, replaces the list wholesale.
    #[arg(long)]
    pub no_depends: bool,
    /// Remove a related task (repeatable); `--related` adds one.
    #[arg(
        long = "rm-related",
        value_name = "REF",
        conflicts_with = "no_related",
        add = ArgValueCompleter::new(crate::complete::resolvable)
    )]
    pub rm_related: Vec<String>,
    /// Clear every related task.
    #[arg(long, conflicts_with_all = ["related", "rm_related"])]
    pub no_related: bool,
    /// Remove a continuation link (repeatable).
    #[arg(long = "rm-follows", value_name = "REF", conflicts_with = "no_follows", add = ArgValueCompleter::new(crate::complete::resolvable))]
    pub rm_follows: Vec<String>,
    /// Clear all continuation links.
    #[arg(long, conflicts_with_all = ["follows", "rm_follows"])]
    pub no_follows: bool,
    /// Unmark a declared piece (repeatable); it stays a dependency.
    #[arg(long = "rm-piece", value_name = "REF", conflicts_with = "no_pieces", add = ArgValueCompleter::new(crate::complete::pieces))]
    pub rm_pieces: Vec<String>,
    /// Unmark every declared piece; they stay dependencies.
    #[arg(long, conflicts_with_all = ["pieces", "rm_pieces"])]
    pub no_pieces: bool,
    #[command(flatten)]
    pub fields: FieldArgs,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Trace the passages that shaped work
    Intent {
        #[command(subcommand)]
        action: IntentAction,
    },
    /// Protect and synchronize committed records.
    Records {
        #[command(subcommand)]
        action: RecordsAction,
    },
    /// Agent session policy subscribers
    Hook {
        #[command(subcommand)]
        action: HookAction,
    },
    /// Query retained state and execute verified lifecycle operations.
    Retained {
        #[command(subcommand)]
        action: RetainedAction,
    },
    /// Open, answer, or withdraw named human decisions on a task.
    Decision {
        #[command(subcommand)]
        action: DecisionAction,
    },
    /// Initialize tasks/ in this repository and register it.
    Init {
        #[arg(long)]
        prefix: Option<String>,
        /// Link this project to a code checkout kept elsewhere: the repository's main
        /// checkout. Records stay here; nothing is written there.
        #[arg(long, value_name = "PATH")]
        checkout: Option<PathBuf>,
        /// Keep this checkout's records at <PATH>/<prefix> (a records root kept elsewhere);
        /// registers the pairing and writes nothing here.
        #[arg(long, value_name = "PATH", conflicts_with = "checkout")]
        records: Option<PathBuf>,
        /// Re-point the prefix at this directory even if it is registered elsewhere.
        #[arg(long)]
        force: bool,
    },
    /// Rename a registered project's prefix and retain its retired names as aliases.
    Rename {
        /// The prefix as registered today.
        #[arg(value_name = "REF", add = ArgValueCandidates::new(crate::complete::prefixes))]
        old: String,
        /// The prefix to use from now on.
        #[arg(value_name = "REF")]
        new: String,
        /// Explain recovery without locks or writes.
        #[arg(long)]
        explain: bool,
        /// Adopt a rename already present in this checkout from another host.
        #[arg(long)]
        adopt: bool,
    },
    /// Move one task to another registered project under a new id, leaving a tombstone.
    Move {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// The destination project's prefix.
        #[arg(long, value_name = "PREFIX", add = ArgValueCandidates::new(crate::complete::prefixes))]
        to: String,
        /// Classify the move and report what it would do, without locks or writes.
        #[arg(long)]
        explain: bool,
    },
    /// Carry, drop or close every open task of a project into its successor from a reviewed decision list
    #[command(group(clap::ArgGroup::new("what").required(true).args(["list", "draft"])))]
    Migrate {
        /// The reviewed decision list to explain or apply.
        #[arg(value_name = "PATH", conflicts_with = "draft")]
        list: Option<std::path::PathBuf>,
        /// The successor project (with --draft; a list names its own).
        #[arg(long, value_name = "PREFIX", conflicts_with = "list", add = ArgValueCandidates::new(crate::complete::prefixes))]
        to: Option<String>,
        /// Write a draft decision list to this new path.
        #[arg(long, value_name = "PATH", requires = "to", conflicts_with = "explain")]
        draft: Option<std::path::PathBuf>,
        /// Validate the list and report its consequences, without locks or writes.
        #[arg(long)]
        explain: bool,
    },
    /// Register every discovered records entry whose checkout is on this host, through init.
    Register {
        /// Only these unregistered entries; every registerable one when omitted.
        #[arg(value_name = "PREFIX")]
        prefixes: Vec<String>,
        /// List the init each entry would run, without locks or writes.
        #[arg(long)]
        explain: bool,
    },
    /// What this host must run to take up its synced records; prints nothing when nothing.
    Notices,
    /// Remove a prefix from the registry. Project files are left untouched.
    Unregister {
        #[arg(add = ArgValueCandidates::new(crate::complete::prefixes))]
        prefix: String,
    },
    /// Declare this project retired: no task may be open, no claim live, in any checkout
    Retire {
        #[arg(long, add = ArgValueCandidates::new(crate::complete::prefixes))]
        successor: Option<String>,
        #[arg(long)]
        reason: String,
    },
    /// Remove this project's retirement declaration
    Unretire,
    /// The registry: every project, whether it is reachable, and its status counts.
    Projects {
        /// Order: prefix, size (most tasks first), activity (most recent first), or
        /// focus (distinct recent sessions; excludes retired and unreachable projects).
        /// Unreachable projects stay last under size and activity.
        #[arg(
            long,
            default_value = "prefix",
            add = ArgValueCandidates::new(crate::complete::project_sorts),
            add = ValueSet,
            value_parser = ValueSet
        )]
        sort: String,
        /// Reverse the chosen order.
        #[arg(long)]
        reverse: bool,
        /// At most this many projects, after the chosen order.
        #[arg(short = 'n', long, value_name = "N")]
        limit: Option<usize>,
        /// Also show the done, dropped, and moved columns.
        #[arg(long)]
        closed: bool,
        /// Show each project's registered root as a final column.
        #[arg(long)]
        paths: bool,
    },
    /// Named sets of registered projects, read together with --group.
    Group {
        #[command(subcommand)]
        action: GroupAction,
    },
    /// Every group with its members and whether each is reachable.
    Groups,
    /// The registered root of the project an id belongs to.
    Root {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
    },
    /// The project a path belongs to, in-tree or linked, and whether its repository keeps records.
    Where {
        /// A directory or file; the current directory when omitted.
        #[arg(value_name = "PATH")]
        path: Option<PathBuf>,
    },
    /// The project, canonical id, or live prefix for an id, prefix, or path, through
    /// renames and moves.
    Resolve {
        /// Ids, prefixes, or paths.
        #[arg(required_unless_present_any = ["stdin", "all"], conflicts_with_all = ["stdin", "all"])]
        inputs: Vec<String>,
        /// Read one input per line from stdin.
        #[arg(long)]
        stdin: bool,
        /// List every catalogued prefix, including unregistered records entries.
        #[arg(long, conflicts_with_all = ["inputs", "stdin"])]
        all: bool,
        /// Compare each entry's snapshot with its root's committed identity.
        #[arg(long)]
        freshness: bool,
    },
    /// The identity snapshot in each records entry.
    Identity {
        #[command(subcommand)]
        action: IdentityAction,
    },
    /// Create a task.
    Add {
        /// A short title, at most 48 display cells. Use --long-title for the full wording.
        title: String,
        /// Start as todo or as an idea.
        #[arg(
            long,
            default_value = "todo",
            add = ArgValueCandidates::new(crate::complete::add_statuses),
            add = ValueSet,
            value_parser = ValueSet
        )]
        status: String,
        /// Create it in this registered project instead of the current one; needs no
        /// local project. Every field is validated against that project.
        #[arg(long, add = ArgValueCandidates::new(crate::complete::prefixes))]
        project: Option<String>,
        /// The session where the ask was made, when that is not this one
        /// (`claude-code:<id>`, `codex:<id>` or `agy:<id>`); recorded on the creation note.
        #[arg(long, value_name = "KEY")]
        origin_session: Option<String>,
        #[command(flatten)]
        fields: FieldArgs,
    },
    /// Show one task with resolved links and dependencies.
    #[command(
        after_help = "Pretty output places linked tasks under their direct parent when that parent is also linked."
    )]
    Show {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// Never run a host's document provider: external links show as stored and
        /// `step_found` is omitted for an external plan.
        #[arg(long)]
        no_fetch: bool,
        /// Find dependents and followers in every reachable registered project, not
        /// only the task's own; other fields are unchanged.
        #[arg(long)]
        all_projects: bool,
        /// Bound JSON output to 12 KiB by omitting older notes when needed.
        #[arg(long)]
        summary: bool,
    },
    /// List a task's documents, or print one: its spec, plan, a reference or an attachment.
    #[command(
        group(clap::ArgGroup::new("doc_kind").args(["plan", "spec", "target"])),
        after_help = "With no target, lists the task's document inventory as `show` does. A bare name\nreads `spec`, `plan`, a reference handle or an attachment; a name that matches two\ndifferent documents is refused as ambiguous. `ref:<handle>`, `files:<name>`, --spec and\n--plan each select one kind.\n\nExamples:\n  tasks doc mm30-c9b4a8\n  tasks doc mm30-c9b4a8 declaration.md\n  tasks doc mm30-d900bf spec"
    )]
    Doc {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// The document to print: spec, plan, a reference handle, an attachment name,
        /// `ref:<handle>` or `files:<name>`. Omit it to list the task's documents.
        target: Option<String>,
        #[arg(long)]
        plan: bool,
        #[arg(long)]
        spec: bool,
        /// Never run a host's document provider: an external link fails as
        /// `doc_not_found`; a local document still prints.
        #[arg(long)]
        no_fetch: bool,
    },
    /// Export or verify a task attachment, optionally at a Git revision.
    #[command(group(clap::ArgGroup::new("export_target").args(["output", "verify"]).required(true)))]
    Export {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        name: String,
        #[arg(long, value_name = "REF")]
        at: Option<String>,
        #[arg(short, long, value_name = "PATH")]
        output: Option<PathBuf>,
        #[arg(long)]
        verify: bool,
    },
    /// Working documents under each project's records, with the tasks that link them.
    #[command(
        after_help = "Lists flat specs, plans and docs/notes plus gene and GEO pages in docs/entities and\ndated task records in docs/process. Paths sort by name within each project. Configured\nspec and plan directories take precedence. Flat *-brief.md and *-handoff.md retain\ntheir kinds. Older reports and reviews in docs/notes remain note because filenames\nalone cannot distinguish them. Include --kind note to see those candidates too.\nA task links a document through its spec, its plan, or a --ref entry.\n\nExamples:\n  tasks docs --kind report --kind review --kind note\n  tasks docs --all-projects --search \"records root\""
    )]
    Docs {
        /// Select one or more kinds by repeating this option. Accepts spec, plan, brief,
        /// handoff, note, gene, dataset, guide, report, review, decision, receipt, ledger and retro.
        #[arg(
            long = "kind",
            value_name = "KIND",
            add = ArgValueCandidates::new(crate::complete::doc_kinds),
            add = ValueSet,
            value_parser = ValueSet
        )]
        kinds: Vec<String>,
        /// Only documents whose title, body or filename (without `.md` or directories)
        /// contains this phrase, matched as `search` matches tasks: literal and
        /// case-insensitive.
        #[arg(long, value_name = "PHRASE")]
        search: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// List tasks (open by default).
    #[command(
        after_help = "Examples:\n  tasks list --sort updated\n  tasks list -n 5 --sort updated\n  tasks list --status todo --tag cli\n  tasks list -p 0 -p 1 --size s --size xs\n  tasks list --min-priority 2 --since 2h\n  tasks --pretty list --all-projects --by-project"
    )]
    List {
        #[command(flatten)]
        list: ListArgs,
    },
    /// Search tasks by literal phrase or ranked terms.
    #[command(
        after_help = "Literal search matches a case-insensitive substring of the title, long title,\ntldr or body. With --word, both ends of the phrase must be at a text edge or\nnext to a character other than a Unicode alphanumeric or an underscore.\n\nWith --ranked, any matching term can contribute. Rank across titles, tldr,\nbody, logical notes (including archives) and tags. Use -n to replace the\ndefault five hits. Only open tasks are searched unless filters widen the pool.\nCommon words and single letters alone yield no hits. Compare scores only within\nthe same query and pool. Direct dependency warnings cover returned rows.\nCannot combine with --word, --sort, --reverse, --pending, --parked,\n--waiting-on, --periodic or --deferred.\n\nExamples:\n  tasks search \"text search\"\n  tasks search --word \"new tab\"\n  tasks search --ranked \"parser archive\" --all-projects\n  tasks search --ranked parser --status done -n 10\n  tasks search claim --all-projects --status idea\n  tasks search uncertainty --projects beliefs,sci\n  tasks search --parked worktree\n  tasks search parser --since 2h --min-priority 2\n  tasks --pretty search claim --all-projects --by-project"
    )]
    Search {
        /// The phrase or ranked terms to find. Quote multiple words as one argument.
        #[arg(value_name = "QUERY")]
        query: String,
        /// Require word boundaries at both ends of the phrase.
        #[arg(long)]
        word: bool,
        /// Rank matching terms across titles, TLDR, body, notes and tags (default limit 5).
        #[arg(long, conflicts_with_all=["word","sort","reverse","pending","parked","waiting_on","periodic","deferred"])]
        ranked: bool,
        /// Search a comma-separated list of registered project prefixes.
        #[arg(
            long,
            value_name = "PREFIXES",
            conflicts_with_all = ["project", "group", "all_projects", "top_projects"],
            add = ArgValueCompleter::new(crate::complete::project_list)
        )]
        projects: Option<String>,
        #[command(flatten)]
        list: ListArgs,
    },
    /// Actionable tasks: todo or due recurrences with all dependencies closed.
    #[command(
        after_help = "Examples:\n  tasks ready --min-priority 1 --since 2h\n  tasks ready --date-field completed --until 7d"
    )]
    Ready {
        #[command(flatten)]
        filter: FilterArgs,
        /// At most this many.
        #[arg(short = 'n', long, value_name = "N")]
        limit: Option<usize>,
        /// Hide tasks rated above this level and unassessed tasks; overrides
        /// TASKS_MAX_COMPLEXITY.
        #[arg(
            long,
            value_name = "LEVEL",
            add = ArgValueCandidates::new(crate::complete::complexities),
            add = ValueSet,
            value_parser = ValueSet
        )]
        max_complexity: Option<String>,
        #[command(flatten)]
        without: WithoutArgs,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// The first ready task, in the show shape; null when nothing is ready.
    Next {
        /// Hide tasks rated above this level and unassessed tasks; overrides
        /// TASKS_MAX_COMPLEXITY.
        #[arg(
            long,
            value_name = "LEVEL",
            add = ArgValueCandidates::new(crate::complete::complexities),
            add = ValueSet,
            value_parser = ValueSet
        )]
        max_complexity: Option<String>,
        #[command(flatten)]
        without: WithoutArgs,
        /// Pick only among descendants of this task, at any depth: how a session
        /// committed to one lane takes its next step. Its ID selects the project
        /// unless an explicit scope is set.
        #[arg(long, value_name = "REF", add = ArgValueCompleter::new(crate::complete::scoped))]
        under: Option<String>,
        /// Never run a host's document provider: external links show as stored and
        /// `step_found` is omitted for an external plan.
        #[arg(long)]
        no_fetch: bool,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Show recent task activity, newest first.
    Recent(RecentArgs),
    /// Random open tasks for a curation pass: idea, todo, or blocked; not live-claimed;
    /// not updated within the --older-than age. Rows are list rows.
    ///
    /// Flagged (`needs-curation`) tasks draw first, then the remaining pool. Within each
    /// group, draws are weighted without replacement by whole days since `updated` (floor
    /// 1, including future-dated records under `--older-than 0d`).
    Sample {
        /// At most this many, drawn without replacement, weighted by days since `updated`.
        #[arg(short = 'n', long, value_name = "N", default_value_t = 3)]
        limit: usize,
        /// Exclude tasks updated within this age, `<n>d` or `<n>w` up to 36500 days;
        /// `0d` skips the age check entirely.
        #[arg(
            long,
            value_name = "AGE",
            default_value = "7d",
            value_parser = crate::defer::parse_age
        )]
        older_than: i64,
        /// Fix the draw so a pass can be reproduced.
        #[arg(long, value_name = "N")]
        seed: Option<u64>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Edit fields, or open the task in $EDITOR when no field flags are given.
    Edit {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[command(flatten)]
        args: EditArgs,
    },
    /// Append a timestamped note.
    Note {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[arg(required_unless_present = "stdin", conflicts_with = "stdin")]
        text: Option<String>,
        /// Read one note per line; validate all lines before saving once.
        #[arg(long)]
        stdin: bool,
        #[command(flatten)]
        revisions: NoteRevisions,
        /// Stamp the note with this session's harness provenance, as lifecycle notes are.
        #[arg(long)]
        stamp: bool,
        /// Mark the idea reviewed in the same write: a scope pass's verdict note.
        #[arg(long, conflicts_with = "no_reviewed")]
        reviewed: bool,
        /// Readmit the idea for review in the same write: a finding that wakes it.
        #[arg(long)]
        no_reviewed: bool,
        /// Mark the reviewed idea as waiting on the user's answer, in the same write.
        #[arg(long, conflicts_with = "no_reviewed")]
        awaiting_user: bool,
    },
    /// Copy a file into the task's tasks/files/<id>/ and record it in a ledger note; --multipart accepts exactly one source and conflicts with --clipboard
    #[command(
        after_help = "Examples:\n  tasks attach sci-4f2a9c ~/Pictures/before.png --caption \"the stale row\"\n  grim - | tasks attach sci-4f2a9c - --name after.png\n  tasks attach sci-4f2a9c --clipboard"
    )]
    Attach {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[command(flatten)]
        args: AttachArgs,
    },
    /// Read-only note archive preview; --expect applies the verified source hash.
    ArchiveNotes {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// Apply only the exact previewed source; shared records require reader rollout.
        #[arg(long)]
        expect: Option<String>,
    },
    /// Remove one attachment and record why. Git history keeps committed bytes; an
    /// uncommitted file is gone for good.
    Detach {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        name: String,
        why: String,
    },
    /// Inspect, repair, prune, report reachability for, or migrate blob attachments.
    Blob {
        #[command(subcommand)]
        action: BlobAction,
    },
    /// Claim a task: status=doing, owner=you.
    Start {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// Require the v1 supervised claim handoff on inherited descriptor 3.
        #[arg(long, conflicts_with_all = ["force", "reason"])]
        claim_fence_v1: Option<crate::claims::fence::Binding>,
        /// Take over a claim another live session holds, or acquire past a held need.
        #[arg(long)]
        force: bool,
        /// Explain an audited halt override, need override, or forced takeover.
        #[arg(long)]
        reason: Option<String>,
    },
    /// Set a task down: record the next step, who it waits on, and this session in the
    /// shared store. Status is untouched; `start` resumes it.
    Park(Box<ParkArgs>),
    /// Close a task as done.
    Done {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// One line saying what landed. Attach multi-line evidence first, with
        /// `tasks attach <id> - --name <file> --caption "..."`, and name the file here.
        message: Option<String>,
        /// Close despite open dependencies or, on a goal, unmet closeout obligations, which
        /// it lists as warnings. Say why in the message. A missing declared output or another
        /// session's live claim still refuses; on a goal, so do a membership cycle and a
        /// failed read.
        #[arg(long)]
        force: bool,
    },
    /// Close a task as dropped.
    Drop {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// One line saying why it was dropped. Attach multi-line evidence first, with
        /// `tasks attach <id> - --name <file> --caption "..."`, and name the file here.
        message: Option<String>,
    },
    /// Release another session's claim that cannot be judged live, and record why.
    ///
    /// Refuses a live claim and your own. Status, owner and park are untouched; the next
    /// `start` needs no --force.
    #[command(
        after_help = "Examples:\n  tasks release sci-4f2a9c \"the sandbox exited\"\n  tasks release sci-4f2a9c \"container removed\"\n  tasks release new-4f2a9c \"sandbox exited\" --adopting old"
    )]
    Release {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// Why the holder is known to be gone; kept verbatim in the task's note.
        why: String,
        /// The prefix this checkout is adopting (`tasks rename <old> <new> --adopt`): release
        /// the claim this host recorded under it before the rename.
        #[arg(long, value_name = "OLD")]
        adopting: Option<String>,
    },
    /// Mark a task blocked.
    Block {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        message: Option<String>,
    },
    /// Return a blocked task to todo.
    Unblock {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
    },
    /// Shelve open work with a required wake condition and review checkpoint, keeping it visible in lists.
    ///
    /// Releases your claim and clears this host's park and escalation; no `park` is needed.
    Shelve {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// What would bring the task back.
        wake: String,
        /// Next review checkpoint (UTC day).
        #[arg(long, value_name = "WHEN", add = ArgValueCandidates::new(crate::complete::defer_dates))]
        defer: String,
        /// Review evidence when any named task closes; separate from dependencies.
        #[arg(long, value_name = "REF", add = ArgValueCompleter::new(crate::complete::id_directed))]
        wake_on: Vec<String>,
    },
    /// Return a shelved task to idea.
    Unshelve {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
    },
    /// Add or remove dependencies.
    Dep {
        #[arg(add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        /// Depend on these tasks.
        #[arg(
            long = "on",
            value_name = "REF",
            required_unless_present = "rm",
            num_args = 1..,
            add = ArgValueCompleter::new(crate::complete::resolvable)
        )]
        on: Vec<String>,
        /// Stop depending on these tasks; with --on, both apply in one save.
        #[arg(
            long = "rm",
            value_name = "REF",
            num_args = 1..,
            add = ArgValueCompleter::new(crate::complete::dependencies)
        )]
        rm: Vec<String>,
    },
    /// Rank unmet prerequisites by observed downstream impact.
    #[command(
        long_about = "Rank unmet prerequisites by observed downstream impact.\n\n\
Rows are root blockers: open prerequisites that wait on no other ranked row. A blocker \
in scope that waits on a ranked row counts through it; JSON lists it after the roots with \
counted_through, and pretty output leaves it out.\n\n\
Order: committed work waiting at any depth (todo, doing, blocked; ideas are counted \
apart), committed work it alone still holds (clears), the highest priority waiting, its \
own priority, creation and id. Cleared counts dependency sets only; it does not mean \
ready or authorized.\n\n\
goals: structural only (lanes, records with children, and records that declare pieces); \
a childless cross-project hub without declared pieces counts as work, and a goal's \
impact is not attributed to its children without an explicit dependency.\n\n\
Parks and claims are this host's evidence; absence is unknown, not free or authorized. \
History metrics (blocking since, confirmed scope passes) are unavailable; this report \
ranks observed downstream impact only.\n\n\
Pretty output always labels its columns, whatever --headers or --no-headers says."
    )]
    Blockers(BlockersArgs),
    /// Dependency graph as mermaid or dot.
    #[command(long_about = "Dependency graph as mermaid or dot.\n\n\
Plain by default. With --activity, node fill and label ink (bold at the top band) show recent \
direct work using the project color (falling back to neutral #808080 when unset), and solid \
#626262 outline widths (1, 3, 5) show activity one hop away. Scores run once over the full local \
scan before hiding closed tasks, so a heavy outline may reflect a hidden closed prerequisite or a \
non-dependency neighbor (parent, children, siblings, related, wake_on). Selection, ordering and \
scalar JSON views stay unchanged. JSON returns the styled source in `text`; pretty output prints \
the same source without terminal escapes (e.g. `tasks --pretty graph --activity > graph.mmd`). \
Styled Mermaid source above 50,000 UTF-16 units warns to use --format dot for large graphs while \
returning the complete source.")]
    Graph {
        /// mermaid or dot.
        #[arg(
            long,
            default_value = "mermaid",
            add = ArgValueCandidates::new(crate::complete::graph_formats),
            add = ValueSet,
            value_parser = ValueSet
        )]
        format: String,
        #[arg(long)]
        all: bool,
        /// Style nodes by recent direct activity (fill/text) and one-hop neighbor activity (border width).
        #[arg(long)]
        activity: bool,
    },
    /// Validate every task file. Prints nothing when there is nothing to report.
    Check {
        /// Include byte and note counts for every successfully parsed record.
        #[arg(long, conflicts_with = "staged")]
        growth: bool,
        /// Check the records as the index Git will publish them (GIT_INDEX_FILE in a
        /// pre-commit hook, else the repository's index), not the working tree.
        #[arg(long, conflicts_with_all = ["project", "all_projects", "group"])]
        staged: bool,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Report eligibility for exact local task attachment paths
    Attachments {
        #[arg(value_name = "PATH", required = true, num_args = 1..=128)]
        paths: Vec<String>,
    },
    /// Commit uncommitted task records or records-relative paths in one commit
    Commit {
        /// Task IDs (or bare suffixes locally) or records-relative paths to commit; omit to sweep all uncommitted tasks/ files
        #[arg(value_name = "ID|PATH")]
        targets: Vec<String>,
        /// Commit message (defaults to `chore(tasks): commit ...` for task targets; required when committing path targets)
        #[arg(short = 'm', long = "message", value_name = "MESSAGE")]
        message: Option<String>,
        /// Commit in this registered project instead of the current directory's
        #[arg(long, value_name = "PREFIX", add = ArgValueCandidates::new(crate::complete::prefixes))]
        project: Option<String>,
    },
    /// Session context for agents.
    Prime {
        #[command(flatten)]
        scope: ScopeArgs,
        /// Also show the done, dropped, and moved counts.
        #[arg(long)]
        closed: bool,
        /// Bounded JSON session context with explicit omissions and full-read recovery.
        #[arg(long)]
        summary: bool,
        #[command(flatten)]
        without: WithoutArgs,
    },
    /// Report open tasks past their lifetime with no attention, and decay them with --apply.
    Decay {
        #[command(flatten)]
        scope: ScopeArgs,
        /// This run's lifetime for a class, as <class>=<Nd|Nw> (repeatable).
        #[arg(long, value_name = "CLASS=INTERVAL")]
        lifetime: Vec<String>,
        /// Decay the tasks the report lists, in one commit per working tree.
        #[arg(long)]
        apply: bool,
    },
    /// Restore decayed tasks to the status they decayed from.
    Revive {
        /// The decayed tasks to restore, with the decayed ancestors and prerequisites they
        /// need.
        #[arg(required = true, value_name = "ID")]
        ids: Vec<String>,
    },
    /// Each open lane: its guidance, its state, and the step it could take now.
    Lanes {
        #[command(flatten)]
        without: WithoutArgs,
        /// Hide steps rated above this level and unassessed steps; overrides
        /// TASKS_MAX_COMPLEXITY.
        #[arg(
            long,
            value_name = "LEVEL",
            add = ArgValueCandidates::new(crate::complete::complexities),
            add = ValueSet,
            value_parser = ValueSet
        )]
        max_complexity: Option<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// File feedback about a project's tooling into that project.
    Feedback {
        /// The registered project that owns the tooling.
        #[arg(long, add = ArgValueCandidates::new(crate::complete::feedback_owners))]
        project: String,
        /// A short feedback title, at most 48 display cells.
        summary: String,
        /// friction, gap, idea, or positive.
        #[arg(
            long,
            add = ArgValueCandidates::new(crate::complete::categories),
            add = ValueSet,
            value_parser = ValueSet
        )]
        category: String,
        /// Extra detail, kept verbatim on a new entry; recurrence appends it as a
        /// single-line note, so it must be one line.
        #[arg(short = 'b', long)]
        body: Option<String>,
        /// One line, at most 160 display cells, saying what the report is about.
        #[arg(long)]
        tldr: Option<String>,
        /// The full wording for matching and for the record when creating a new task.
        #[arg(long)]
        long_title: Option<String>,
        /// Append to this open feedback task instead of matching titles.
        #[arg(
            long,
            value_name = "REF",
            conflicts_with = "new",
            add = ArgValueCompleter::new(crate::complete::feedback_recur)
        )]
        recur: Option<String>,
        /// Create a new entry even if a similar one exists.
        #[arg(long)]
        new: bool,
        /// Whose ask the report is: user, agent or mixed. Labels this occurrence's note
        /// and updates the record's origin.
        #[arg(
            long,
            add = ArgValueCandidates::new(crate::complete::origins),
            add = ValueSet,
            value_parser = ValueSet
        )]
        origin: Option<String>,
        /// The session where the ask was made, when that is not this one; recorded on
        /// this occurrence's note.
        #[arg(long, value_name = "KEY")]
        origin_session: Option<String>,
    },
    /// The task hierarchy as nested nodes (open work only unless --all).
    #[command(
        after_help = "Examples:\n  tasks tree --min-priority 2 --since 2h\n  tasks tree sci-4f2a9c --status done"
    )]
    Tree {
        /// One forest per project in scope, so a registry-wide scope and an id conflict.
        #[arg(
            conflicts_with_all = ["all_projects", "group"],
            add = ArgValueCompleter::new(crate::complete::scoped)
        )]
        id: Option<String>,
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        selection: TreeSelection,
        /// Follow children and prerequisites across projects from the given task.
        #[arg(long, requires = "id", conflicts_with_all = ["statuses", "priorities", "min_priority", "since", "until", "date_field", "excluded_tags"])]
        deps: bool,
        /// List the next actions and waits for open work under the root.
        #[arg(long, requires_all = ["id", "deps"], conflicts_with_all = ["all", "sort", "reverse", "limit"])]
        frontier: bool,
        #[command(flatten)]
        priority: PriorityFilterArgs,
        #[command(flatten)]
        time: TimeFilterArgs,
        /// Exclude tasks carrying any named tag (repeatable).
        #[arg(long = "exclude-tag", value_name = "TAG")]
        excluded_tags: Vec<String>,
        #[command(flatten)]
        scope: ScopeArgs,
    },
    /// Tag usage by project or effective definitions for one project.
    Tags(TagsArgs),
    /// Work parked waiting for an idle host, as resume briefs.
    Quiet(Box<QuietArgs>),
    /// Print the readiness rows tasks answers for one task and its bound quiet job
    /// declaration, parked or claimed.
    QuietCheck {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
    },
    /// The goals you asked for across projects: progress, recent activity, and what needs
    /// attention.
    #[command(after_help = goals_after_help())]
    Goals {
        /// Order: project (prefix, then newest activity), activity, or priority.
        /// Closed goals use closure date; ties use total (open only), then id.
        #[arg(long, default_value = "project",
            add = ArgValueCandidates::new(crate::complete::goal_sorts),
            add = ValueSet, value_parser = ValueSet)]
        sort: String,
        /// Reverse all chosen keys within each section; closed goals remain last.
        #[arg(long)]
        reverse: bool,
        /// One registered project instead of all of them.
        #[arg(
            long,
            conflicts_with_all = ["all_projects", "group"],
            add = ArgValueCandidates::new(crate::complete::prefixes)
        )]
        project: Option<String>,
        /// The default; accepted for consistency with other read commands.
        #[arg(long)]
        all_projects: bool,
        /// The members of this project group instead of all of them.
        #[arg(
            long,
            value_name = "NAME",
            conflicts_with = "all_projects",
            add = ArgValueCandidates::new(crate::complete::groups)
        )]
        group: Option<String>,
        /// Also list the goals closed in the last 14 days, after the open ones.
        #[arg(long)]
        closed: bool,
    },
    /// Every claim in the registry's claim stores, with liveness; opens no checkout.
    Claims {
        /// The default and only scope; accepted for consistency with other read commands.
        #[arg(long)]
        all_projects: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum IntentAction {
    /// Record a citation on a pinned task or entry
    #[command(
        after_help = "Pipe one JSON request on stdin (up to 2 MiB including whitespace). Terminal input is refused."
    )]
    Record {
        #[arg(value_name="ID",add=ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[arg(long,value_name="SHA256",value_parser=parse_task_revision)]
        expect_task_revision: String,
    },
    /// Show the passages behind a task or entry
    #[command(
        after_help = "Without --entry, show the formulation and list available decisions and resolutions. Never reads stdin."
    )]
    Behind {
        #[arg(value_name="ID",add=ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[arg(long, value_name = "UUID")]
        entry: Option<String>,
        #[arg(long)]
        all_projects: bool,
    },
    /// Find work shaped by a passage
    #[command(
        after_help = "Pipe one JSON selector on stdin (up to 2 MiB including whitespace). Terminal input is refused."
    )]
    Affected {
        #[arg(long)]
        all_projects: bool,
    },
    /// Check the evidence in a citation
    #[command(
        after_help = "Optionally pipe JSON sources on stdin (up to 2 MiB including whitespace). Empty or terminal input leaves bytes unchecked."
    )]
    Inspect {
        #[arg(value_name = "HASH")]
        hash: String,
        #[arg(long)]
        all_projects: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum HookAction {
    /// Refuse a turn end while this session holds a live task claim
    ClaimGuard,
    /// Report the registered project's oldest open halt at session start
    HaltNotice,
}

#[derive(Subcommand, Debug)]
pub enum IdentityAction {
    /// Refresh records-entry identity snapshots from each registered root's committed identity.toml.
    Refresh {
        /// Registered prefixes or rename aliases; the current project when omitted.
        #[arg(add = ArgValueCandidates::new(crate::complete::prefixes), conflicts_with = "all")]
        prefixes: Vec<String>,
        /// Refresh every registered project; report absent roots as unreachable.
        #[arg(long)]
        all: bool,
        /// Seed one project from an identity-shaped file when no committed identity exists.
        #[arg(long, value_name = "PATH", conflicts_with = "all")]
        from: Option<PathBuf>,
    },
}

#[derive(Subcommand, Debug)]
pub enum GroupAction {
    /// Create or replace a group; a retired prefix resolves to its live one.
    Set {
        /// Lowercase letters, digits, and -; not a registered or retired prefix.
        name: String,
        #[arg(required = true, add = ArgValueCandidates::new(crate::complete::prefixes))]
        prefixes: Vec<String>,
    },
    /// Delete a group. Its projects stay registered.
    Rm {
        #[arg(add = ArgValueCandidates::new(crate::complete::groups))]
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum BlobAction {
    /// Probe local cache and encrypted remote state for one logical blob attachment.
    Check {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        name: String,
    },
    /// Preserve suspect local bytes and install a verified replacement from the remote.
    Repair {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        name: String,
    },
    /// Remove one verified local cache object after proving an independent copy, or explicitly abandon an unreferenced last local copy.
    Prune {
        store: String,
        sha256: String,
        /// Explicitly discard an unreferenced last local copy after complete reachability check.
        #[arg(long)]
        abandon: bool,
    },
    /// Report candidate unreferenced remote blob objects across reachable records without deleting anything.
    Gc { store: String },
    /// Convert one eligible ordinary Git attachment at a pinned revision into a verified blob declaration.
    Migrate {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        name: String,
        /// Pinned Git revision to read the tracked attachment from.
        #[arg(long, value_name = "COMMIT")]
        at: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum RetainedAction {
    /// Read retained intent and observations at an immutable records revision.
    State {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[arg(long, value_name = "COMMIT")]
        at: Option<String>,
        #[arg(long)]
        host: Option<String>,
        /// Also scan every other reachable registered project for incoming next_owner custody.
        #[arg(long, conflicts_with = "at")]
        all_projects: bool,
    },
    /// Verify and publish a resumable retained host checkpoint.
    Checkpoint {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        id: String,
        #[arg(long, value_name = "PATH")]
        request: PathBuf,
    },
    /// Transfer retained custody after durable receiver publication.
    Transfer {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        from: String,
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        to: String,
        #[arg(long, value_name = "PATH")]
        request: PathBuf,
    },
    /// Reconcile pending lifecycle operations while preserving custody.
    Reconcile {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        coordinator: String,
        #[arg(long, value_name = "PATH")]
        request: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum DecisionAction {
    /// Open a named human decision on a task.
    Open {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        task: String,
        /// Caller-generated lowercase UUIDv4; omit to generate one.
        #[arg(long, value_name = "UUID")]
        id: Option<String>,
        /// Decision kind: drop, suggestion, question, or approval.
        #[arg(
            long,
            value_name = "KIND",
            add = ArgValueCandidates::new(crate::complete::decision_kinds),
            add = ValueSet,
            value_parser = ValueSet
        )]
        kind: String,
        /// Workflow or tool opening the decision (e.g. scope, curate, workflow).
        #[arg(long, value_name = "ORIGIN")]
        origin: String,
        /// Human-facing request text.
        #[arg(long, value_name = "TEXT")]
        text: String,
        /// Append a stamped scope verdict note and update idea review metadata in the same save.
        #[arg(long, value_name = "TEXT")]
        scope_verdict: Option<String>,
        /// Artifact pin repository label (with --artifact-path and --artifact-commit).
        #[arg(long, value_name = "REPO")]
        artifact_repo: Option<String>,
        /// Artifact pin normalized relative path.
        #[arg(long, value_name = "RELPATH")]
        artifact_path: Option<String>,
        /// Artifact pin Git commit hash (with --artifact-repo and --artifact-path).
        #[arg(long, value_name = "COMMIT")]
        artifact_commit: Option<String>,
        /// Artifact pin SHA-256 digest (with --artifact-path).
        #[arg(long, value_name = "SHA256")]
        artifact_sha256: Option<String>,
        /// Convert a format-1 awaiting_user: true idea into this named question in one save.
        #[arg(long)]
        replace_awaiting_user: bool,
        /// Actor opening or attributed to the decision; defaults to configured owner when direct.
        #[arg(long, value_name = "ACTOR")]
        by: Option<String>,
        /// Original source citation for relayed or historical opens; requires explicit --by.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
        /// Historical opening timestamp (RFC 3339 UTC); requires both --by and --source.
        #[arg(long, value_name = "AT")]
        opened_at: Option<String>,
        /// Evidenced historical scope digest; only valid with --opened-at.
        #[arg(long, value_name = "DIGEST")]
        opening_scope: Option<String>,
    },
    /// Answer an open human decision on a task.
    #[command(group(clap::ArgGroup::new("answer_outcome").args(["accept", "decline", "reply"]).required(true)))]
    Answer {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        task: String,
        #[arg(value_name = "UUID")]
        decision: String,
        /// Accept the decision with the human's answer text.
        #[arg(long, value_name = "TEXT", conflicts_with_all = ["decline", "reply"])]
        accept: Option<String>,
        /// Decline the decision with the human's answer text.
        #[arg(long, value_name = "TEXT", conflicts_with_all = ["accept", "reply"])]
        decline: Option<String>,
        /// Reply to a question decision with the human's answer text.
        #[arg(long, value_name = "TEXT", conflicts_with_all = ["accept", "decline"])]
        reply: Option<String>,
        /// Displayed current scope fingerprint binding drop acceptance to what the human saw.
        #[arg(long, value_name = "TOKEN")]
        seen_scope: Option<String>,
        /// Respondent; defaults to configured owner when direct.
        #[arg(long, value_name = "ACTOR")]
        by: Option<String>,
        /// Original source citation for relayed answers; requires explicit --by.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
    },
    /// Withdraw an open human decision on a task.
    Withdraw {
        #[arg(value_name = "ID", add = ArgValueCompleter::new(crate::complete::id_directed))]
        task: String,
        #[arg(value_name = "UUID")]
        decision: String,
        /// Reason for withdrawing the decision.
        #[arg(long, value_name = "TEXT")]
        reason: String,
        /// Actor withdrawing the decision; defaults to configured owner when direct.
        #[arg(long, value_name = "ACTOR")]
        by: Option<String>,
        /// Original source citation for relayed withdrawals; requires explicit --by.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
    },
}

#[derive(Debug, clap::Subcommand)]
pub enum RecordsAction {
    /// Check whether a records operation can run locally.
    Route {
        /// Read the routing descriptor.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
        /// Select the operation to guard.
        #[arg(long, value_enum)]
        operation: crate::records_sync::route::Operation,
        /// Check the exact destination of a maintenance operation.
        #[arg(long, value_name = "PATH")]
        destination: Option<PathBuf>,
    },
    /// Publish a verified committed records revision.
    Push {
        /// Read the host-local publisher configuration.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
    },
    /// Capture a verified encrypted records backup.
    Backup {
        /// Read the backup deployment configuration.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
    },
    /// Restore a verified encrypted records backup.
    Restore {
        /// Read the backup deployment configuration.
        #[arg(long, value_name = "PATH")]
        config: PathBuf,
        /// Identifier of the completed capture.
        #[arg(long)]
        capture: String,
        /// Create the restored checkout at this unused destination.
        #[arg(long, value_name = "PATH")]
        destination: PathBuf,
    },
}

impl Command {
    /// The refusal `list` and `search` give, before any scan, when a pretty-only display
    /// switch meets JSON output.
    pub fn pretty_only_error(&self) -> Option<crate::error::Error> {
        match self {
            Command::List { list } | Command::Search { list, .. } => list.pretty_only_error(),
            _ => None,
        }
    }

    /// The verb a record commit names for this command, or `None` for a command that never
    /// writes a record (docs/project-operations.md). `init`, `rename`, `retire`, `unretire` and
    /// `unregister` keep their own procedures and commit nothing.
    pub fn commit_verb(&self) -> Option<&'static str> {
        Some(match self {
            Command::Retained {
                action: RetainedAction::State { .. },
            } => return None,
            Command::Retained { .. } => "retained",
            Command::Decision { .. } => "decision",
            Command::Intent {
                action: IntentAction::Record { .. },
            } => "intent",
            Command::Add { .. } => "add",
            Command::Edit { .. } => "edit",
            Command::Note { .. } => "note",
            Command::Dep { .. } => "dep",
            Command::Start { .. } => "start",
            Command::Park(_) => "park",
            Command::Done { .. } => "done",
            Command::Drop { .. } => "drop",
            Command::Release { .. } => "release",
            Command::Block { .. } => "block",
            Command::Unblock { .. } => "unblock",
            Command::Shelve { .. } => "shelve",
            Command::Unshelve { .. } => "unshelve",
            Command::Attach { .. } => "attach",
            Command::ArchiveNotes {
                expect: Some(_), ..
            } => "archive-notes",
            Command::Detach { .. } => "detach",
            Command::Blob {
                action: BlobAction::Migrate { .. },
            } => "blob migrate",
            Command::Feedback { .. } => "feedback",
            Command::Move { .. } => "move",
            Command::Migrate { .. } => "migrate",
            Command::Decay { apply: true, .. } => "decay",
            Command::Revive { .. } => "revive",
            _ => return None,
        })
    }
}
