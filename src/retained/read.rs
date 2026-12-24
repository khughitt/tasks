//! Invocation-owned Git snapshots for retention validation; ordinary readers stay live.
use crate::{
    error::{Error, Result},
    model::Task,
    repo::Project,
};
use std::{
    collections::BTreeMap,
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Output},
    sync::{Arc, Mutex, MutexGuard},
};

mod batch;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ReadView {
    #[default]
    Pinned,
    Live,
}
#[derive(Clone, Default)]
pub(crate) struct Session(
    Arc<Mutex<SessionState>>,
    ReadView,
    Arc<Mutex<Views>>,
    Option<Arc<Mutex<batch::BatchPool>>>,
);
#[derive(Default)]
struct Views {
    aliases: BTreeMap<PathBuf, RepoKey>,
    repositories: BTreeMap<RepoKey, Arc<Snapshot>>,
}
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session")
    }
}
struct SessionState {
    lineages: BTreeMap<String, usize>,
    memo_entries: usize,
    max_entries: usize,
    max_bytes: usize,
    used_bytes: usize,
    reserve_history: bool,
    queries: BTreeMap<QueryKey, Output>,
    tasks: BTreeMap<TaskKey, Task>,
}
type RepoKey = (PathBuf, PathBuf, PathBuf);
type QueryKey = (RepoKey, Vec<String>);
type TaskKey = (RepoKey, String, String, u64);
impl Default for SessionState {
    fn default() -> Self {
        Self {
            lineages: BTreeMap::new(),
            memo_entries: 0,
            queries: BTreeMap::new(),
            tasks: BTreeMap::new(),
            max_entries: 2048,
            max_bytes: 32 * 1024 * 1024,
            used_bytes: 0,
            reserve_history: false,
        }
    }
}
impl SessionState {
    fn admit(&mut self, charge: usize, history_query: bool) -> Result<bool> {
        // Broad lineage checks read many one-off blobs before replaying retained proofs.
        let (max_entries, max_bytes) = if self.reserve_history && !history_query {
            (
                self.max_entries - self.max_entries / 4,
                self.max_bytes - self.max_bytes / 4,
            )
        } else {
            (self.max_entries, self.max_bytes)
        };
        if self.queries.len() + self.tasks.len() + self.lineages.len() + self.memo_entries
            >= max_entries
        {
            super::test_observer::event("cache_saturated", "entries_or_bytes")?;
            return Ok(false);
        }
        let Some(total) = self.used_bytes.checked_add(charge) else {
            super::test_observer::event("cache_saturated", "entries_or_bytes")?;
            return Ok(false);
        };
        if total > max_bytes {
            super::test_observer::event("cache_saturated", "entries_or_bytes")?;
            return Ok(false);
        }
        self.used_bytes = total;
        Ok(true)
    }
}
struct Snapshot {
    identity: RepoKey,
    root: PathBuf,
    head: String,
    symbolic_head: Option<String>,
    branches: Vec<(String, String)>,
}
pub(crate) struct ReadOutput {
    pub output: Output,
    pub bytes_read: u64,
}
#[derive(Clone)]
pub(crate) struct ReadContext {
    root: PathBuf,
    reads: Option<(Session, Arc<Snapshot>)>,
    attachments_max_bytes: u64,
}
pub(crate) fn at(project: &Project, records: &Path) -> Result<ReadContext> {
    let (root, reads) = match &project.retention_reads {
        Some(session) => {
            let snapshot = session.snapshot(records)?;
            (snapshot.root.clone(), Some((session.clone(), snapshot)))
        }
        None => {
            let root = crate::record_commit::working_tree(records)
                .map_err(Error::Io)?
                .ok_or_else(|| Error::RetainedPublicationUnsupported(
                    "Retained state needs a Git-backed records basis; use the manual immutable-snapshot recovery route for non-Git records".into()
                ))?;
            (root, None)
        }
    };
    Ok(ReadContext {
        root,
        reads,
        attachments_max_bytes: project.attachments_max_bytes,
    })
}
impl ReadContext {
    pub(crate) fn attachments_max_bytes(&self) -> u64 {
        self.attachments_max_bytes
    }
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }
    pub(crate) fn command(&self, args: &[&str]) -> Result<Command> {
        let root = self.root();
        super::test_observer::git_start("stream", root, args)?;
        let mut command = crate::git::at(root);
        command.arg("--literal-pathspecs").args(args);
        Ok(command)
    }
    /// Pinned views resolve ref names through their snapshot, so a named tip shares the
    /// batched and memoized answers of its commit.
    pub(crate) fn ancestor(&self, older: &str, newer: &str) -> Result<bool> {
        let resolved = match &self.reads {
            Some((session, snapshot)) if session.1 == ReadView::Pinned => {
                Some((snapshot.resolve(older)?, snapshot.resolve(newer)?))
            }
            _ => None,
        };
        let (older, newer) = match &resolved {
            Some((older, newer)) => (older.as_str(), newer.as_str()),
            None => (older, newer),
        };
        let args = ["merge-base", "--is-ancestor", older, newer];
        if let Some((session, snapshot)) = &self.reads
            && session.1 == ReadView::Pinned
            && let Some(batch) = &session.3
            && let Some(result) = batch
                .lock()
                .map_err(|_| invalid("validation read batch lock poisoned"))?
                .ancestor(snapshot, older, newer)?
        {
            return Ok(result);
        }
        let out = if let Some((session, snapshot)) = &self.reads {
            session.query(snapshot, &args)?.output
        } else {
            raw(self.root(), &args)?
        };
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(invalid(format!(
                "Git ancestry failed: {}",
                String::from_utf8_lossy(&out.stderr)
            ))),
        }
    }
    pub(crate) fn run(&self, args: &[&str]) -> Result<ReadOutput> {
        let Some((session, snapshot)) = &self.reads else {
            let output = raw(self.root(), args)?;
            let bytes_read = if args.starts_with(&["cat-file", "blob"]) {
                output.stdout.len() as u64
            } else {
                0
            };
            return Ok(ReadOutput { output, bytes_read });
        };
        if session.1 == ReadView::Live {
            return session.query(snapshot, args);
        }
        match args {
            ["rev-parse", "--verify", "--end-of-options", rev] => {
                if oid_is_full(rev.strip_suffix("^{commit}").unwrap_or(rev)) {
                    return session.query(snapshot, args);
                }
                return Ok(reply(0, format!("{}\n", snapshot.resolve(rev)?)));
            }
            ["symbolic-ref", "-q", "HEAD"] => {
                return Ok(match &snapshot.symbolic_head {
                    Some(name) => reply(0, format!("{name}\n")),
                    None => reply(1, String::new()),
                });
            }
            ["show-ref", "--verify", rest @ ..] => {
                let name = rest.last().ok_or_else(|| invalid("missing ref name"))?;
                let found = snapshot.branches.iter().find(|(n, _)| n == name);
                return Ok(match found {
                    Some((name, oid)) => reply(
                        0,
                        if rest.contains(&"--quiet") {
                            String::new()
                        } else {
                            format!("{oid} {name}\n")
                        },
                    ),
                    None => {
                        let quiet = rest.contains(&"--quiet");
                        let mut result = reply(if quiet { 1 } else { 128 }, String::new());
                        if !quiet {
                            result.output.stderr =
                                format!("fatal: '{name}' - not a valid ref\n").into_bytes();
                        }
                        result
                    }
                });
            }
            [
                "for-each-ref",
                "--contains",
                commit,
                "--format=%(refname)",
                "refs/heads/",
            ] => {
                let commit = snapshot.resolve(commit)?;
                let mut result = String::new();
                for (name, tip) in &snapshot.branches {
                    if self.ancestor(&commit, tip)? {
                        result.push_str(name);
                        result.push('\n');
                    }
                }
                return Ok(reply(0, result));
            }
            ["merge-base", "--is-ancestor", older, newer] => {
                return Ok(reply(
                    if self.ancestor(older, newer)? { 0 } else { 1 },
                    String::new(),
                ));
            }
            _ => {}
        }
        let mut normalized = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        match args {
            ["ls-tree", "-z", revision, "--", _] => normalized[2] = snapshot.resolve(revision)?,
            [
                "log",
                "--first-parent",
                "--reverse",
                "--format=%H",
                revision,
                "--",
                _,
            ] => normalized[4] = snapshot.resolve(revision)?,
            ["diff", "--quiet", "HEAD", "--", ..] => normalized[2] = snapshot.head.clone(),
            _ => {}
        }
        let args = normalized.iter().map(String::as_str).collect::<Vec<_>>();
        if let Some(batch) = &session.3 {
            let mut pool = batch
                .lock()
                .map_err(|_| invalid("validation read batch lock poisoned"))?;
            let handled = match args.as_slice() {
                ["ls-tree", "-z", oid, "--", path] if oid_is_full(oid) => {
                    pool.ls_tree(snapshot, oid, path)
                }
                ["cat-file", "-s", object] => pool.cat_size(snapshot, object),
                ["cat-file", "blob", object] => pool.cat_blob(snapshot, object),
                [
                    "log",
                    "--first-parent",
                    "--reverse",
                    "--format=%H",
                    oid,
                    "--",
                    path,
                ] if oid_is_full(oid) => pool.first_parent_log(snapshot, oid, path)?,
                _ => None,
            };
            if let Some(output) = handled {
                return Ok(output);
            }
        }
        session.query(snapshot, &args)
    }
}

fn invalid(message: impl std::fmt::Display) -> Error {
    Error::RetainedHistoryBlocked(message.to_string())
}
impl Session {
    fn lock(&self) -> Result<MutexGuard<'_, SessionState>> {
        self.0
            .lock()
            .map_err(|_| invalid("validation read session lock poisoned"))
    }
    fn views(&self) -> Result<MutexGuard<'_, Views>> {
        self.2
            .lock()
            .map_err(|_| invalid("validation read view lock poisoned"))
    }
    fn snapshot(&self, records: &Path) -> Result<Arc<Snapshot>> {
        drop(self.lock()?);
        {
            let state = self.views()?;
            if let Some(key) = state.aliases.get(records) {
                return Ok(state.repositories[key].clone());
            }
        }
        let discovery = raw(
            records,
            &[
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--absolute-git-dir",
                "--git-common-dir",
            ],
        )?;
        let paths = text(checked(discovery)?)?
            .lines()
            .map(PathBuf::from)
            .collect::<Vec<_>>();
        if paths.len() != 3 {
            return Err(invalid("invalid Git repository identity"));
        }
        let key = (paths[0].clone(), paths[1].clone(), paths[2].clone());
        {
            let mut state = self.views()?;
            if let Some(found) = state.repositories.get(&key).cloned() {
                state.aliases.insert(records.to_path_buf(), key);
                return Ok(found);
            }
        }
        let root = paths[0].clone();
        if self.1 == ReadView::Live {
            let snapshot = Arc::new(Snapshot {
                identity: key.clone(),
                root,
                head: String::new(),
                symbolic_head: None,
                branches: Vec::new(),
            });
            let mut views = self.views()?;
            views.aliases.insert(records.to_path_buf(), key.clone());
            return Ok(views.repositories.entry(key).or_insert(snapshot).clone());
        }
        let head = text(checked(raw(
            &root,
            &["rev-parse", "--verify", "HEAD^{commit}"],
        )?)?)?
        .trim()
        .to_string();
        let symbolic = raw(&root, &["symbolic-ref", "-q", "HEAD"])?;
        let symbolic_head = match symbolic.status.code() {
            Some(0) => Some(text(symbolic.stdout)?.trim().to_string()),
            Some(1) => None,
            _ => return Err(invalid(String::from_utf8_lossy(&symbolic.stderr))),
        };
        let refs = text(checked(raw(
            &root,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname)",
                "refs/heads/",
            ],
        )?)?)?;
        let branches = refs
            .lines()
            .map(|line| {
                let (name, oid) = line
                    .split_once(' ')
                    .ok_or_else(|| invalid("invalid branch snapshot"))?;
                if !oid_is_full(oid) {
                    return Err(invalid("invalid branch object ID"));
                }
                Ok((name.to_string(), oid.to_string()))
            })
            .collect::<Result<Vec<_>>>()?;
        if !oid_is_full(&head) {
            return Err(invalid("invalid HEAD object ID"));
        }
        let snapshot = Arc::new(Snapshot {
            identity: key.clone(),
            root,
            head,
            symbolic_head,
            branches,
        });
        let mut state = self.views()?;
        let snapshot = state
            .repositories
            .entry(key.clone())
            .or_insert(snapshot)
            .clone();
        state.aliases.insert(records.to_path_buf(), key);
        Ok(snapshot)
    }
}
fn text(bytes: Vec<u8>) -> Result<String> {
    String::from_utf8(bytes).map_err(invalid)
}
fn checked(out: Output) -> Result<Vec<u8>> {
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(invalid(String::from_utf8_lossy(&out.stderr)))
    }
}
fn oid_is_full(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn raw(root: &std::path::Path, args: &[&str]) -> Result<Output> {
    super::test_observer::git_start(
        if cacheable(args) {
            "immutable_read"
        } else {
            "read"
        },
        root,
        args,
    )?;
    Ok(crate::git::at(root)
        .arg("--literal-pathspecs")
        .args(args)
        .output()?)
}
fn reply(code: i32, stdout: String) -> ReadOutput {
    ReadOutput {
        output: Output {
            status: ExitStatus::from_raw(code << 8),
            stdout: stdout.into_bytes(),
            stderr: Vec::new(),
        },
        bytes_read: 0,
    }
}
impl Snapshot {
    fn resolve(&self, revision: &str) -> Result<String> {
        let revision = revision.strip_suffix("^{commit}").unwrap_or(revision);
        if revision == "HEAD" {
            return Ok(self.head.clone());
        }
        if revision.starts_with("refs/heads/") {
            return self.branches.iter().find(|(name, _)| name == revision).map(|(_, id)| id.clone()).ok_or_else(|| invalid(format!("Retained ref {revision} is not an existing named branch; recover that exact ref")));
        }
        if oid_is_full(revision) {
            return Ok(revision.to_string());
        }
        Err(invalid(format!(
            "unsupported snapshot revision {revision:?}"
        )))
    }
}
pub(crate) fn start(project: &Project) -> Result<Project> {
    start_pinned(project, Session::default())
}
pub(crate) fn start_lineage_check(project: &Project) -> Result<Project> {
    let session = Session::default();
    {
        let mut state = session.lock()?;
        state.max_entries = 4096;
        state.reserve_history = true;
    }
    start_pinned(project, session)
}
/// A pinned session for one task's history, whose object, tree and ancestry reads share
/// long-lived Git readers. Live views of it still run Git for every ref read.
pub(crate) fn start_batched(project: &Project) -> Result<Project> {
    Ok(batched(start(project)?, batch::Workload::Query))
}
pub(crate) fn start_lineage_audit(project: &Project) -> Result<Project> {
    Ok(batched(
        start_lineage_check(project)?,
        batch::Workload::Audit,
    ))
}
fn batched(mut project: Project, workload: batch::Workload) -> Project {
    if let Some(session) = &mut project.retention_reads {
        session.3 = Some(Arc::new(Mutex::new(batch::BatchPool::new(workload))));
    }
    project
}
fn start_pinned(project: &Project, session: Session) -> Result<Project> {
    let mut p = project.clone();
    session.snapshot(&p.records)?;
    p.retention_reads = Some(session);
    Ok(p)
}
pub(crate) fn start_live(project: &Project) -> Result<Project> {
    let mut p = project.clone();
    p.retention_reads = Some(Session(
        Arc::default(),
        ReadView::Live,
        Arc::default(),
        None,
    ));
    p.retention_reads
        .as_ref()
        .expect("installed session")
        .snapshot(&p.records)?;
    Ok(p)
}
pub(crate) fn live(project: &Project) -> Project {
    let mut p = project.clone();
    p.retention_reads = project.retention_reads.as_ref().map(|s| {
        if s.1 == ReadView::Live {
            s.clone()
        } else {
            Session(s.0.clone(), ReadView::Live, Arc::default(), None)
        }
    });
    p
}
pub(crate) fn refresh(project: &Project) -> Result<()> {
    if let Some(session) = &project.retention_reads {
        let mut views = session.views()?;
        let mut roots = vec![&project.records];
        if project.retention_recovery.is_some() {
            roots.push(&project.checkout);
        }
        for root in roots {
            if let Some(key) = views.aliases.remove(root) {
                views.aliases.retain(|_, value| value != &key);
                views.repositories.remove(&key);
                if let Some(batch) = &session.3 {
                    batch
                        .lock()
                        .map_err(|_| invalid("validation read batch lock poisoned"))?
                        .remove_repo(&key);
                }
            }
        }
        let mut state = session.lock()?;
        let charge: usize = state.lineages.values().sum();
        state.used_bytes -= charge;
        state.lineages.clear();
    }
    Ok(())
}
#[derive(Debug)]
pub(crate) struct MemoPermit {
    session: Session,
    charge: usize,
}
impl Drop for MemoPermit {
    fn drop(&mut self) {
        let mut state = self.session.0.lock().unwrap_or_else(|e| e.into_inner());
        state.used_bytes -= self.charge;
        state.memo_entries -= 1;
    }
}
/// Reserve serialized memo key/value bytes plus the shared per-entry overhead.
pub(crate) fn reserve_memo(project: &Project, bytes: usize) -> Result<Option<MemoPermit>> {
    let Some(session) = &project.retention_reads else {
        return Ok(None);
    };
    let Some(charge) = bytes.checked_add(64) else {
        return Ok(None);
    };
    let mut state = session.lock()?;
    if !state.admit(charge, false)? {
        return Ok(None);
    }
    state.memo_entries += 1;
    Ok(Some(MemoPermit {
        session: session.clone(),
        charge,
    }))
}
pub(crate) fn inherit(from: &Project, mut peer: Project) -> Result<Project> {
    peer.retention_reads = from.retention_reads.clone();
    if let Some(session) = &peer.retention_reads {
        session.snapshot(&peer.records)?;
    }
    Ok(peer)
}
pub(crate) fn root(p: &Project) -> Result<PathBuf> {
    Ok(at(p, &p.records)?.root.clone())
}
pub(crate) fn ancestor(p: &Project, older: &str, newer: &str) -> Result<bool> {
    at(p, &p.records)?.ancestor(older, newer)
}
pub(crate) fn run(p: &Project, args: &[&str]) -> Result<ReadOutput> {
    at(p, &p.records)?.run(args)
}

fn validation_key(p: &Project, name: &str) -> Result<String> {
    serde_json::to_string(&(
        name,
        &p.records,
        &p.checkout,
        &p.prefix,
        p.kind.as_str(),
        &p.retention_lineage,
        &p.retention_recovery,
    ))
    .map_err(invalid)
}
fn validation_cached(p: &Project, name: &str) -> Result<bool> {
    match &p.retention_reads {
        Some(s) if s.1 == ReadView::Pinned => {
            Ok(s.lock()?.lineages.contains_key(&validation_key(p, name)?))
        }
        Some(_) => Ok(false),
        None => Ok(false),
    }
}
fn remember_validation(p: &Project, name: &str) -> Result<()> {
    if let Some(s) = &p.retention_reads
        && s.1 == ReadView::Pinned
    {
        let key = validation_key(p, name)?;
        let mut state = s.lock()?;
        let Some(charge) = key.len().checked_add(64) else {
            return Ok(());
        };
        if !state.lineages.contains_key(&key) && state.admit(charge, false)? {
            state.lineages.insert(key, charge);
        }
    }
    Ok(())
}
pub(crate) fn lineage_cached(p: &Project) -> Result<bool> {
    validation_cached(p, "lineage")
}
pub(crate) fn remember_lineage(p: &Project) -> Result<()> {
    remember_validation(p, "lineage")
}
pub(crate) fn recovery_cached(p: &Project) -> Result<bool> {
    validation_cached(p, "recovery")
}
pub(crate) fn remember_recovery(p: &Project) -> Result<()> {
    remember_validation(p, "recovery")
}
fn full_range(revision: &str) -> bool {
    revision
        .split_once("..")
        .is_some_and(|(a, b)| oid_is_full(a) && oid_is_full(b))
}
fn cacheable(args: &[&str]) -> bool {
    match args {
        ["rev-parse", "--verify", "--end-of-options", oid] => {
            // A bare full OID can succeed even when its object does not exist.
            oid.strip_suffix("^{commit}").is_some_and(oid_is_full)
        }
        [
            "diff",
            "--quiet",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            a,
            b,
            "--",
            paths @ ..,
        ] => oid_is_full(a) && oid_is_full(b) && !paths.is_empty(),
        ["rev-list", "--first-parent", revision] => oid_is_full(revision),
        ["rev-list", "--parents", revision] => full_range(revision) || oid_is_full(revision),
        ["rev-list", "--parents", head, "--not", base] => oid_is_full(head) && oid_is_full(base),
        ["ls-tree", "-z", oid, "--", _] => oid_is_full(oid),
        ["cat-file", "blob" | "-s", object] => oid_is_full(object.split(':').next().unwrap_or("")),
        ["merge-base", "--is-ancestor", a, b] => oid_is_full(a) && oid_is_full(b),
        [
            "log",
            "--first-parent",
            "--reverse",
            "--format=%H",
            oid,
            "--",
            _,
        ] => oid_is_full(oid),
        [
            "log",
            "--first-parent",
            "--diff-merges=first-parent",
            "--root",
            "--reverse",
            "--name-only",
            "--no-renames",
            "-z",
            "--format=%x01%H",
            oid,
            "--",
            _,
        ] => oid_is_full(oid),
        _ => false,
    }
}
impl Session {
    fn query(&self, snapshot: &Snapshot, args: &[&str]) -> Result<ReadOutput> {
        let allowed = cacheable(args);
        let key = (
            snapshot.identity.clone(),
            args.iter().map(|s| s.to_string()).collect(),
        );
        if allowed && let Some(output) = self.lock()?.queries.get(&key).cloned() {
            return Ok(ReadOutput {
                output,
                bytes_read: 0,
            });
        }
        let output = raw(&snapshot.root, args)?;
        let bytes_read = if args.starts_with(&["cat-file", "blob"]) {
            output.stdout.len() as u64
        } else {
            0
        };
        let complete = output.status.success()
            || ((args.starts_with(&["merge-base", "--is-ancestor"])
                || args.starts_with(&["diff", "--quiet"]))
                && output.status.code() == Some(1));
        if allowed && complete {
            let history_query = matches!(args, ["log", ..] | ["merge-base", ..]);
            let charge = serde_json::to_vec(&key)
                .map_err(invalid)?
                .len()
                .checked_add(output.stdout.len())
                .and_then(|n| n.checked_add(output.stderr.len()))
                .and_then(|n| n.checked_add(64));
            let mut state = self.lock()?;
            if !state.queries.contains_key(&key)
                && match charge {
                    Some(n) => state.admit(n, history_query)?,
                    None => false,
                }
            {
                state.queries.insert(key, output.clone());
                drop(state);
                super::test_observer::query_admitted(&snapshot.root, args)?;
            }
        }
        Ok(ReadOutput { output, bytes_read })
    }
    fn task_key(&self, snapshot: &Snapshot, b: &super::model::Basis, cap: u64) -> TaskKey {
        (
            snapshot.identity.clone(),
            b.commit.clone(),
            b.task_path.clone(),
            cap,
        )
    }
}
pub(crate) fn task_cached(context: &ReadContext, b: &super::model::Basis) -> Result<Option<Task>> {
    let Some((session, snapshot)) = &context.reads else {
        return Ok(None);
    };
    if !oid_is_full(&b.commit) {
        return Ok(None);
    }
    let key = session.task_key(snapshot, b, context.attachments_max_bytes);
    Ok(session.lock()?.tasks.get(&key).cloned())
}
pub(crate) fn remember_task(
    context: &ReadContext,
    b: &super::model::Basis,
    task: &Task,
) -> Result<()> {
    let Some((session, snapshot)) = &context.reads else {
        return Ok(());
    };
    if !oid_is_full(&b.commit) {
        return Ok(());
    }
    let key = session.task_key(snapshot, b, context.attachments_max_bytes);
    let charge = serde_json::to_vec(&key)
        .map_err(invalid)?
        .len()
        .checked_add(serde_json::to_vec(task).map_err(invalid)?.len())
        .and_then(|n| n.checked_add(64));
    let mut state = session.lock()?;
    if !state.tasks.contains_key(&key)
        && match charge {
            Some(n) => state.admit(n, false)?,
            None => false,
        }
    {
        state.tasks.insert(key, task.clone());
    }
    Ok(())
}
#[cfg(test)]
pub(super) mod tests;
