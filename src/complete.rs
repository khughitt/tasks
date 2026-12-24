//! Completion candidates for the `CompleteEnv` protocol.
//!
//! Nothing here is reachable from a command path, and nothing here returns `Result`.
//! Completion runs on every TAB with no error channel — the bash stub discards
//! `COMPREPLY` when the completer exits non-zero, and a write to stderr corrupts the
//! prompt — so every failure yields an empty candidate list instead. This is the
//! deliberate exception to the repo's fail-early rule recorded in
//! `docs/user-guide.md`.

use std::ffi::OsStr;
use std::path::PathBuf;

use clap::CommandFactory;
use clap_complete::{ArgValueCandidates, CompletionCandidate};

use crate::cli::Cli;
use crate::model::{Complexity, Process, Size, Status, Task, TaskId};
use crate::registry::Registry;
use crate::repo::Project;
use crate::scope::Origin;
use crate::shorthand::Shorthand;

fn plain(
    values: impl IntoIterator<Item = impl Into<std::ffi::OsString>>,
) -> Vec<CompletionCandidate> {
    values.into_iter().map(CompletionCandidate::new).collect()
}

/// Marks an `ArgValueCandidates` list as a closed value set (a table-declared enum)
/// rather than id-directed completion of live data. `surface::kind` reads it.
///
/// Attached twice to an option: `add = ValueSet` is the marker the surface walk reads,
/// and `value_parser = ValueSet` enforces the set, so a value outside it is a usage
/// error (exit 2) naming the option and the value, as the shared CLI vocabulary requires,
/// rather than a validation failure after parsing. A typed option whose parser already
/// enforces the same set (`--priority`, a `u8` range) carries the marker alone.
#[derive(Clone, Debug)]
pub struct ValueSet;
impl clap::builder::ArgExt for ValueSet {}

impl clap::builder::TypedValueParser for ValueSet {
    type Value = String;

    fn parse_ref(
        &self,
        cmd: &clap::Command,
        arg: Option<&clap::Arg>,
        value: &OsStr,
    ) -> std::result::Result<String, clap::Error> {
        use clap::error::{ContextKind, ContextValue, ErrorKind};

        let arg = arg.expect("a ValueSet parser is attached to an argument");
        let accepted: Vec<String> = arg
            .get::<ArgValueCandidates>()
            .expect("a ValueSet argument carries ArgValueCandidates")
            .candidates()
            .into_iter()
            .map(|candidate| candidate.get_value().to_string_lossy().into_owned())
            .collect();
        let value = value.to_string_lossy();
        if accepted.iter().any(|accepted| *accepted == value) {
            return Ok(value.into_owned());
        }
        let mut error = clap::Error::new(ErrorKind::InvalidValue).with_cmd(cmd);
        error.insert(
            ContextKind::InvalidArg,
            ContextValue::String(arg.to_string()),
        );
        error.insert(
            ContextKind::InvalidValue,
            ContextValue::String(value.into_owned()),
        );
        error.insert(ContextKind::ValidValue, ContextValue::Strings(accepted));
        Err(error)
    }
}

/// The five priorities, for completion and for the surface.
pub fn priorities() -> Vec<CompletionCandidate> {
    plain(["0", "1", "2", "3", "4"])
}

pub fn date_fields() -> Vec<CompletionCandidate> {
    plain(crate::when::DateField::ALL.map(crate::when::DateField::as_str))
}

/// Every status. `edit --status`, `list --status`, `tags --status`.
pub fn statuses() -> Vec<CompletionCandidate> {
    plain(Status::ALL.iter().map(|status| status.as_str()))
}

/// The two `add` accepts.
pub fn add_statuses() -> Vec<CompletionCandidate> {
    plain([Status::Idea.as_str(), Status::Todo.as_str()])
}

/// The statuses `edit --status` sets: every one but shelved, which only `shelve` enters,
/// and moved, which only `move` enters.
pub fn edit_statuses() -> Vec<CompletionCandidate> {
    plain(
        Status::ALL
            .iter()
            .filter(|status| !matches!(status, Status::Shelved | Status::Moved))
            .map(|status| status.as_str()),
    )
}

pub fn sizes() -> Vec<CompletionCandidate> {
    plain(Size::ALL.iter().map(|size| size.as_str()))
}

/// The three `--complexity` / `--max-complexity` levels.
pub fn complexities() -> Vec<CompletionCandidate> {
    plain(Complexity::ALL.iter().map(|level| level.as_str()))
}

pub fn processes() -> Vec<CompletionCandidate> {
    plain(Process::ALL.iter().map(|process| process.as_str()))
}

pub fn origins() -> Vec<CompletionCandidate> {
    plain(
        crate::model::Origin::ALL
            .iter()
            .map(|origin| origin.as_str()),
    )
}

/// `--origin` as a filter: the origins, then `none` for unknown.
pub fn filter_origins() -> Vec<CompletionCandidate> {
    plain(
        crate::model::Origin::ALL
            .iter()
            .map(|origin| origin.as_str())
            .chain([crate::filter::NONE]),
    )
}

/// `--size` as a filter: the sizes, then `none` for unsized.
pub fn filter_sizes() -> Vec<CompletionCandidate> {
    plain(
        Size::ALL
            .iter()
            .map(|size| size.as_str())
            .chain([crate::filter::NONE]),
    )
}

/// `--complexity` as a filter: the levels, then `none` for unassessed.
pub fn filter_complexities() -> Vec<CompletionCandidate> {
    plain(
        Complexity::ALL
            .iter()
            .map(|level| level.as_str())
            .chain([crate::filter::NONE]),
    )
}

/// `--process` as a filter: the processes, then `none` for unassessed.
pub fn filter_processes() -> Vec<CompletionCandidate> {
    plain(
        Process::ALL
            .iter()
            .map(|process| process.as_str())
            .chain([crate::filter::NONE]),
    )
}

/// The two `park --waiting-on` accepts.
pub fn waiting_on() -> Vec<CompletionCandidate> {
    plain(crate::claims::WaitingOn::ALL.iter().map(|who| who.as_str()))
}

/// The eight `park --reason` accepts.
pub fn reason() -> Vec<CompletionCandidate> {
    plain(
        crate::claims::Reason::ALL
            .iter()
            .map(|reason| reason.as_str()),
    )
}

/// The conditions `--require` accepts: the token names, then after `sessions-idle=` or
/// `sessions-exited=` the harnesses not yet in the list, keeping what was already typed.
pub fn require(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    for key in ["sessions-idle=", "sessions-exited="] {
        if let Some(list) = current.strip_prefix(key) {
            let (entered, fragment) = list.split_at(list.rfind(',').map_or(0, |index| index + 1));
            let taken: Vec<&str> = entered.split(',').collect();
            return plain(
                std::iter::once("all")
                    .filter(|_| entered.is_empty())
                    .chain(crate::conditions::HARNESSES)
                    .filter(|name| name.starts_with(fragment) && !taken.contains(name))
                    .map(|name| format!("{key}{entered}{name}")),
            );
        }
    }
    plain(
        [
            "idle",
            "unattended",
            "user-present",
            "tty",
            "tty-preferred",
            "wayland",
            "records-exclusive",
            "sessions-idle",
            "sessions-exited",
            "stop-service=",
            "host=current",
            "host=all",
        ]
        .into_iter()
        .filter(|token| token.starts_with(current)),
    )
}

/// All document kinds accepted by `docs --kind`.
pub fn doc_kinds() -> Vec<CompletionCandidate> {
    plain(
        crate::commands::docs::Kind::ALL
            .iter()
            .map(|kind| kind.as_str()),
    )
}

/// The decision kinds accepted by `decision open --kind` and `park --decision-kind`.
pub fn decision_kinds() -> Vec<CompletionCandidate> {
    plain(["drop", "suggestion", "question", "approval"])
}

/// List and literal search accept record sort keys and session-based focus.
pub fn sorts() -> Vec<CompletionCandidate> {
    plain(["priority", "updated", "created", "focus"])
}

pub fn goal_sorts() -> Vec<CompletionCandidate> {
    plain(
        crate::goals::GoalSort::ALL
            .into_iter()
            .map(crate::goals::GoalSort::as_str),
    )
}

/// Common cadences. A convenience, not the accepted set: any interval matching the
/// grammar in docs/user-guide.md is valid.
pub fn intervals() -> Vec<CompletionCandidate> {
    plain(["7d", "14d", "30d", "90d"])
}

/// Convenience candidates for `--defer`; any valid date or interval is accepted.
pub fn defer_dates() -> Vec<CompletionCandidate> {
    plain(["30d", "60d", "90d"])
}

/// The keys `commands::projects::ProjectSort::parse` accepts. Separate from `sorts`:
/// projects rank by size, activity, and focus, tasks by priority and their own dates.
pub fn project_sorts() -> Vec<CompletionCandidate> {
    plain(["prefix", "size", "activity", "focus"])
}

/// The two `graph --format` renders.
pub fn graph_formats() -> Vec<CompletionCandidate> {
    plain(
        crate::query::GraphFormat::ALL
            .iter()
            .map(|format| format.as_str()),
    )
}

/// The modes `style::ColorMode::resolve` accepts.
pub fn colors() -> Vec<CompletionCandidate> {
    plain(["auto", "always", "never"])
}

pub fn categories() -> Vec<CompletionCandidate> {
    plain(crate::commands::feedback::CATEGORIES)
}

/// Registered prefixes, in registry order. An unreadable registry offers nothing.
pub fn prefixes() -> Vec<CompletionCandidate> {
    let Ok(registry) = Registry::load() else {
        return Vec::new();
    };
    plain(registry.projects.keys().cloned().collect::<Vec<_>>())
}

/// Complete the last prefix, preserving the part of the list already entered.
pub(crate) fn project_list(current: &OsStr) -> Vec<CompletionCandidate> {
    let (Some(current), Ok(registry)) = (current.to_str(), Registry::load()) else {
        return Vec::new();
    };
    let (leading, fragment) = current.split_at(current.rfind(',').map_or(0, |index| index + 1));
    plain(
        registry
            .projects
            .keys()
            .filter(|prefix| prefix.starts_with(fragment.trim_start()))
            .map(|prefix| format!("{leading}{prefix}")),
    )
}

/// Declared group names, in name order. An unreadable registry offers nothing.
pub fn groups() -> Vec<CompletionCandidate> {
    let Ok(registry) = Registry::load() else {
        return Vec::new();
    };
    plain(registry.groups.keys().cloned().collect::<Vec<_>>())
}

/// Subcommands whose first positional is a task id. `add`'s is a title, so it has no
/// subject; guessing one there would read `tasks add fam-000001 --parent <TAB>` as an
/// invocation against `fam`.
const ID_FIRST: [&str; 13] = [
    "show", "root", "tree", "edit", "note", "start", "done", "drop", "block", "unblock", "shelve",
    "unshelve", "dep",
];

/// What the words on the command line say about the invocation. Only the parts the
/// candidate scopes need; everything else is discarded.
#[derive(Debug, Default, PartialEq)]
pub struct Line {
    pub subcommand: Option<String>,
    pub dir: Option<PathBuf>,
    pub project: Option<String>,
    pub projects: Option<String>,
    pub subject: Option<TaskId>,
    pub all_projects: bool,
    pub group: Option<String>,
}

/// The user's command line, from this process's own argv.
///
/// The transport is `tasks -- tasks -C dir show tasks-`: everything after the first `--`
/// is what the shell had, `words[0]` being the binary name. `_CLAP_COMPLETE_INDEX` names
/// the word under the cursor, which is the fragment being completed rather than context,
/// so it is blanked instead of removed — every other word keeps its own index.
pub fn line() -> Line {
    let argv: Vec<String> = std::env::args().collect();
    let Some(dashes) = argv.iter().skip(1).position(|word| word == "--") else {
        return Line::default();
    };
    let words: Vec<String> = argv[dashes + 2..].to_vec();
    let cursor: usize = std::env::var("_CLAP_COMPLETE_INDEX")
        .ok()
        .and_then(|index| index.parse().ok())
        .unwrap_or(usize::MAX);
    let mut refs: Vec<Option<&str>> = words.iter().map(|word| Some(word.as_str())).collect();
    if cursor < refs.len() {
        refs[cursor] = None;
    }
    walk(&refs)
}

/// Classify each word the way clap will. Value-taking is read off the built `Command`
/// rather than a hardcoded list, so a new flag cannot desynchronize this walk.
fn walk(words: &[Option<&str>]) -> Line {
    let root = Cli::command();
    let mut line = Line::default();
    let mut sub: Option<clap::Command> = None;
    let mut positionals: Vec<&str> = Vec::new();
    let mut escaped = false;
    let mut index = 1; // words[0] is the binary name

    while index < words.len() {
        let Some(word) = words[index] else {
            // The cursor. Never context: not a subcommand, not a positional.
            if sub.is_none() {
                return Line::default();
            }
            index += 1;
            continue;
        };
        index += 1;

        if !escaped && word == "--" {
            escaped = true;
            continue;
        }
        if escaped || !word.starts_with('-') || word == "-" {
            match &sub {
                Some(_) => positionals.push(word),
                None => match root.get_subcommands().find(|c| c.get_name() == word) {
                    Some(found) => {
                        line.subcommand = Some(word.to_string());
                        sub = Some(found.clone());
                    }
                    None => return Line::default(),
                },
            }
            continue;
        }

        let (arg, attached) = match word.strip_prefix("--") {
            Some(rest) => match rest.split_once('=') {
                Some((name, value)) => (find_long(&root, sub.as_ref(), name), Some(value)),
                None => (find_long(&root, sub.as_ref(), rest), None),
            },
            None => {
                let rest = &word[1..];
                let Some(short) = rest.chars().next() else {
                    continue;
                };
                let tail = &rest[short.len_utf8()..];
                let attached = (!tail.is_empty()).then(|| tail.strip_prefix('=').unwrap_or(tail));
                (find_short(&root, sub.as_ref(), short), attached)
            }
        };
        let Some(arg) = arg else { continue };

        let mut values: Vec<&str> = Vec::new();
        if arg.get_action().takes_values() {
            match attached {
                Some(value) => values.push(value),
                None => {
                    let max = arg.get_num_args().map_or(1, |range| range.max_values());
                    while values.len() < max && index < words.len() {
                        let Some(next) = words[index] else {
                            // The option's value is the word being completed. That is the
                            // ordinary case for every option-valued completion, not
                            // ambiguity: stop consuming, and keep everything the walk has
                            // already learned. `-C <cursor>` records no directory and
                            // falls back to the process's own, which is what the spec asks.
                            break;
                        };
                        if next.starts_with('-') && next != "-" {
                            break;
                        }
                        values.push(next);
                        index += 1;
                    }
                }
            }
        }
        record(&mut line, arg, &values);
    }

    if let Some(name) = &line.subcommand
        && ID_FIRST.contains(&name.as_str())
        && let Some(first) = positionals.first()
    {
        // A bare suffix names a task in the directory's project, exactly as on execution.
        line.subject = match start(&line) {
            Some(start) => Shorthand::new(start)
                .parse(&Registry::load().unwrap_or_default(), first)
                .ok(),
            None => TaskId::parse_input(first).ok(),
        };
    }
    line
}

/// The subcommand's arg, else the root's — where the globals `-C`, `--pretty`, `--color`
/// are declared.
fn find_long<'a>(
    root: &'a clap::Command,
    sub: Option<&'a clap::Command>,
    name: &str,
) -> Option<&'a clap::Arg> {
    let matches = |arg: &&clap::Arg| arg.get_long() == Some(name);
    sub.and_then(|sub| sub.get_arguments().find(matches))
        .or_else(|| root.get_arguments().find(matches))
}

fn find_short<'a>(
    root: &'a clap::Command,
    sub: Option<&'a clap::Command>,
    short: char,
) -> Option<&'a clap::Arg> {
    let matches = |arg: &&clap::Arg| arg.get_short() == Some(short);
    sub.and_then(|sub| sub.get_arguments().find(matches))
        .or_else(|| root.get_arguments().find(matches))
}

fn record(line: &mut Line, arg: &clap::Arg, values: &[&str]) {
    match arg.get_id().as_str() {
        "dir" => {
            if let Some(value) = values.last() {
                line.dir = Some(PathBuf::from(value));
            }
        }
        "project" => {
            if let Some(value) = values.last() {
                line.project = Some((*value).to_string());
            }
        }
        "projects" => {
            if let Some(value) = values.last() {
                line.projects = Some((*value).to_string());
            }
        }
        "group" => {
            if let Some(value) = values.last() {
                line.group = Some((*value).to_string());
            }
        }
        "all_projects" => line.all_projects = true,
        _ => {}
    }
}

/// The effective directory: the last `-C`, else the cwd.
fn start(line: &Line) -> Option<PathBuf> {
    match &line.dir {
        Some(dir) => Some(dir.clone()),
        None => std::env::current_dir().ok(),
    }
}

/// The project at the effective directory, if there is one.
fn open_local(line: &Line) -> Option<Project> {
    Project::locate(&start(line)?).ok()
}

/// A fragment that can only grow into a bare suffix: one to six lowercase hex digits.
fn is_suffix_fragment(current: &str) -> bool {
    (1..=6).contains(&current.len())
        && current
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
}

/// What `id` offers for the typed fragment: its canonical form when that matches, and its
/// bare suffix when the fragment is hex and `id` is in the local project. A shell keeps
/// only candidates that begin with the word, so a suffix fragment needs suffix candidates.
fn offers(id: &TaskId, current: &str, local: Option<&str>) -> Vec<String> {
    let mut offered = Vec::new();
    let full = id.to_string();
    if full.starts_with(current) {
        offered.push(full);
    }
    if is_suffix_fragment(current)
        && local == Some(id.prefix.as_str())
        && id.hex.starts_with(current)
    {
        offered.push(id.hex.clone());
    }
    offered
}

/// A registered project, if the registry knows it and it is reachable.
fn open_prefix(registry: &Registry, prefix: &str) -> Option<Project> {
    if !crate::scope::is_reachable(registry, prefix).unwrap_or(false) {
        return None;
    }
    crate::scope::open_registered(registry, prefix, Origin::Prefix).ok()
}

/// The prefix the user has typed ahead of `-`, when it is a well-formed one.
fn typed_prefix(current: &str) -> Option<&str> {
    let (prefix, _) = current.split_once('-')?;
    crate::model::is_valid_prefix(prefix).then_some(prefix)
}

/// Local first, foreign by typed prefix — the write-side rule in
/// `docs/task-model.md`. A prefix equal to `base`'s completes from
/// `base`, so a worktree beats the registered root of the same project.
fn local_or_foreign(registry: &Registry, base: Option<Project>, current: &str) -> Vec<Task> {
    if let Some(prefix) = typed_prefix(current)
        && base.as_ref().is_none_or(|project| project.prefix != prefix)
        && let Some(foreign) = open_prefix(registry, prefix)
    {
        return foreign.scan_lenient().0;
    }
    base.map(|project| project.scan_lenient().0)
        .unwrap_or_default()
}

/// An id, described when its task can be read. `dep --rm` offers dependencies that may
/// be unreachable, so a missing task drops the description, never the candidate.
fn described(id: &str, task: Option<&Task>) -> CompletionCandidate {
    let help = task.map(|task| {
        clap::builder::StyledStr::from(format!("{}  {}", task.status.as_str(), task.title))
    });
    CompletionCandidate::new(id).help(help)
}

/// Open before closed, then id ascending — the ordering both `candidates` and
/// `dependencies` present. An id with no status to be "open" with (an unresolvable
/// dependency) sorts alongside the closed ones.
fn open_then_id(a_open: bool, a_id: &TaskId, b_open: bool, b_id: &TaskId) -> std::cmp::Ordering {
    b_open.cmp(&a_open).then_with(|| a_id.cmp(b_id))
}

/// Filter to the typed fragment, open tasks first, each group by id. `local` is the
/// prefix a bare suffix stands for in this invocation.
fn candidates(tasks: Vec<Task>, current: &str, local: Option<&str>) -> Vec<CompletionCandidate> {
    let mut matching: Vec<(Task, Vec<String>)> = tasks
        .into_iter()
        .map(|task| {
            let offered = offers(&task.id, current, local);
            (task, offered)
        })
        .filter(|(_, offered)| !offered.is_empty())
        .collect();
    matching.sort_by(|(a, _), (b, _)| {
        open_then_id(a.status.is_open(), &a.id, b.status.is_open(), &b.id)
    });
    matching
        .iter()
        .flat_map(|(task, offered)| offered.iter().map(|id| described(id, Some(task))))
        .collect()
}

fn local_prefix(line: &Line) -> Option<String> {
    open_local(line).map(|project| project.prefix)
}

/// `show`, `root`, and every id-taking write.
pub fn id_directed(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let registry = Registry::load().unwrap_or_default();
    let local = open_local(&line);
    let prefix = local.as_ref().map(|project| project.prefix.clone());
    candidates(
        local_or_foreign(&registry, local, current),
        current,
        prefix.as_deref(),
    )
}

/// The project a new or edited task lands in: `--project`, else the subject id's project,
/// else the effective directory's. A subject whose prefix matches the local project keeps
/// the local checkout, as the write path does.
fn destination(registry: &Registry, line: &Line) -> Option<Project> {
    if let Some(prefix) = &line.project {
        return open_prefix(registry, prefix);
    }
    let local = open_local(line);
    let Some(subject) = &line.subject else {
        return local;
    };
    if local
        .as_ref()
        .is_some_and(|project| project.prefix == subject.prefix)
    {
        return local;
    }
    open_prefix(registry, &subject.prefix)
}

/// Read IDs follow typed prefixes, retaining matching local checkouts. Explicit
/// scopes win: a registered project root or the requested set of reachable projects.
pub fn scoped(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let registry = Registry::load().unwrap_or_default();
    let mut tasks = Vec::new();
    if line.all_projects || line.group.is_some() || line.projects.is_some() {
        // Best effort, like every completion: an undeclared group offers nothing.
        let members: std::collections::BTreeSet<&str> = match (&line.group, &line.projects) {
            (Some(name), _) => registry
                .groups
                .get(name)
                .into_iter()
                .flatten()
                .map(String::as_str)
                .collect(),
            (_, Some(prefixes)) => prefixes
                .split(',')
                .map(|prefix| registry.canonical_prefix(prefix.trim()))
                .collect(),
            _ => registry.projects.keys().map(String::as_str).collect(),
        };
        // Wide reads leave a retired project out (docs/project-operations.md), so its ids
        // are not offered either.
        for prefix in members {
            if let Some(project) = open_prefix(&registry, prefix)
                && project.retired.is_none()
            {
                tasks.extend(project.scan_lenient().0);
            }
        }
    } else if let Some(prefix) = &line.project {
        if let Some(project) = open_prefix(&registry, prefix) {
            tasks.extend(project.scan_lenient().0);
        }
    } else {
        tasks = local_or_foreign(&registry, open_local(&line), current);
    }
    candidates(tasks, current, local_prefix(&line).as_deref())
}

/// Read filters accept scoped IDs and the literal for an unset parent.
pub(crate) fn parent_filter(current: &OsStr) -> Vec<CompletionCandidate> {
    let mut candidates = scoped(current);
    if current
        .to_str()
        .is_some_and(|prefix| crate::filter::NONE.starts_with(prefix))
    {
        candidates.push(CompletionCandidate::new(crate::filter::NONE));
    }
    candidates
}

/// `--parent`: a parent must live in the same project as its child, and never the child
/// itself — `apply_fields` rejects a task named as its own parent the same way `dep`
/// rejects a self-dependency.
pub fn destination_ids(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let registry = Registry::load().unwrap_or_default();
    let mut tasks = destination(&registry, &line)
        .map(|project| project.scan_lenient().0)
        .unwrap_or_default();
    if let Some(subject) = &line.subject {
        tasks.retain(|task| &task.id != subject);
    }
    candidates(tasks, current, local_prefix(&line).as_deref())
}

/// `--depends` and `dep --on`: whatever `Resolver` can reach *from the destination*,
/// excluding the subject itself — a task cannot depend on itself, and `dep::run` and
/// `apply_fields` both reject a self-dependency with a `cycle` error.
/// `apply_fields` and `dep::run` both build their `Resolver` on the project being written
/// to, so a worktree's own ids are the ones `add --project` would reject.
pub fn resolvable(current: &OsStr) -> Vec<CompletionCandidate> {
    resolvable_where(current, |_, _| true)
}

/// `--piece`: resolvable ids outside the written record's own project, since a piece is
/// always foreign.
pub fn foreign_resolvable(current: &OsStr) -> Vec<CompletionCandidate> {
    resolvable_where(current, |task, own| {
        own.is_none_or(|own| task.id.prefix != own)
    })
}

/// Resolvable candidates that `keep` accepts, given the written record's project prefix.
fn resolvable_where(
    current: &OsStr,
    keep: impl Fn(&Task, Option<&str>) -> bool,
) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let registry = Registry::load().unwrap_or_default();
    let base = destination(&registry, &line);
    let base_prefix = base.as_ref().map(|project| project.prefix.clone());
    let local = open_local(&line);
    let prefix = local.as_ref().map(|project| project.prefix.clone());
    let mut tasks = local_or_foreign(&registry, base, current);
    // A suffix means the local project even when the write goes to another one, and a
    // dependency may cross projects, so the local tasks are reachable candidates too.
    if is_suffix_fragment(current)
        && base_prefix != prefix
        && let Some(local) = local
    {
        tasks.extend(local.scan_lenient().0);
    }
    if let Some(subject) = &line.subject {
        tasks.retain(|task| &task.id != subject);
    }
    tasks.retain(|task| keep(task, base_prefix.as_deref()));
    candidates(tasks, current, prefix.as_deref())
}

/// `dep --rm`: only what the task already depends on. Removal does not resolve ids, so an
/// unreachable dependency stays a candidate and simply loses its description.
pub fn dependencies(current: &OsStr) -> Vec<CompletionCandidate> {
    own_ids(current, |task| &task.depends)
}

/// `--rm-piece`: only the record's own declared pieces, as `dependencies` offers its
/// dependencies.
pub fn pieces(current: &OsStr) -> Vec<CompletionCandidate> {
    own_ids(current, |task| &task.pieces)
}

fn own_ids(current: &OsStr, list: impl Fn(&Task) -> &[TaskId]) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let registry = Registry::load().unwrap_or_default();
    let (Some(subject), Some(project)) = (&line.subject, destination(&registry, &line)) else {
        return Vec::new();
    };
    let Ok(task) = project.read_task(subject) else {
        return Vec::new();
    };
    let host = crate::config::HostConfig::default();
    let mut resolver = crate::resolve::Resolver::new(&project, &registry, &host);
    resolver.set_fetch(crate::resolve::Fetch::Disabled);
    let local = local_prefix(&line);
    let mut resolved: Vec<(TaskId, Option<Task>, Vec<String>)> = list(&task)
        .iter()
        .map(|id| (id, offers(id, current, local.as_deref())))
        .filter(|(_, offered)| !offered.is_empty())
        .map(|(id, offered)| {
            (
                id.clone(),
                resolver.resolve_task(id).ok().flatten(),
                offered,
            )
        })
        .collect();
    // Open dependencies before closed-or-unresolvable, each group by id ascending —
    // the same ordering `candidates` applies, via the same helper.
    resolved.sort_by(|(a_id, a_task, _), (b_id, b_task, _)| {
        let a_open = a_task.as_ref().is_some_and(|task| task.status.is_open());
        let b_open = b_task.as_ref().is_some_and(|task| task.status.is_open());
        open_then_id(a_open, a_id, b_open, b_id)
    });
    resolved
        .iter()
        .flat_map(|(_, task, offered)| offered.iter().map(|id| described(id, task.as_ref())))
        .collect()
}

/// Registered projects that accept feedback, from their configs alone.
pub fn feedback_owners() -> Vec<CompletionCandidate> {
    let registry = Registry::load().unwrap_or_default();
    plain(
        crate::commands::feedback::owners(&registry)
            .into_iter()
            .map(|(prefix, _)| prefix)
            .collect::<Vec<_>>(),
    )
}

/// Open feedback in the owner the line's `--project` names; nothing without one.
pub fn feedback_recur(current: &OsStr) -> Vec<CompletionCandidate> {
    let Some(current) = current.to_str() else {
        return Vec::new();
    };
    let line = line();
    let Some(owner) = line.project.clone() else {
        return Vec::new();
    };
    let registry = Registry::load().unwrap_or_default();
    let Some(project) = open_prefix(&registry, &owner) else {
        return Vec::new();
    };
    let tasks = project
        .scan_lenient()
        .0
        .into_iter()
        .filter(crate::commands::feedback::is_open_feedback)
        .collect();
    candidates(tasks, current, local_prefix(&line).as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The words a shell sends, with `None` marking the cursor.
    fn walked(words: &[&str], cursor: usize) -> Line {
        let mut words: Vec<Option<&str>> = words.iter().map(|word| Some(*word)).collect();
        if cursor < words.len() {
            words[cursor] = None;
        }
        walk(&words)
    }

    #[test]
    fn the_subject_is_the_first_positional_of_an_id_taking_subcommand() {
        let line = walked(&["tasks", "edit", "sci-000001", "--parent", ""], 4);
        assert_eq!(line.subcommand.as_deref(), Some("edit"));
        assert_eq!(
            line.subject.map(|id| id.to_string()),
            Some("sci-000001".into())
        );
    }

    #[test]
    fn adds_title_is_not_a_subject_even_when_it_parses_as_an_id() {
        let line = walked(&["tasks", "add", "fam-000001", "--parent", ""], 4);
        assert_eq!(line.subcommand.as_deref(), Some("add"));
        assert_eq!(line.subject, None, "add's first positional is a title");
    }

    #[test]
    fn option_values_are_not_positionals() {
        let line = walked(
            &[
                "tasks",
                "edit",
                "--body",
                "fam-000001",
                "sci-abcdef",
                "--parent",
                "",
            ],
            6,
        );
        assert_eq!(
            line.subject.map(|id| id.to_string()),
            Some("sci-abcdef".into())
        );
    }

    #[test]
    fn a_multi_value_option_consumes_every_following_word() {
        let line = walked(
            &[
                "tasks",
                "dep",
                "sci-000001",
                "--on",
                "fam-1",
                "fam-2",
                "--rm",
                "",
            ],
            7,
        );
        assert_eq!(
            line.subject.map(|id| id.to_string()),
            Some("sci-000001".into())
        );
    }

    #[test]
    fn dir_is_read_in_every_form_and_the_last_one_wins() {
        for words in [
            vec!["tasks", "-C", "/w", "show", ""],
            vec!["tasks", "-C/w", "show", ""],
            vec!["tasks", "-C=/w", "show", ""],
        ] {
            let cursor = words.len() - 1;
            assert_eq!(
                walked(&words, cursor).dir,
                Some(PathBuf::from("/w")),
                "{words:?}"
            );
        }
        let line = walked(&["tasks", "-C", "/a", "-C", "/b", "show", ""], 6);
        assert_eq!(line.dir, Some(PathBuf::from("/b")));
    }

    #[test]
    fn project_and_all_projects_are_recorded() {
        let line = walked(
            &["tasks", "add", "T", "--project", "fam", "--parent", ""],
            6,
        );
        assert_eq!(line.project.as_deref(), Some("fam"));
        let line = walked(&["tasks", "add", "T", "--project=fam", "--parent", ""], 5);
        assert_eq!(line.project.as_deref(), Some("fam"));
        let line = walked(&["tasks", "list", "--all-projects", "--parent", ""], 4);
        assert!(line.all_projects);
        assert!(!walked(&["tasks", "list", "--parent", ""], 3).all_projects);
    }

    #[test]
    fn group_is_recorded() {
        let line = walked(&["tasks", "list", "--group", "vf", "--parent", ""], 5);
        assert_eq!(line.group.as_deref(), Some("vf"));
        assert_eq!(walked(&["tasks", "list", "--parent", ""], 3).group, None);
    }

    #[test]
    fn ambiguity_yields_no_context() {
        // an unrecognized subcommand
        assert_eq!(walked(&["tasks", "frobnicate", ""], 2).subcommand, None);
        // the subcommand itself is under the cursor
        assert_eq!(walked(&["tasks", ""], 1).subcommand, None);
        // -C's value is the word being completed
        assert_eq!(walked(&["tasks", "-C", ""], 2).dir, None);
        // a first positional that is not an id
        assert_eq!(
            walked(&["tasks", "show", "nonsense", "--"], 3).subject,
            None
        );
    }

    #[test]
    fn a_user_typed_double_dash_makes_the_rest_positional() {
        let line = walked(&["tasks", "note", "--", "sci-000001", "text"], 4);
        assert_eq!(
            line.subject.map(|id| id.to_string()),
            Some("sci-000001".into())
        );
    }
}
