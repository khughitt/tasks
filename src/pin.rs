//! Ref pins a park declares and the read-time check that says whether each still holds.
//! A pin names a ref and the commit it was queued against; with watched paths it stays
//! valid while those paths are untouched. Readers evaluate pins into a `ParkValidity`, the
//! one envelope every consumer inspects; a declared file's digest is its second kind of
//! `ValidityCheck`. Nothing here writes: a reader never mutates Git state or a store.
//! Every Git call goes through `crate::git::at`. See records
//! docs/specs/2026-12-06-park-run-conditions-design.md §6.

use crate::claims::{Park, Reason};
use crate::error::{Error, Result};
use crate::model::TaskId;
use crate::registry::Registry;
use crate::repo::Kind;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Changed paths a check lists before it says it truncated.
const CHANGED_PATHS_CAP: usize = 20;

/// A ref pinned at a full commit, optionally scoped to watched paths. `project` names
/// another registered project's checkout; absent, the parked task's own.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RefPin {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(rename = "ref")]
    pub ref_name: String,
    /// Full 40-character lowercase commit SHA.
    pub commit: String,
    /// Full ID of the cooperating merge hold for an exact quiet main pin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
}

impl RefPin {
    /// `obs:main@5b5be749[src/a.rs]`, or `main@5b5be749` with no watched paths.
    pub fn short_summary(&self) -> String {
        let mut text = String::new();
        if let Some(project) = &self.project {
            text.push_str(project);
            text.push(':');
        }
        text.push_str(&self.ref_name);
        text.push('@');
        text.push_str(short(&self.commit));
        if let Some(id) = &self.hold {
            text.push_str("+hold=");
            text.push_str(id);
        }
        if !self.paths.is_empty() {
            text.push('[');
            text.push_str(&self.paths.join(","));
            text.push(']');
        }
        text
    }
}

/// The eight leading characters of a commit.
fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

/// Whether `text` is exactly what `RefPin::short_summary` writes for some pin.
pub(crate) fn is_short_summary(text: &str) -> bool {
    let head = match text.find('[') {
        Some(open) => {
            if !text.ends_with(']') || open + 1 == text.len() - 1 {
                return false;
            }
            &text[..open]
        }
        None => text,
    };
    let Some((name, commit)) = head.rsplit_once('@') else {
        return false;
    };
    let Some((commit, hold)) = split_hold(commit) else {
        return false;
    };
    !(name.is_empty() || hold.is_some() && head != text)
        && commit.len() == 8
        && commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidityStatus {
    Valid,
    Invalidated,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PinInvalidReason {
    OtherHost,
    RepoUnreachable,
    CheckFailed,
    RefMissing,
    RefMoved,
    CommitMissing,
    HistoryDiverged,
    PathsChanged,
    /// A declared `HEAD` pin whose checkout holds uncommitted edits.
    WorktreeChanged,
    /// A declared pin watches a path in a submodule, whose changes its checkout's own Git
    /// history does not name.
    PathInSubmodule,
}

impl PinInvalidReason {
    pub fn as_str(self) -> &'static str {
        match self {
            PinInvalidReason::OtherHost => "other_host",
            PinInvalidReason::RepoUnreachable => "repo_unreachable",
            PinInvalidReason::CheckFailed => "check_failed",
            PinInvalidReason::RefMissing => "ref_missing",
            PinInvalidReason::RefMoved => "ref_moved",
            PinInvalidReason::CommitMissing => "commit_missing",
            PinInvalidReason::HistoryDiverged => "history_diverged",
            PinInvalidReason::PathsChanged => "paths_changed",
            PinInvalidReason::WorktreeChanged => "worktree_changed",
            PinInvalidReason::PathInSubmodule => "path_in_submodule",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InputInvalidReason {
    DigestChanged,
    Missing,
    NotAFile,
    Unreadable,
    /// The directory the path resolves against is not on this host.
    CwdUnreachable,
}

impl InputInvalidReason {
    pub fn as_str(self) -> &'static str {
        match self {
            InputInvalidReason::DigestChanged => "digest_changed",
            InputInvalidReason::Missing => "missing",
            InputInvalidReason::NotAFile => "not_a_file",
            InputInvalidReason::Unreadable => "unreadable",
            InputInvalidReason::CwdUnreachable => "cwd_unreachable",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidityCheck {
    Input {
        status: ValidityStatus,
        path: String,
        sha256: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        observed_sha256: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<InputInvalidReason>,
    },
    Pin {
        status: ValidityStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        project: Option<String>,
        #[serde(rename = "ref")]
        ref_name: String,
        commit: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        observed_commit: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<PinInvalidReason>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        changed_paths: Vec<String>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        changed_paths_truncated: bool,
    },
}

impl ValidityCheck {
    pub fn status(&self) -> ValidityStatus {
        match self {
            ValidityCheck::Pin { status, .. } | ValidityCheck::Input { status, .. } => *status,
        }
    }

    /// Why the check is not valid, as its JSON code; `None` when it is.
    pub fn reason(&self) -> Option<&'static str> {
        match self {
            ValidityCheck::Pin { reason, .. } => reason.map(PinInvalidReason::as_str),
            ValidityCheck::Input { reason, .. } => reason.map(InputInvalidReason::as_str),
        }
    }

    /// `[project:]ref @ <short commit> -> <short observed> (<reason>[: <changed paths>])`,
    /// the line `quiet` and `show` print for a pin that is not valid.
    pub fn describe(&self) -> String {
        match self {
            ValidityCheck::Input {
                path,
                sha256,
                observed_sha256,
                reason,
                ..
            } => {
                let mut text = format!("{path} @ {}", short(sha256));
                if let Some(observed) = observed_sha256 {
                    text.push_str(&format!(" -> {}", short(observed)));
                }
                if let Some(reason) = reason {
                    text.push_str(&format!(" ({})", reason.as_str()));
                }
                text
            }
            ValidityCheck::Pin {
                project,
                ref_name,
                commit,
                observed_commit,
                reason,
                changed_paths,
                changed_paths_truncated,
                ..
            } => {
                let mut text = String::new();
                if let Some(project) = project {
                    text.push_str(project);
                    text.push(':');
                }
                text.push_str(&format!("{ref_name} @ {}", short(commit)));
                if let Some(observed) = observed_commit {
                    text.push_str(&format!(" -> {}", short(observed)));
                }
                if let Some(reason) = reason {
                    text.push_str(&format!(" ({}", reason.as_str()));
                    if !changed_paths.is_empty() {
                        text.push_str(&format!(": {}", changed_paths.join(", ")));
                        if *changed_paths_truncated {
                            text.push_str(", ...");
                        }
                    }
                    text.push(')');
                }
                text
            }
        }
    }
}

/// Every check a park declares and their roll-up: any invalidated check invalidates the
/// park, else any unknown one leaves it unknown.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ParkValidity {
    pub status: ValidityStatus,
    pub checks: Vec<ValidityCheck>,
}

impl ParkValidity {
    /// `None` when there is no check: a park that declares nothing has no validity.
    pub fn of(checks: Vec<ValidityCheck>) -> Option<ParkValidity> {
        let status = if checks.is_empty() {
            return None;
        } else if checks
            .iter()
            .any(|check| check.status() == ValidityStatus::Invalidated)
        {
            ValidityStatus::Invalidated
        } else if checks
            .iter()
            .any(|check| check.status() == ValidityStatus::Unknown)
        {
            ValidityStatus::Unknown
        } else {
            ValidityStatus::Valid
        };
        Some(ParkValidity { status, checks })
    }

    /// The checks with `status`, in declaration order.
    pub fn checks_with(&self, status: ValidityStatus) -> impl Iterator<Item = &ValidityCheck> {
        self.checks
            .iter()
            .filter(move |check| check.status() == status)
    }

    /// `ValidityCheck::describe` of every check with `status`, joined by `; `.
    pub fn describe_with(&self, status: ValidityStatus) -> String {
        self.checks_with(status)
            .map(ValidityCheck::describe)
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The checks that are not valid, in declaration order.
    pub fn failing(&self) -> impl Iterator<Item = &ValidityCheck> {
        self.checks
            .iter()
            .filter(|check| check.status() != ValidityStatus::Valid)
    }
}

#[cfg(test)]
impl ParkValidity {
    /// One pin check with `status`, for tests of readers that only branch on the roll-up.
    pub(crate) fn fixture(status: ValidityStatus) -> ParkValidity {
        let (reason, observed_commit) = match status {
            ValidityStatus::Valid => (None, None),
            ValidityStatus::Invalidated => {
                (Some(PinInvalidReason::RefMoved), Some("9aa1c2d3".repeat(5)))
            }
            ValidityStatus::Unknown => (Some(PinInvalidReason::OtherHost), None),
        };
        ParkValidity::of(vec![ValidityCheck::Pin {
            status,
            project: None,
            ref_name: "main".into(),
            commit: "5b5be749".repeat(5),
            paths: Vec::new(),
            observed_commit,
            reason,
            changed_paths: Vec::new(),
            changed_paths_truncated: false,
        }])
        .expect("a fixture declares one check")
    }
}

/// Where Git answered for a checkout directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepoRoot {
    Verified,
    Unreachable,
    CheckFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RefLookup {
    Resolved(String),
    Missing,
    CheckFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ancestry {
    Ancestor,
    Diverged,
    CommitMissing,
    CheckFailed,
}

/// A registered project as pins need it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Located {
    Unregistered,
    Failed,
    Found {
        kind: Kind,
        root: PathBuf,
        checkout: PathBuf,
    },
}

/// What a finished Git process said.
struct GitRun {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl GitRun {
    fn succeeded(&self) -> bool {
        self.code == Some(0)
    }

    /// The quiet "no" of `rev-parse --verify --quiet` and `merge-base --is-ancestor`.
    fn said_no(&self) -> bool {
        self.code == Some(1) && self.stdout.is_empty() && self.stderr.is_empty()
    }

    fn commit(&self) -> Option<String> {
        let text = std::str::from_utf8(&self.stdout)
            .ok()?
            .trim_end_matches('\n');
        (text.len() == 40 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| text.to_string())
    }
}

/// One check's verdict before it is written into a `ValidityCheck`.
struct Verdict {
    status: ValidityStatus,
    reason: Option<PinInvalidReason>,
    observed: Option<String>,
    changed_paths: Vec<String>,
    truncated: bool,
}

impl Verdict {
    fn valid(observed: Option<String>) -> Verdict {
        Verdict {
            status: ValidityStatus::Valid,
            reason: None,
            observed,
            changed_paths: Vec::new(),
            truncated: false,
        }
    }

    fn invalidated(reason: PinInvalidReason, observed: Option<String>) -> Verdict {
        Verdict {
            status: ValidityStatus::Invalidated,
            reason: Some(reason),
            observed,
            changed_paths: Vec::new(),
            truncated: false,
        }
    }

    fn unknown(reason: PinInvalidReason, observed: Option<String>) -> Verdict {
        Verdict {
            status: ValidityStatus::Unknown,
            ..Verdict::invalidated(reason, observed)
        }
    }

    /// Valid when the NUL-separated `listed` names no path, else invalidated for `reason`.
    fn of_changes(listed: &[u8], reason: PinInvalidReason, observed: Option<String>) -> Verdict {
        let changed: BTreeSet<String> = listed
            .split(|byte| *byte == 0)
            .filter(|path| !path.is_empty())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .collect();
        if changed.is_empty() {
            return Verdict::valid(observed);
        }
        let truncated = changed.len() > CHANGED_PATHS_CAP;
        Verdict {
            changed_paths: changed.into_iter().take(CHANGED_PATHS_CAP).collect(),
            truncated,
            ..Verdict::invalidated(reason, observed)
        }
    }

    fn on(self, pin: &RefPin) -> ValidityCheck {
        ValidityCheck::Pin {
            status: self.status,
            project: pin.project.clone(),
            ref_name: pin.ref_name.clone(),
            commit: pin.commit.clone(),
            paths: pin.paths.clone(),
            observed_commit: self.observed,
            reason: self.reason,
            changed_paths: self.changed_paths,
            changed_paths_truncated: self.truncated,
        }
    }
}

/// What one read invocation has already asked Git, so a hundred pins on one checkout and
/// ref cost the same two calls as one: the checkout root once per directory, the ref tip
/// once per `(directory, ref)`, ancestry once per `(directory, pinned, observed)`.
#[derive(Default)]
pub struct PinCache {
    repos: HashMap<PathBuf, RepoRoot>,
    refs: HashMap<(PathBuf, String), RefLookup>,
    ancestry: HashMap<(PathBuf, String, String), Ancestry>,
    projects: HashMap<String, Located>,
    #[cfg(test)]
    git_calls: usize,
}

impl PinCache {
    pub fn new() -> PinCache {
        PinCache::default()
    }

    /// The validity of `park`'s pins on `current_host`; `None` when it declares none.
    /// `task_id` is `None` for a store key that is not a task id, whose checkout cannot be
    /// found: its pins are unknown without asking Git.
    pub fn evaluate_park(
        &mut self,
        task_id: Option<&TaskId>,
        park: &Park,
        registry: &Registry,
        current_host: &str,
    ) -> Option<ParkValidity> {
        let checks = park
            .pins
            .iter()
            .map(|pin| {
                self.check_pin(
                    task_id,
                    pin,
                    &park.host,
                    Path::new(&park.worktree),
                    registry,
                    current_host,
                )
            })
            .collect();
        ParkValidity::of(checks)
    }

    /// A pin written in a quiet job's declaration, read on this host in the checkout that
    /// holds `cwd`. A directory outside any checkout, or absent here, is unknown. `HEAD`
    /// names what the job runs from, so there uncommitted edits count too.
    pub fn check_declared_pin(
        &mut self,
        task_id: &TaskId,
        spec: &str,
        cwd: &Path,
        registry: &Registry,
        current_host: &str,
    ) -> ValidityCheck {
        let mut pin = parse_declared_pin(spec).expect("a parsed declaration holds valid pins");
        pin.project = pin
            .project
            .map(|prefix| registry.canonical_prefix(&prefix).to_string());
        let checkout = self.enclosing_checkout(cwd);
        let dir = checkout.as_deref().unwrap_or(cwd);
        let mut verdict = self.evaluate_pin(
            Some(task_id),
            &pin,
            current_host,
            dir,
            registry,
            current_host,
        );
        if verdict.status == ValidityStatus::Valid {
            verdict = match self.repo_dir(task_id, &pin, dir, registry) {
                Ok(dir) => self.declared_edges(&dir, &pin, verdict.observed),
                Err(reason) => Verdict::unknown(reason, verdict.observed),
            };
        }
        verdict.on(&pin)
    }

    /// What a pin that holds by its commit cannot see.
    fn declared_edges(&mut self, dir: &Path, pin: &RefPin, observed: Option<String>) -> Verdict {
        match self.watches_submodule(dir, pin) {
            Some(false) if pin.ref_name == "HEAD" => self.worktree_changed(dir, pin, observed),
            Some(false) => Verdict::valid(observed),
            Some(true) => Verdict::unknown(PinInvalidReason::PathInSubmodule, observed),
            None => Verdict::unknown(PinInvalidReason::CheckFailed, observed),
        }
    }

    /// Whether a watched path is below a submodule; `None` when Git could not say.
    fn watches_submodule(&mut self, dir: &Path, pin: &RefPin) -> Option<bool> {
        let above: BTreeSet<&str> = pin
            .paths
            .iter()
            .flat_map(|path| path.match_indices('/').map(|(at, _)| &path[..at]))
            .collect();
        if above.is_empty() {
            return Some(false);
        }
        let mut args = vec!["ls-tree", "-z", &pin.commit, "--"];
        args.extend(&above);
        let run = self.git(dir, &args).filter(GitRun::succeeded)?;
        // Asked for `a` and `a/b`, Git lists all of `a`: `<mode> <type> <id>\t<path>` each.
        let mut entries = run.stdout.split(|byte| *byte == 0);
        Some(entries.any(|entry| {
            let entry = String::from_utf8_lossy(entry);
            let listed = entry.split_once('\t').map(|(_, path)| path);
            entry.starts_with("160000 ") && listed.is_some_and(|path| above.contains(path))
        }))
    }

    /// The watched tracked paths, or all of them, edited since `HEAD`, staged or not.
    fn worktree_changed(&mut self, dir: &Path, pin: &RefPin, observed: Option<String>) -> Verdict {
        // `git diff` would refresh the index, which another session may be writing, and a
        // configured file watcher would outlive the check.
        let mut args = vec![
            "-c",
            "core.fsmonitor=false",
            "--literal-pathspecs",
            "status",
            "--porcelain",
            "-z",
            "--no-renames",
            "--untracked-files=no",
            "--ignore-submodules=untracked",
            "--",
        ];
        args.extend(pin.paths.iter().map(String::as_str));
        match self.git(dir, &args) {
            Some(run) if run.succeeded() => {
                // Each entry is two status letters, a space and the path.
                let listed: Vec<&[u8]> = run
                    .stdout
                    .split(|byte| *byte == 0)
                    .filter_map(|entry| entry.get(3..))
                    .collect();
                let listed = listed.join(&0);
                Verdict::of_changes(&listed, PinInvalidReason::WorktreeChanged, observed)
            }
            _ => Verdict::unknown(PinInvalidReason::CheckFailed, observed),
        }
    }

    fn enclosing_checkout(&mut self, cwd: &Path) -> Option<PathBuf> {
        if !cwd.is_dir() {
            return None;
        }
        let run = self.git(cwd, &["rev-parse", "--show-toplevel"])?;
        let text = String::from_utf8(run.stdout.clone()).ok()?;
        run.succeeded()
            .then(|| PathBuf::from(text.trim_end_matches('\n')))
    }

    fn check_pin(
        &mut self,
        task_id: Option<&TaskId>,
        pin: &RefPin,
        parked_on: &str,
        worktree: &Path,
        registry: &Registry,
        current_host: &str,
    ) -> ValidityCheck {
        self.evaluate_pin(task_id, pin, parked_on, worktree, registry, current_host)
            .on(pin)
    }

    fn evaluate_pin(
        &mut self,
        task_id: Option<&TaskId>,
        pin: &RefPin,
        parked_on: &str,
        worktree: &Path,
        registry: &Registry,
        current_host: &str,
    ) -> Verdict {
        if parked_on != current_host {
            return Verdict::unknown(PinInvalidReason::OtherHost, None);
        }
        let Some(task_id) = task_id else {
            return Verdict::unknown(PinInvalidReason::RepoUnreachable, None);
        };
        let dir = match self.repo_dir(task_id, pin, worktree, registry) {
            Ok(dir) => dir,
            Err(reason) => return Verdict::unknown(reason, None),
        };
        match self.repo_root(&dir) {
            RepoRoot::Verified => {}
            RepoRoot::Unreachable => {
                return Verdict::unknown(PinInvalidReason::RepoUnreachable, None);
            }
            RepoRoot::CheckFailed => {
                return Verdict::unknown(PinInvalidReason::CheckFailed, None);
            }
        }
        let observed = match self.ref_tip(&dir, &pin.ref_name) {
            RefLookup::Resolved(commit) => commit,
            RefLookup::Missing => {
                return Verdict::invalidated(PinInvalidReason::RefMissing, None);
            }
            RefLookup::CheckFailed => {
                return Verdict::unknown(PinInvalidReason::CheckFailed, None);
            }
        };
        if observed == pin.commit {
            return Verdict::valid(None);
        }
        if pin.paths.is_empty() {
            return Verdict::invalidated(PinInvalidReason::RefMoved, Some(observed));
        }
        match self.is_ancestor(&dir, &pin.commit, &observed) {
            Ancestry::Ancestor => self.paths_changed(&dir, pin, observed),
            Ancestry::Diverged => {
                Verdict::invalidated(PinInvalidReason::HistoryDiverged, Some(observed))
            }
            Ancestry::CommitMissing => {
                Verdict::invalidated(PinInvalidReason::CommitMissing, Some(observed))
            }
            Ancestry::CheckFailed => {
                Verdict::unknown(PinInvalidReason::CheckFailed, Some(observed))
            }
        }
    }

    /// The checkout a pin watches: the named project's, or the parked task's own, which for
    /// a linked project parked from its records overlay is the linked code checkout.
    fn repo_dir(
        &mut self,
        task_id: &TaskId,
        pin: &RefPin,
        worktree: &Path,
        registry: &Registry,
    ) -> std::result::Result<PathBuf, PinInvalidReason> {
        match &pin.project {
            Some(prefix) => match self.locate(registry, registry.canonical_prefix(prefix)) {
                Located::Found { checkout, .. } => Ok(checkout),
                Located::Unregistered => Err(PinInvalidReason::RepoUnreachable),
                Located::Failed => Err(PinInvalidReason::CheckFailed),
            },
            None => {
                let prefix = registry.canonical_id(task_id).prefix;
                match self.locate(registry, &prefix) {
                    Located::Found {
                        kind: Kind::Linked,
                        root,
                        checkout,
                    } if root == worktree => Ok(checkout),
                    Located::Failed => Err(PinInvalidReason::CheckFailed),
                    _ => Ok(worktree.to_path_buf()),
                }
            }
        }
    }

    fn locate(&mut self, registry: &Registry, prefix: &str) -> Located {
        if let Some(located) = self.projects.get(prefix) {
            return located.clone();
        }
        let located = if registry.project_root(prefix).is_none() {
            Located::Unregistered
        } else {
            match crate::scope::open_registered(registry, prefix, crate::scope::Origin::Prefix) {
                Ok(project) => Located::Found {
                    kind: project.kind,
                    root: project.root,
                    checkout: project.checkout,
                },
                Err(_) => Located::Failed,
            }
        };
        self.projects.insert(prefix.to_string(), located.clone());
        located
    }

    fn git(&mut self, dir: &Path, args: &[&str]) -> Option<GitRun> {
        #[cfg(test)]
        {
            self.git_calls += 1;
        }
        let output = crate::git::at(dir).args(args).output().ok()?;
        Some(GitRun {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    /// Whether `dir` is itself a Git checkout root, never an enclosing repository: a
    /// removed worktree recreated as a plain directory inside another repository is not.
    fn repo_root(&mut self, dir: &Path) -> RepoRoot {
        if let Some(root) = self.repos.get(dir) {
            return *root;
        }
        let root = self.check_root(dir);
        self.repos.insert(dir.to_path_buf(), root);
        root
    }

    fn check_root(&mut self, dir: &Path) -> RepoRoot {
        let Ok(wanted) = dir.canonicalize() else {
            return RepoRoot::Unreachable;
        };
        let Some(run) = self.git(dir, &["rev-parse", "--show-toplevel"]) else {
            return RepoRoot::CheckFailed;
        };
        if !run.succeeded() {
            return RepoRoot::Unreachable;
        }
        let Ok(top) = std::str::from_utf8(&run.stdout) else {
            return RepoRoot::CheckFailed;
        };
        match Path::new(top.trim_end_matches('\n')).canonicalize() {
            Ok(top) if top == wanted => RepoRoot::Verified,
            _ => RepoRoot::Unreachable,
        }
    }

    fn ref_tip(&mut self, dir: &Path, name: &str) -> RefLookup {
        let key = (dir.to_path_buf(), name.to_string());
        if let Some(lookup) = self.refs.get(&key) {
            return lookup.clone();
        }
        let lookup = self.lookup_ref(dir, name);
        self.refs.insert(key, lookup.clone());
        lookup
    }

    fn lookup_ref(&mut self, dir: &Path, name: &str) -> RefLookup {
        let peeled = format!("{name}^{{commit}}");
        let Some(run) = self.git(dir, &["rev-parse", "--verify", "--quiet", &peeled]) else {
            return RefLookup::CheckFailed;
        };
        if run.succeeded() {
            return run
                .commit()
                .map_or(RefLookup::CheckFailed, RefLookup::Resolved);
        }
        if !run.said_no() {
            return RefLookup::CheckFailed;
        }
        // The ref does not peel to a commit: absent, or present but dangling.
        match self.git(dir, &["rev-parse", "--verify", "--quiet", name]) {
            Some(raw) if raw.said_no() => RefLookup::Missing,
            _ => RefLookup::CheckFailed,
        }
    }

    fn is_ancestor(&mut self, dir: &Path, pinned: &str, observed: &str) -> Ancestry {
        let key = (dir.to_path_buf(), pinned.to_string(), observed.to_string());
        if let Some(answer) = self.ancestry.get(&key) {
            return *answer;
        }
        let answer = self.ask_ancestry(dir, pinned, observed);
        self.ancestry.insert(key, answer);
        answer
    }

    fn ask_ancestry(&mut self, dir: &Path, pinned: &str, observed: &str) -> Ancestry {
        let Some(run) = self.git(dir, &["merge-base", "--is-ancestor", pinned, observed]) else {
            return Ancestry::CheckFailed;
        };
        if run.succeeded() {
            return Ancestry::Ancestor;
        }
        if run.said_no() {
            return Ancestry::Diverged;
        }
        let exists = format!("{pinned}^{{commit}}");
        match self.git(dir, &["rev-parse", "--verify", "--quiet", &exists]) {
            Some(check) if check.said_no() => Ancestry::CommitMissing,
            _ => Ancestry::CheckFailed,
        }
    }

    /// The watched paths touched between the pinned commit and the observed tip. One
    /// history walk: `--full-history` keeps merged side branches (a touch and revert there
    /// still counts) and `--diff-merges=first-parent` compares each merge with the line it
    /// merged into, so an evil merge or an overwrite taken from an older parent shows up
    /// while a clean merge of unrelated work does not. Pathspecs are literal.
    fn paths_changed(&mut self, dir: &Path, pin: &RefPin, observed: String) -> Verdict {
        let range = format!("{}..{observed}", pin.commit);
        let mut args = vec![
            "--literal-pathspecs",
            "log",
            "-z",
            "--full-history",
            "--format=",
            "--name-only",
            "--diff-merges=first-parent",
            "--no-renames",
            &range,
            "--",
        ];
        args.extend(pin.paths.iter().map(String::as_str));
        let Some(run) = self.git(dir, &args) else {
            return Verdict::unknown(PinInvalidReason::CheckFailed, Some(observed));
        };
        if !run.succeeded() {
            return Verdict::unknown(PinInvalidReason::CheckFailed, Some(observed));
        }
        Verdict::of_changes(&run.stdout, PinInvalidReason::PathsChanged, Some(observed))
    }
}

/// Only the commit field carries metadata. A watched path may contain "+hold=".
fn split_hold(field: &str) -> Option<(&str, Option<&str>)> {
    match field.split_once("+hold=") {
        None => Some((field, None)),
        Some((sha, id)) => TaskId::parse(id).ok().map(|_| (sha, Some(id))),
    }
}

/// A `--pin` value: `[project:]<ref>@<commit>[:<path>[,<path>...]]`. The commit may still be
/// short; `validate_pins_for_park` expands it. A named project must be registered, and is
/// stored under its current prefix.
fn parse_pin(spec: &str, registry: &Registry) -> Result<RefPin> {
    let refuse = |detail: &str| Error::Validation(format!("--pin {spec:?}: {detail}"));
    let mut pin = parse_pin_shape(spec).map_err(|detail| refuse(&detail))?;
    if let Some(prefix) = &pin.project {
        let canonical = registry.canonical_prefix(prefix);
        if registry.project_root(canonical).is_none() {
            return Err(refuse(&format!("project {prefix:?} is not registered")));
        }
        pin.project = Some(canonical.to_string());
    }
    Ok(pin)
}

/// A pin in a declaration file: the `--pin` grammar with a full commit and no hold, since
/// the file is frozen by its digest and cannot be completed or released later. The project
/// is not looked up; an unregistered one reads as unknown on the host that checks it.
pub fn parse_declared_pin(spec: &str) -> std::result::Result<RefPin, String> {
    let pin = parse_pin_shape(spec)?;
    if pin.commit.len() != 40 {
        return Err(format!("{spec:?}: the commit must be the full 40 digits"));
    }
    if pin.hold.is_some() {
        return Err(format!("{spec:?}: +hold belongs on the park's own --pin"));
    }
    Ok(pin)
}

/// The grammar alone, with the project prefix as written.
fn parse_pin_shape(spec: &str) -> std::result::Result<RefPin, String> {
    let refuse = |detail: &str| detail.to_string();
    let (left, right) = match spec.split_once('@') {
        Some((left, right)) if !right.contains('@') => (left, right),
        _ => {
            return Err(refuse(
                "expected [project:]<ref>@<commit>[:<path>,...] with exactly one '@'",
            ));
        }
    };
    let (project, ref_name) = match left.split_once(':') {
        Some((project, ref_name)) => (Some(project), ref_name),
        None => (None, left),
    };
    let project = match project {
        None => None,
        Some("") => return Err(refuse("the project before ':' is empty")),
        Some(prefix) => Some(prefix.to_string()),
    };
    if ref_name.is_empty()
        || ref_name.starts_with('-')
        || ref_name.contains("..")
        || ref_name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(refuse(
            "the ref is empty, starts with '-', contains '..', or holds whitespace or control characters",
        ));
    }
    let (commit, paths) = match right.split_once(':') {
        Some((commit, paths)) => (commit, Some(paths)),
        None => (right, None),
    };
    let (commit, hold) = split_hold(commit)
        .ok_or_else(|| refuse("use one +hold=<full-task-id> immediately after the commit"))?;
    if hold.is_some() && paths.is_some() {
        return Err(refuse("remove +hold from a watched-path pin"));
    }
    if !(7..=40).contains(&commit.len())
        || !commit
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(refuse("the commit is 7 to 40 lowercase hex digits"));
    }
    let paths = match paths {
        None => Vec::new(),
        Some(paths) => paths
            .split(',')
            .map(|path| {
                if !is_watched_path(path) {
                    return Err(refuse(&format!(
                        "watched path {path:?} must be relative, with no '.', '..' or empty segment, no ':', and not start with '-'"
                    )));
                }
                Ok(path.to_string())
            })
            .collect::<std::result::Result<BTreeSet<_>, String>>()?
            .into_iter()
            .collect(),
    };
    Ok(RefPin {
        hold: hold.map(str::to_owned),
        project,
        ref_name: ref_name.to_string(),
        commit: commit.to_string(),
        paths,
    })
}

fn is_watched_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('-')
        && !path.contains(':')
        && path
            .split('/')
            .all(|segment| !matches!(segment, "" | "." | ".."))
}

/// The SHA-256 of a regular file, read through symlinks.
pub fn file_sha256(path: &Path) -> std::result::Result<String, InputInvalidReason> {
    let unreadable = |error: std::io::Error| match error.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => {
            InputInvalidReason::Missing
        }
        _ => InputInvalidReason::Unreadable,
    };
    // Judged before it is opened, so a FIFO cannot hold the command.
    if !std::fs::metadata(path).map_err(unreadable)?.is_file() {
        return Err(InputInvalidReason::NotAFile);
    }
    let mut file = std::fs::File::open(path).map_err(unreadable)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(unreadable)?;
    Ok(format!("{:x}", hasher.finalize()))
}

/// A declared file against its digest, with a relative path read from `cwd`. A file that is
/// gone invalidates the check only where `cwd` itself is present: elsewhere it is unknown.
pub fn check_file(cwd: &Path, path: &str, sha256: &str) -> ValidityCheck {
    let observed = if cwd.is_dir() {
        file_sha256(&cwd.join(path))
    } else {
        Err(InputInvalidReason::CwdUnreachable)
    };
    let (status, observed_sha256, reason) = match observed {
        Ok(observed) if observed == sha256 => (ValidityStatus::Valid, None, None),
        Ok(observed) => (
            ValidityStatus::Invalidated,
            Some(observed),
            Some(InputInvalidReason::DigestChanged),
        ),
        Err(reason) => (
            match reason {
                InputInvalidReason::Unreadable | InputInvalidReason::CwdUnreachable => {
                    ValidityStatus::Unknown
                }
                _ => ValidityStatus::Invalidated,
            },
            None,
            Some(reason),
        ),
    };
    ValidityCheck::Input {
        status,
        path: path.to_string(),
        sha256: sha256.to_string(),
        observed_sha256,
        reason,
    }
}

/// Every `--pin` of one park, parsed; two pins on one `(project, ref)` are refused, since
/// their watched paths belong on a single pin.
fn parse_pins(specs: &[String], registry: &Registry) -> Result<Vec<RefPin>> {
    let mut seen = BTreeSet::new();
    specs
        .iter()
        .map(|spec| {
            let pin = parse_pin(spec, registry)?;
            if !seen.insert((pin.project.clone(), pin.ref_name.clone())) {
                let name = match &pin.project {
                    Some(project) => format!("{project}:{}", pin.ref_name),
                    None => pin.ref_name.clone(),
                };
                return Err(Error::Validation(format!(
                    "--pin {name} is given twice; list its watched paths on one --pin"
                )));
            }
            Ok(pin)
        })
        .collect()
}

/// The pins a new park may declare: each `--pin` parsed, its commit expanded to the full
/// SHA, and its checkout, commit and ref all confirmed in Git. A pin that is already
/// invalidated or unverifiable is refused, so a stale or unreadable grant is never queued.
/// `local_checkout` is where a pin without a project looks: the code working tree the
/// command ran in, else the project's checkout (spec §6.1). The refusal is written before
/// anything else of the park is.
pub fn validate_pins_for_park(
    specs: &[String],
    registry: &Registry,
    task_id: &TaskId,
    local_checkout: &Path,
    host: &str,
    reason: Option<Reason>,
) -> Result<Vec<RefPin>> {
    let mut cache = PinCache::new();
    let mut seen = BTreeSet::new();
    let mut pins = Vec::new();
    for (pin, spec) in parse_pins(specs, registry)?.into_iter().zip(specs) {
        let pin = cache.verify_new_pin(task_id, pin, spec, local_checkout, registry, host)?;
        let refuse = |why: &str| Error::Validation(format!("--pin {spec:?}: {why}"));
        if reason == Some(Reason::Quiet) {
            let prefix = pin.project.as_ref().unwrap_or(&task_id.prefix);
            let dir = cache
                .repo_dir(task_id, &pin, local_checkout, registry)
                .map_err(|_| refuse("restore access to the pinned checkout"))?;
            let target = cache.quiet_target(&dir, &pin).map_err(refuse)?;
            if !seen.insert((prefix.clone(), target.clone())) {
                return Err(refuse("duplicate target, combine its paths in one pin"));
            }
            if target == "refs/heads/main" && pin.paths.is_empty() {
                let id = pin.hold.as_deref().ok_or_else(|| {
                    refuse("exact quiet main requires +hold=<full-task-id> or use watched paths")
                })?;
                cache
                    .check_hold(registry, prefix, task_id, id)
                    .map_err(refuse)?;
            } else if pin.hold.is_some() {
                return Err(refuse("remove +hold outside an exact quiet main pin"));
            }
        } else if pin.hold.is_some() {
            return Err(refuse("remove +hold outside a quiet park"));
        }
        pins.push(pin);
    }
    Ok(pins)
}

impl PinCache {
    /// Resolve the ref itself, never infer branch identity from a shared commit.
    fn quiet_target(
        &mut self,
        dir: &Path,
        pin: &RefPin,
    ) -> std::result::Result<String, &'static str> {
        let name = &pin.ref_name;
        let correction = "name a direct, unambiguous ref such as refs/heads/main";
        let run = self
            .git(
                dir,
                &[
                    "-c",
                    "core.warnAmbiguousRefs=true",
                    "rev-parse",
                    "--verify",
                    "--symbolic-full-name",
                    name,
                ],
            )
            .ok_or(correction)?;
        let target = std::str::from_utf8(&run.stdout)
            .map_err(|_| correction)?
            .trim_end();
        if !pin.paths.is_empty() {
            // Existing path pins also admit revision expressions.
            return Ok(if target.is_empty() {
                name.clone()
            } else {
                target.to_owned()
            });
        }
        let direct = target == name
            || ["refs/", "refs/heads/", "refs/tags/", "refs/remotes/"]
                .iter()
                .any(|prefix| target.strip_prefix(prefix) == Some(name.as_str()));
        if !run.succeeded()
            || !run.stderr.is_empty()
            || !target.starts_with("refs/")
            || !direct
            || name == "HEAD"
            || (name == "main" && target != "refs/heads/main")
        {
            return Err(correction);
        }
        Ok(target.to_owned())
    }

    fn check_hold(
        &mut self,
        registry: &Registry,
        prefix: &str,
        run: &TaskId,
        raw: &str,
    ) -> std::result::Result<(), &'static str> {
        let id = TaskId::parse(raw).map_err(|_| "supply a full hold ID")?;
        if id.prefix != prefix || &id == run || registry.canonical_id(&id) != id {
            return Err("use a distinct hold in the pinned project");
        }
        if !matches!(
            self.locate(registry, prefix),
            Located::Found {
                kind: Kind::Detached,
                ..
            }
        ) {
            return Err("exact quiet main needs a registered project with detached records");
        }
        let task = crate::resolve::resolve_registered_canonical(registry, &id)
            .map_err(|_| "restore readable records for the named hold")?
            .ok_or("create the named hold in the pinned project")?;
        if task.id != id
            || task.status != crate::model::Status::Blocked
            || !task.tags.iter().any(|tag| tag == "merge-hold")
            || !task.related.contains(run)
        {
            return Err("use a blocked merge-hold task related to this run");
        }
        Ok(())
    }

    fn verify_new_pin(
        &mut self,
        task_id: &TaskId,
        mut pin: RefPin,
        spec: &str,
        local_checkout: &Path,
        registry: &Registry,
        host: &str,
    ) -> Result<RefPin> {
        let refuse = |detail: String| Error::Validation(format!("--pin {spec:?}: {detail}"));
        let dir = self
            .repo_dir(task_id, &pin, local_checkout, registry)
            .map_err(|reason| {
                refuse(format!("its checkout cannot be used ({})", reason.as_str()))
            })?;
        match self.repo_root(&dir) {
            RepoRoot::Verified => {}
            RepoRoot::Unreachable => {
                return Err(refuse(format!(
                    "{} is not a Git checkout root",
                    dir.display()
                )));
            }
            RepoRoot::CheckFailed => {
                return Err(refuse(format!("Git could not check {}", dir.display())));
            }
        }
        let wanted = format!("{}^{{commit}}", pin.commit);
        pin.commit = match self.git(&dir, &["rev-parse", "--verify", "--quiet", &wanted]) {
            Some(run) if run.succeeded() => run.commit(),
            _ => None,
        }
        .ok_or_else(|| {
            refuse(format!(
                "commit {} is not a known, unambiguous commit of {}",
                pin.commit,
                dir.display()
            ))
        })?;
        match self.ref_tip(&dir, &pin.ref_name) {
            RefLookup::Resolved(_) => {}
            RefLookup::Missing => {
                return Err(refuse(format!(
                    "ref {} does not exist in {}",
                    pin.ref_name,
                    dir.display()
                )));
            }
            RefLookup::CheckFailed => {
                return Err(refuse(format!(
                    "Git could not resolve ref {} in {}",
                    pin.ref_name,
                    dir.display()
                )));
            }
        }
        let check = self.check_pin(Some(task_id), &pin, host, local_checkout, registry, host);
        if check.status() != ValidityStatus::Valid {
            return Err(refuse(format!(
                "it already does not hold: {}",
                check.describe()
            )));
        }
        Ok(pin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claims::WaitingOn;
    use std::process::Command;

    const HOST: &str = "h";

    /// Where the first `git` on `PATH` lives.
    fn real_git() -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("git"))
            .find(|candidate| candidate.is_file())
            .expect("git on PATH")
    }

    /// Runs the named test again in a child whose environment is built key by key, so the
    /// fixture's Git never sees the host's configuration or an inherited `GIT_*`. The
    /// child's `git` is a shim that fails any call whose arguments contain a line of the
    /// file `PIN_INJECT_FLAG` names, once that file exists (`inject`).
    fn isolated(name: &str) -> bool {
        if std::env::var_os("TASKS_PIN_FIXTURE_CHILD").is_some() {
            return false;
        }
        let home = tempfile::tempdir().unwrap();
        let shims = tempfile::tempdir().unwrap();
        let shim = shims.path().join("git");
        std::fs::write(
            &shim,
            "#!/bin/sh\n\
             if [ -f \"$PIN_INJECT_FLAG\" ]; then\n\
             while read -r needle; do\n\
             for arg in \"$@\"; do\n\
             case \"$arg\" in *\"$needle\"*) echo 'fatal: injected failure' >&2; exit 128;; esac\n\
             done\n\
             done < \"$PIN_INJECT_FLAG\"\n\
             fi\n\
             exec \"$PIN_REAL_GIT\" \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&shim, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let path = std::env::join_paths(
            std::iter::once(shims.path().to_path_buf())
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let out = Command::new(std::env::current_exe().unwrap())
            .env_clear()
            .env("PATH", path)
            .env("PIN_REAL_GIT", real_git())
            .env("PIN_INJECT_FLAG", shims.path().join("inject"))
            .env("HOME", home.path())
            .env("USER", "fixture")
            .env("XDG_CONFIG_HOME", home.path().join("config"))
            .env("XDG_STATE_HOME", home.path().join("state"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .env("TASKS_PIN_FIXTURE_CHILD", "1")
            .args(["--exact", name, "--nocapture"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        true
    }

    /// From now on, any Git call whose arguments contain one of `needles` fails with 128.
    fn inject(needles: &[&str]) {
        let flag = std::env::var_os("PIN_INJECT_FLAG").expect("run inside isolated()");
        std::fs::write(flag, format!("{}\n", needles.join("\n"))).unwrap();
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = crate::git::at(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    /// A repository on `main` with `src/a.rs`, `src/[a].rs` and `docs/x.md`.
    struct Repo {
        dir: tempfile::TempDir,
    }

    impl Repo {
        fn new() -> Repo {
            let dir = tempfile::tempdir().unwrap();
            git(dir.path(), &["init", "-qb", "main"]);
            assert_eq!(
                Path::new(&git(dir.path(), &["rev-parse", "--show-toplevel"])),
                dir.path().canonicalize().unwrap()
            );
            assert!(
                Path::new(&git(dir.path(), &["rev-parse", "--absolute-git-dir"]))
                    .starts_with(dir.path().canonicalize().unwrap())
            );
            let repo = Repo { dir };
            repo.write("src/a.rs", "v1");
            repo.write("src/[a].rs", "v1");
            repo.write("docs/x.md", "v1");
            repo.commit("seed");
            repo
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn commit(&self, message: &str) -> String {
            git(self.path(), &["add", "-A"]);
            git(self.path(), &["commit", "-qm", message, "--allow-empty"]);
            self.head()
        }

        fn head(&self) -> String {
            git(self.path(), &["rev-parse", "HEAD"])
        }

        fn branch(&self, name: &str, start: &str) {
            git(self.path(), &["checkout", "-qb", name, start]);
        }

        fn checkout(&self, name: &str) {
            git(self.path(), &["checkout", "-q", name]);
        }

        fn merge(&self, name: &str) {
            git(
                self.path(),
                &["merge", "-q", "--no-ff", "-m", "merge", name],
            );
        }

        fn pin(&self, commit: &str, paths: &[&str]) -> RefPin {
            RefPin {
                hold: None,
                project: None,
                ref_name: "main".into(),
                commit: commit.into(),
                paths: paths.iter().map(ToString::to_string).collect(),
            }
        }

        fn park(&self, pins: Vec<RefPin>) -> Park {
            Park {
                owner: "o".into(),
                session: "s".into(),
                host: HOST.into(),
                worktree: self.path().display().to_string(),
                at: "2026-12-06T00:00:00Z".into(),
                next_step: "go".into(),
                waiting_on: WaitingOn::Agent,
                reason: None,
                needs: None,
                conditions: None,
                pins,
                minutes: None,
                decision_id: None,
                awaited_decision: None,
                title: "T".into(),
            }
        }
    }

    fn id() -> TaskId {
        TaskId::parse("sci-000001").unwrap()
    }

    fn registry() -> Registry {
        Registry::default()
    }

    fn evaluate(cache: &mut PinCache, park: &Park) -> ParkValidity {
        cache
            .evaluate_park(Some(&id()), park, &registry(), HOST)
            .expect("a pinned park has validity")
    }

    /// The one pin check of a single-pin park.
    fn only(validity: &ParkValidity) -> (ValidityStatus, Option<PinInvalidReason>) {
        assert_eq!(validity.checks.len(), 1, "{validity:?}");
        let ValidityCheck::Pin { status, reason, .. } = &validity.checks[0] else {
            panic!("{validity:?}")
        };
        (*status, *reason)
    }

    fn changed(validity: &ParkValidity) -> Vec<String> {
        let ValidityCheck::Pin { changed_paths, .. } = &validity.checks[0] else {
            panic!("{validity:?}")
        };
        changed_paths.clone()
    }

    fn observed(validity: &ParkValidity) -> Option<String> {
        let ValidityCheck::Pin {
            observed_commit, ..
        } = &validity.checks[0]
        else {
            panic!("{validity:?}")
        };
        observed_commit.clone()
    }

    fn check_of(repo: &Repo, pin: RefPin) -> ParkValidity {
        evaluate(&mut PinCache::new(), &repo.park(vec![pin]))
    }

    #[test]
    fn exact_pin_valid_and_ref_moved() {
        if isolated("pin::tests::exact_pin_valid_and_ref_moved") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        let valid = check_of(&repo, repo.pin(&pinned, &[]));
        assert_eq!(only(&valid), (ValidityStatus::Valid, None));
        assert_eq!(valid.status, ValidityStatus::Valid);
        repo.write("src/a.rs", "v2");
        let moved_to = repo.commit("advance");
        let moved = check_of(&repo, repo.pin(&pinned, &[]));
        assert_eq!(
            only(&moved),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::RefMoved)
            )
        );
        assert_eq!(observed(&moved), Some(moved_to));
        assert_eq!(moved.status, ValidityStatus::Invalidated);
    }

    #[test]
    fn path_scoped_pin_unrelated_advance_and_clean_older_merge_stay_valid() {
        if isolated(
            "pin::tests::path_scoped_pin_unrelated_advance_and_clean_older_merge_stay_valid",
        ) {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        repo.branch("side", &pinned);
        repo.write("docs/side.md", "side");
        repo.commit("side work");
        repo.checkout("main");
        repo.write("docs/x.md", "v2");
        let tip = repo.commit("unrelated advance");
        let advanced = check_of(&repo, repo.pin(&pinned, &["src/a.rs"]));
        assert_eq!(only(&advanced), (ValidityStatus::Valid, None));
        assert_eq!(observed(&advanced), Some(tip));
        repo.merge("side");
        let merged = check_of(&repo, repo.pin(&pinned, &["src/a.rs"]));
        assert_eq!(only(&merged), (ValidityStatus::Valid, None));
    }

    #[test]
    fn path_scoped_pin_direct_edit_and_touch_revert_invalidate() {
        if isolated("pin::tests::path_scoped_pin_direct_edit_and_touch_revert_invalidate") {
            return;
        }
        let paths_changed = (
            ValidityStatus::Invalidated,
            Some(PinInvalidReason::PathsChanged),
        );
        // A direct edit.
        let repo = Repo::new();
        let pinned = repo.head();
        repo.write("src/a.rs", "v2");
        repo.commit("edit");
        let edit = check_of(&repo, repo.pin(&pinned, &["src/a.rs"]));
        assert_eq!(only(&edit), paths_changed);
        assert_eq!(changed(&edit), ["src/a.rs"]);

        // A touch and revert on the mainline.
        let repo = Repo::new();
        let pinned = repo.head();
        repo.write("src/a.rs", "v2");
        repo.commit("touch");
        repo.write("src/a.rs", "v1");
        repo.commit("revert");
        assert_eq!(
            only(&check_of(&repo, repo.pin(&pinned, &["src/a.rs"]))),
            paths_changed
        );

        // A touch and revert on a merged side branch.
        let repo = Repo::new();
        let pinned = repo.head();
        repo.branch("side", &pinned);
        repo.write("src/a.rs", "v2");
        repo.commit("side touch");
        repo.write("src/a.rs", "v1");
        repo.commit("side revert");
        repo.checkout("main");
        repo.write("docs/x.md", "v2");
        repo.commit("main work");
        repo.merge("side");
        assert_eq!(
            only(&check_of(&repo, repo.pin(&pinned, &["src/a.rs"]))),
            paths_changed
        );
    }

    #[test]
    fn two_merge_overwrite_and_restore_invalidates_pin() {
        if isolated("pin::tests::two_merge_overwrite_and_restore_invalidates_pin") {
            return;
        }
        let repo = Repo::new();
        // The pin holds src/a.rs at v1; the older side branch still has v0.
        repo.write("src/a.rs", "v0");
        let older = repo.commit("older");
        repo.write("src/a.rs", "v1");
        repo.commit("restore v1");
        let pinned = repo.head();
        repo.branch("take-old", &older);
        repo.write("docs/old.md", "old");
        repo.commit("older side work");
        repo.checkout("main");
        repo.branch("take-new", &pinned);
        repo.write("docs/new.md", "new");
        repo.commit("newer side work");
        repo.checkout("main");
        // Merge one: take the older branch's content for src/a.rs.
        git(
            repo.path(),
            &["merge", "-q", "--no-ff", "--no-commit", "take-old"],
        );
        git(repo.path(), &["checkout", &older, "--", "src/a.rs"]);
        git(repo.path(), &["commit", "-qm", "merge old, taking v0"]);
        // Merge two: take the newer content back, restoring v1.
        git(
            repo.path(),
            &["merge", "-q", "--no-ff", "--no-commit", "take-new"],
        );
        git(repo.path(), &["checkout", &pinned, "--", "src/a.rs"]);
        git(repo.path(), &["commit", "-qm", "merge new, restoring v1"]);
        assert_eq!(
            git(repo.path(), &["show", "HEAD:src/a.rs"]),
            "v1",
            "the file ends where the pin saw it"
        );
        let verdict = check_of(&repo, repo.pin(&pinned, &["src/a.rs"]));
        assert_eq!(
            only(&verdict),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::PathsChanged)
            )
        );
        assert_eq!(changed(&verdict), ["src/a.rs"]);
    }

    #[test]
    fn evil_merge_and_history_diverged_invalidate() {
        if isolated("pin::tests::evil_merge_and_history_diverged_invalidate") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        repo.branch("side", &pinned);
        repo.write("docs/side.md", "side");
        repo.commit("side work");
        repo.checkout("main");
        repo.write("docs/x.md", "v2");
        repo.commit("main work");
        git(
            repo.path(),
            &["merge", "-q", "--no-ff", "--no-commit", "side"],
        );
        repo.write("src/a.rs", "evil");
        git(repo.path(), &["add", "-A"]);
        git(repo.path(), &["commit", "-qm", "evil merge"]);
        let evil_tip = repo.head();
        let evil = check_of(&repo, repo.pin(&pinned, &["src/a.rs"]));
        assert_eq!(
            only(&evil),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::PathsChanged)
            )
        );

        git(repo.path(), &["reset", "-q", "--hard", &pinned]);
        repo.write("docs/other.md", "rewritten");
        repo.commit("rewritten history");
        let diverged = check_of(&repo, repo.pin(&evil_tip, &["src/a.rs"]));
        assert_eq!(
            only(&diverged),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::HistoryDiverged)
            )
        );
    }

    #[test]
    fn literal_pathspec_does_not_glob_expand() {
        if isolated("pin::tests::literal_pathspec_does_not_glob_expand") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        repo.write("src/a.rs", "v2");
        repo.commit("edit src/a.rs");
        let glob = check_of(&repo, repo.pin(&pinned, &["src/[a].rs"]));
        assert_eq!(
            only(&glob),
            (ValidityStatus::Valid, None),
            "src/[a].rs is a literal name, not a character class matching src/a.rs"
        );
        repo.write("src/[a].rs", "v2");
        repo.commit("edit src/[a].rs");
        let literal = check_of(&repo, repo.pin(&pinned, &["src/[a].rs"]));
        assert_eq!(
            only(&literal),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::PathsChanged)
            )
        );
        assert_eq!(changed(&literal), ["src/[a].rs"]);
    }

    #[test]
    fn corrupt_head_and_recreated_subdir_report_repo_unreachable() {
        if isolated("pin::tests::corrupt_head_and_recreated_subdir_report_repo_unreachable") {
            return;
        }
        let unreachable = (
            ValidityStatus::Unknown,
            Some(PinInvalidReason::RepoUnreachable),
        );
        let repo = Repo::new();
        let pinned = repo.head();
        std::fs::write(repo.path().join(".git/HEAD"), "garbage\n").unwrap();
        assert_eq!(
            only(&check_of(&repo, repo.pin(&pinned, &[]))),
            unreachable,
            "a corrupt HEAD fails at the checkout-root check"
        );

        // A removed worktree recreated as a plain directory inside an enclosing repository.
        let repo = Repo::new();
        let pinned = repo.head();
        let inner = repo.path().join("gone");
        std::fs::create_dir(&inner).unwrap();
        let mut park = repo.park(vec![repo.pin(&pinned, &[])]);
        park.worktree = inner.display().to_string();
        let verdict = evaluate(&mut PinCache::new(), &park);
        assert_eq!(only(&verdict), unreachable);

        // A directory that is gone altogether spawns nothing.
        park.worktree = repo.path().join("never").display().to_string();
        let mut cache = PinCache::new();
        let verdict = evaluate(&mut cache, &park);
        assert_eq!(only(&verdict), unreachable);
        assert_eq!(cache.git_calls, 0);
    }

    #[test]
    fn absent_ref_and_missing_commit_report_invalidated() {
        if isolated("pin::tests::absent_ref_and_missing_commit_report_invalidated") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        let mut gone = repo.pin(&pinned, &[]);
        gone.ref_name = "no-such-branch".into();
        assert_eq!(
            only(&check_of(&repo, gone)),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::RefMissing)
            )
        );

        repo.write("src/a.rs", "v2");
        repo.commit("advance");
        let absent = "0123456789abcdef0123456789abcdef01234567";
        let verdict = check_of(&repo, repo.pin(absent, &["src/a.rs"]));
        assert_eq!(
            only(&verdict),
            (
                ValidityStatus::Invalidated,
                Some(PinInvalidReason::CommitMissing)
            )
        );
        assert_eq!(observed(&verdict), Some(repo.head()));
    }

    #[test]
    fn dangling_ref_and_later_git_error_report_check_failed() {
        if isolated("pin::tests::dangling_ref_and_later_git_error_report_check_failed") {
            return;
        }
        let check_failed = (ValidityStatus::Unknown, Some(PinInvalidReason::CheckFailed));
        // A branch ref pointing at an object that is not in the database.
        let repo = Repo::new();
        let pinned = repo.head();
        let absent = "0123456789abcdef0123456789abcdef01234567";
        std::fs::write(
            repo.path().join(".git/refs/heads/dangling"),
            format!("{absent}\n"),
        )
        .unwrap();
        let mut dangling = repo.pin(&pinned, &[]);
        dangling.ref_name = "dangling".into();
        assert_eq!(
            only(&check_of(&repo, dangling)),
            check_failed,
            "a ref that exists but peels to nothing is not a missing ref"
        );

        // A later Git error in a verified checkout is unknown, never a verdict on the ref:
        // the ref lookup, the ancestry check and the history walk each fail with 128.
        repo.write("src/a.rs", "v2");
        repo.commit("advance");
        let watched = repo.pin(&pinned, &["src/a.rs"]);
        for (needle, observed_tip) in [
            ("^{commit}", None),
            ("merge-base", Some(repo.head())),
            ("log", Some(repo.head())),
        ] {
            inject(&[needle]);
            let verdict = check_of(&repo, watched.clone());
            assert_eq!(only(&verdict), check_failed, "{needle}: {verdict:?}");
            assert_eq!(observed(&verdict), observed_tip, "{needle}");
        }
    }

    #[test]
    fn other_host_linked_checkout_and_unparseable_key() {
        if isolated("pin::tests::other_host_linked_checkout_and_unparseable_key") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        let park = repo.park(vec![repo.pin(&pinned, &[])]);

        let mut cache = PinCache::new();
        let other = cache
            .evaluate_park(Some(&id()), &park, &registry(), "elsewhere")
            .unwrap();
        assert_eq!(
            only(&other),
            (ValidityStatus::Unknown, Some(PinInvalidReason::OtherHost))
        );
        assert_eq!(cache.git_calls, 0);

        let mut cache = PinCache::new();
        let unparseable = cache.evaluate_park(None, &park, &registry(), HOST).unwrap();
        assert_eq!(
            only(&unparseable),
            (
                ValidityStatus::Unknown,
                Some(PinInvalidReason::RepoUnreachable)
            )
        );
        assert_eq!(cache.git_calls, 0);

        // A linked project parked from its records overlay watches the linked checkout.
        let records = tempfile::tempdir().unwrap();
        crate::repo::Project::init(records.path(), "sci", Some(repo.path())).unwrap();
        let mut registry = Registry::default();
        registry.register("sci", records.path()).unwrap();
        let mut linked = repo.park(vec![repo.pin(&pinned, &[])]);
        linked.worktree = records.path().display().to_string();
        let mut cache = PinCache::new();
        let verdict = cache
            .evaluate_park(Some(&id()), &linked, &registry, HOST)
            .unwrap();
        assert_eq!(only(&verdict), (ValidityStatus::Valid, None));

        // A pin naming another registered project resolves through the registry too.
        let mut named = repo.pin(&pinned, &[]);
        named.project = Some("sci".into());
        let mut elsewhere = repo.park(vec![named]);
        elsewhere.worktree = "/nonexistent".into();
        let verdict = PinCache::new()
            .evaluate_park(Some(&id()), &elsewhere, &registry, HOST)
            .unwrap();
        assert_eq!(only(&verdict), (ValidityStatus::Valid, None));
        let mut unknown = repo.pin(&pinned, &[]);
        unknown.project = Some("nope".into());
        let verdict = PinCache::new()
            .evaluate_park(Some(&id()), &repo.park(vec![unknown]), &registry, HOST)
            .unwrap();
        assert_eq!(
            only(&verdict),
            (
                ValidityStatus::Unknown,
                Some(PinInvalidReason::RepoUnreachable)
            )
        );
    }

    #[test]
    fn subprocess_budget_zero_unpinned_and_two_cached_shared_pins() {
        if isolated("pin::tests::subprocess_budget_zero_unpinned_and_two_cached_shared_pins") {
            return;
        }
        let repo = Repo::new();
        let pinned = repo.head();
        let mut cache = PinCache::new();
        assert_eq!(
            cache.evaluate_park(Some(&id()), &repo.park(Vec::new()), &registry(), HOST),
            None
        );
        assert_eq!(cache.git_calls, 0, "an unpinned park never asks Git");

        let first = repo.park(vec![repo.pin(&pinned, &[])]);
        let second = repo.park(vec![repo.pin(&pinned, &[])]);
        let mut cache = PinCache::new();
        assert_eq!(only(&evaluate(&mut cache, &first)).0, ValidityStatus::Valid);
        assert_eq!(
            only(&evaluate(&mut cache, &second)).0,
            ValidityStatus::Valid
        );
        assert_eq!(
            cache.git_calls, 2,
            "one checkout-root check and one ref lookup serve both pins"
        );
    }

    fn registered(prefixes: &[&str]) -> Registry {
        let mut registry = Registry::default();
        for prefix in prefixes {
            registry
                .register(prefix, Path::new(&format!("/nowhere/{prefix}")))
                .unwrap();
        }
        registry
    }

    fn parsed(spec: &str, registry: &Registry) -> RefPin {
        parse_pin(spec, registry).unwrap()
    }

    fn refused_pin(spec: &str, registry: &Registry) -> String {
        match parse_pin(spec, registry) {
            Err(crate::error::Error::Validation(detail)) => detail,
            other => panic!("expected a validation error for {spec:?}, got {other:?}"),
        }
    }

    #[test]
    fn parse_pin_valid_and_invalid_forms() {
        let registry = registered(&["obs"]);
        let sha = "5b5be749";
        let full = "5b5be749".repeat(5);
        assert_eq!(
            parsed(&format!("main@{sha}"), &registry),
            RefPin {
                hold: None,
                project: None,
                ref_name: "main".into(),
                commit: sha.into(),
                paths: Vec::new(),
            }
        );
        assert_eq!(
            parsed(&format!("feat/x-1@{full}"), &registry).commit,
            full,
            "forty characters stay"
        );
        let scoped = parsed(
            &format!("obs:main@{sha}:src/b.rs,src/a.rs,src/b.rs"),
            &registry,
        );
        assert_eq!(scoped.project.as_deref(), Some("obs"));
        assert_eq!(
            scoped.paths,
            ["src/a.rs", "src/b.rs"],
            "sorted, deduplicated"
        );
        assert_eq!(
            parsed(&format!("main@{sha}:src/[a].rs"), &registry).paths,
            ["src/[a].rs"],
            "glob characters are kept literally"
        );
        // A retired prefix resolves to the project that took its place.
        let mut renamed = registered(&["obs"]);
        renamed.aliases.insert("old".into(), "obs".into());
        assert_eq!(
            parsed(&format!("old:main@{sha}"), &renamed)
                .project
                .as_deref(),
            Some("obs")
        );
        match parse_pin(&format!("nope:main@{sha}"), &registry) {
            Err(crate::error::Error::Validation(detail)) => {
                assert!(
                    detail.contains("nope") && detail.contains("not registered"),
                    "{detail}"
                )
            }
            other => panic!("expected an unregistered project error, got {other:?}"),
        }
        for bad in [
            "main".to_string(),
            format!("main@{sha}@{sha}"),
            format!("@{sha}"),
            format!(":main@{sha}"),
            format!("obs:@{sha}"),
            "main@".to_string(),
            format!("-main@{sha}"),
            format!("a..b@{sha}"),
            format!("a b@{sha}"),
            format!("a\tb@{sha}"),
            format!("main@{}", &sha[..6]),
            format!("main@{}1", full),
            "main@5B5BE749".to_string(),
            "main@5b5be74g".to_string(),
            format!("main@{sha}:"),
            format!("main@{sha}:src/a.rs,"),
            format!("main@{sha}:/etc/passwd"),
            format!("main@{sha}:../x"),
            format!("main@{sha}:src/../x"),
            format!("main@{sha}:./x"),
            format!("main@{sha}:src//x"),
            format!("main@{sha}:src/"),
            format!("main@{sha}:-x"),
            format!("main@{sha}:a:b"),
        ] {
            refused_pin(&bad, &registry);
        }
    }

    #[test]
    fn duplicate_project_and_ref_pairs_are_refused() {
        let registry = registered(&["obs"]);
        let specs = |list: &[&str]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        let sha = "5b5be749";
        let ok = parse_pins(
            &specs(&[
                &format!("main@{sha}"),
                &format!("dev@{sha}"),
                &format!("obs:main@{sha}"),
            ]),
            &registry,
        )
        .unwrap();
        assert_eq!(ok.len(), 3);
        for dup in [
            vec![format!("main@{sha}"), format!("main@{sha}:src/a.rs")],
            vec![format!("obs:main@{sha}"), format!("obs:main@{sha}")],
        ] {
            match parse_pins(&dup, &registry) {
                Err(crate::error::Error::Validation(detail)) => {
                    assert!(
                        detail.contains("main") && detail.contains("one --pin"),
                        "{detail}"
                    )
                }
                other => panic!("expected a duplicate refusal, got {other:?}"),
            }
        }
    }

    fn validated(repo: &Repo, specs: &[&str]) -> Result<Vec<RefPin>> {
        let specs: Vec<String> = specs.iter().map(ToString::to_string).collect();
        validate_pins_for_park(&specs, &registry(), &id(), repo.path(), HOST, None)
    }

    fn write_refusal(repo: &Repo, specs: &[&str]) -> String {
        match validated(repo, specs) {
            Err(Error::Validation(detail)) => detail,
            other => panic!("expected a refusal for {specs:?}, got {other:?}"),
        }
    }

    #[test]
    fn write_time_validation_expands_commits_and_refuses_unusable_pins() {
        if isolated("pin::tests::write_time_validation_expands_commits_and_refuses_unusable_pins") {
            return;
        }
        let repo = Repo::new();
        let first = repo.head();
        let pins = validated(&repo, &[&format!("main@{}", &first[..9])]).unwrap();
        assert_eq!(pins[0].commit, first, "a short commit becomes the full SHA");

        // A path-scoped pin survives an advance on other paths.
        repo.write("docs/x.md", "v2");
        let second = repo.commit("docs only");
        let scoped = validated(&repo, &[&format!("main@{first}:src/a.rs")]).unwrap();
        assert_eq!(scoped[0].commit, first);
        assert_eq!(scoped[0].paths, ["src/a.rs"]);
        let current = validated(&repo, &[&format!("main@{second}")]).unwrap();
        assert_eq!(current[0].commit, second);

        // The ref has left the pinned commit: refused, naming why.
        let moved = write_refusal(&repo, &[&format!("main@{first}")]);
        assert!(
            moved.contains("ref_moved") && moved.contains("does not hold"),
            "{moved}"
        );
        repo.write("src/a.rs", "v2");
        repo.commit("touch a");
        let touched = write_refusal(&repo, &[&format!("main@{first}:src/a.rs")]);
        assert!(
            touched.contains("paths_changed") && touched.contains("src/a.rs"),
            "{touched}"
        );

        let unknown = write_refusal(&repo, &[&format!("main@{}", "0".repeat(40))]);
        assert!(unknown.contains("not a known"), "{unknown}");
        let missing = write_refusal(&repo, &[&format!("nope@{second}")]);
        assert!(missing.contains("does not exist"), "{missing}");

        // A directory that is not itself a checkout root is refused, never its enclosing repo.
        let inside = repo.path().join("src");
        let specs = vec![format!("main@{second}")];
        match validate_pins_for_park(&specs, &registry(), &id(), &inside, HOST, None) {
            Err(Error::Validation(detail)) => {
                assert!(detail.contains("not a Git checkout root"), "{detail}")
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
        let gone = repo.path().join("gone");
        match validate_pins_for_park(&specs, &registry(), &id(), &gone, HOST, None) {
            Err(Error::Validation(_)) => {}
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(validated(&repo, &[]).unwrap().is_empty());
    }

    #[test]
    fn validity_rollup_precedence() {
        let check = |status| ValidityCheck::Pin {
            status,
            project: None,
            ref_name: "main".into(),
            commit: "a".repeat(40),
            paths: Vec::new(),
            observed_commit: None,
            reason: None,
            changed_paths: Vec::new(),
            changed_paths_truncated: false,
        };
        use ValidityStatus::{Invalidated, Unknown, Valid};
        let rolled = |statuses: &[ValidityStatus]| {
            ParkValidity::of(statuses.iter().map(|status| check(*status)).collect())
                .map(|validity| validity.status)
        };
        assert_eq!(rolled(&[]), None);
        assert_eq!(rolled(&[Valid, Valid]), Some(Valid));
        assert_eq!(rolled(&[Valid, Unknown]), Some(Unknown));
        assert_eq!(rolled(&[Unknown, Invalidated, Valid]), Some(Invalidated));
    }

    #[test]
    fn short_summary_round_trips_through_its_recognizer() {
        let pin = RefPin {
            hold: None,
            project: Some("obs".into()),
            ref_name: "main".into(),
            commit: "5b5be749".repeat(5),
            paths: vec!["src/a.rs".into(), "src/b.rs".into()],
        };
        assert_eq!(pin.short_summary(), "obs:main@5b5be749[src/a.rs,src/b.rs]");
        let bare = RefPin {
            hold: None,
            project: None,
            paths: Vec::new(),
            ..pin
        };
        assert_eq!(bare.short_summary(), "main@5b5be749");
        assert!(is_short_summary("obs:main@5b5be749[src/a.rs,src/b.rs]"));
        assert!(is_short_summary("main@5b5be749"));
        assert!(is_short_summary("main@5b5be749+hold=pc-123456"));
        assert!(!is_short_summary("main@5b5be749+hold=bad"));
        for wrong in [
            "main",
            "main@5b5be7",
            "@5b5be749",
            "main@5b5be749[]",
            "main@5b5be749[a",
        ] {
            assert!(!is_short_summary(wrong), "{wrong}");
        }
    }
}
