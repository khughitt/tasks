use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::registry::Registry;
use crate::repo::{Kind, Project};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct Doc {
    pub reference: String,
    pub body: String,
}

#[derive(Debug, Clone)]
pub enum UnavailableCause {
    MissingScheme {
        scheme: String,
        config: PathBuf,
    },
    FetchFailed(String),
    BudgetExhausted,
    /// The caller forbade provider commands (`--no-fetch`); nothing was spawned.
    FetchDisabled,
}

/// Whether a read may run a host's `[docs.schemes]` command for an external reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetch {
    Allowed,
    Disabled,
}

impl UnavailableCause {
    pub fn detail(&self) -> String {
        match self {
            Self::MissingScheme { scheme, config } => format!(
                "{}: [docs.schemes] has no {scheme}; a record may reference it, but this host cannot resolve it",
                config.display()
            ),
            Self::FetchFailed(detail) => detail.clone(),
            Self::BudgetExhausted => "budget exhausted".into(),
            Self::FetchDisabled => "fetch disabled by --no-fetch".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DocRead {
    Available(Doc),
    Unavailable {
        reference: String,
        cause: UnavailableCause,
    },
}

impl DocRead {
    pub fn required(self) -> Result<Doc> {
        match self {
            Self::Available(doc) => Ok(doc),
            Self::Unavailable { reference, cause } => {
                let detail = format!("{reference}: {}", cause.detail());
                Err(match cause {
                    UnavailableCause::MissingScheme { .. } => Error::Config(detail),
                    UnavailableCause::FetchFailed(_)
                    | UnavailableCause::BudgetExhausted
                    | UnavailableCause::FetchDisabled => Error::DocNotFound(detail),
                })
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocKind {
    Spec,
    Plan,
}

impl DocKind {
    pub fn name(self) -> &'static str {
        match self {
            DocKind::Spec => "spec",
            DocKind::Plan => "plan",
        }
    }
}

/// Where a linked spec or plan is read from. A linked worktree lacks every document its
/// project keeps out of git (`.git/info/exclude`, a gitignore) while the main checkout still
/// holds it, so a document absent here is looked for in the main checkout before it counts
/// as missing; otherwise every fresh worktree of such a project fails its own gate.
pub enum Located {
    Here(PathBuf),
    Main {
        root: PathBuf,
        path: PathBuf,
    },
    /// Under a detached project's code tree: a reference document kept there by design.
    Code(PathBuf),
    Missing,
}

pub enum LocatedEntry {
    Here(PathBuf),
    Main { root: PathBuf, path: PathBuf },
    Code(PathBuf),
    Special(PathBuf),
    Missing,
}

pub(crate) fn refuse_special(path: &Path) -> Result<()> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() || meta.is_dir() => Ok(()),
        Ok(_) => Err(Error::SpecialFile(format!(
            "{} is not a regular file or directory",
            path.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

impl Located {
    pub fn into_path(self) -> Option<PathBuf> {
        match self {
            Located::Here(path) | Located::Main { path, .. } | Located::Code(path) => Some(path),
            Located::Missing => None,
        }
    }
}

enum Base {
    Here,
    Main(PathBuf),
    Code(PathBuf),
}

pub struct Resolver<'a> {
    pub project: &'a Project,
    pub registry: &'a Registry,
    /// Asked of git once, and only when a document is absent from the records directory.
    main: OnceCell<Option<PathBuf>>,
    /// One line per resolver warning (main-checkout reads, unconfigured external reference
    /// schemes), for the caller's warnings.
    warnings: RefCell<Vec<String>>,
    host: &'a crate::config::HostConfig,
    docs: RefCell<HashMap<String, DocRead>>,
    fetch_budget: Option<Duration>,
    fetch_deadline: OnceCell<Instant>,
    fetch: Fetch,
}

impl<'a> Resolver<'a> {
    pub fn new(
        project: &'a Project,
        registry: &'a Registry,
        host: &'a crate::config::HostConfig,
    ) -> Resolver<'a> {
        Resolver {
            project,
            registry,
            main: OnceCell::new(),
            warnings: RefCell::new(Vec::new()),
            host,
            docs: RefCell::new(HashMap::new()),
            fetch_budget: None,
            fetch_deadline: OnceCell::new(),
            fetch: Fetch::Allowed,
        }
    }

    pub fn host(&self) -> &'a crate::config::HostConfig {
        self.host
    }

    /// `Ok(None)` when the id is unreachable (unregistered prefix, missing root, or
    /// missing file); `Err` when a file exists but cannot be parsed.
    pub fn resolve_task(&self, id: &TaskId) -> Result<Option<Task>> {
        self.resolve_canonical_task(&self.registry.canonical_id(id))
    }

    /// Resolve an already canonicalized ID without interpreting its prefix a second time.
    pub fn resolve_canonical_task(&self, id: &TaskId) -> Result<Option<Task>> {
        if id.prefix == self.project.prefix {
            read_present(self.project, id)
        } else {
            resolve_registered_canonical(self.registry, id)
        }
    }

    /// The project's configured roots for `kind`: the validation boundary for explicit
    /// paths and the search path for bare names.
    pub fn dirs(&self, kind: DocKind) -> &[String] {
        match kind {
            DocKind::Spec => &self.project.spec_dirs,
            DocKind::Plan => &self.project.plan_dirs,
        }
    }

    /// The main checkout's root when this project is a linked worktree of it.
    fn main_root(&self) -> Result<Option<&PathBuf>> {
        if let Some(main) = self.main.get() {
            return Ok(main.as_ref());
        }
        let main = self.project.main_checkout_root()?;
        Ok(self.main.get_or_init(|| main).as_ref())
    }

    /// Where documents are looked for, in order: the records directory; the main checkout
    /// of the records repository when records is a linked worktree of it; for a detached
    /// project, the code worktree the command runs in and then the code root. Only the
    /// records directory is consulted without asking git: the later bases are computed after
    /// it misses. The first base where `probe` finds something wins.
    fn walk<T>(
        &self,
        mut probe: impl FnMut(&Base, &Path) -> Result<Option<T>>,
    ) -> Result<Option<(Base, T)>> {
        if let Some(found) = probe(&Base::Here, self.project.content_root())? {
            return Ok(Some((Base::Here, found)));
        }
        let mut later = Vec::new();
        if let Some(main) = self.main_root()? {
            later.push(Base::Main(main.clone()));
        }
        if self.project.kind == Kind::Detached {
            let resume = self.project.resume_root();
            later.push(Base::Code(resume.to_path_buf()));
            if resume != self.project.root {
                later.push(Base::Code(self.project.root.clone()));
            }
        }
        for base in later {
            let (Base::Main(root) | Base::Code(root)) = &base else {
                unreachable!("only Here is not a later base")
            };
            if let Some(found) = probe(&base, root)? {
                return Ok(Some((base, found)));
            }
        }
        Ok(None)
    }

    /// `rel` in the first base that holds it (see [`Located`] and [`Self::walk`]).
    pub fn locate(&self, rel: &str) -> Result<Located> {
        let found = self.walk(|_, root| {
            let path = root.join(rel);
            Ok(path.is_file().then_some(path))
        })?;
        Ok(match found {
            None => Located::Missing,
            Some((Base::Here, path)) => Located::Here(path),
            Some((Base::Main(root), path)) => Located::Main { root, path },
            Some((Base::Code(_), path)) => Located::Code(path),
        })
    }

    pub fn locate_entry(&self, rel: &str) -> Result<LocatedEntry> {
        let found = self.walk(|_, root| {
            let path = root.join(rel);
            match std::fs::metadata(&path) {
                Ok(meta) => Ok(Some((path, meta.is_file() || meta.is_dir()))),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error.into()),
            }
        })?;
        Ok(match found {
            None => LocatedEntry::Missing,
            Some((_, (path, false))) => LocatedEntry::Special(path),
            Some((Base::Here, (path, true))) => LocatedEntry::Here(path),
            Some((Base::Main(root), (path, true))) => LocatedEntry::Main { root, path },
            Some((Base::Code(_), (path, true))) => LocatedEntry::Code(path),
        })
    }

    /// The file `rel` is read from, noting a main-checkout copy for [`Self::take_warnings`].
    fn find(&self, kind: DocKind, rel: &str) -> Result<Option<PathBuf>> {
        Ok(match self.locate(rel)? {
            Located::Here(path) | Located::Code(path) => Some(path),
            Located::Main { root, path } => {
                self.note_main(kind, rel, &root);
                Some(path)
            }
            Located::Missing => None,
        })
    }

    fn push_warning(&self, line: String) {
        let mut warnings = self.warnings.borrow_mut();
        if !warnings.contains(&line) {
            warnings.push(line);
        }
    }

    fn note_main(&self, kind: DocKind, rel: &str, root: &Path) {
        self.push_warning(format!(
            "{} {rel} is not in this checkout; read from the main checkout at {}",
            kind.name(),
            root.display()
        ));
    }

    pub fn note_main_entry(&self, handle: &str, rel: &str, root: &Path) {
        self.push_warning(format!(
            "reference {handle} {rel} is not in this checkout; read from the main checkout at {}",
            root.display()
        ));
    }

    pub(crate) fn note_missing_scheme_entry(
        &self,
        task_id: &TaskId,
        handle: &str,
        reference: &str,
        scheme: &str,
    ) -> Result<()> {
        let detail = UnavailableCause::MissingScheme {
            scheme: scheme.into(),
            config: crate::config::HostConfig::path()?,
        }
        .detail();
        self.push_warning(format!(
            "{task_id}: reference {handle} {reference}: {detail}; `tasks doc` and `tasks check` cannot read it on this host"
        ));
        Ok(())
    }

    /// The warnings recorded by this resolver so far, once each.
    pub fn take_warnings(&self) -> Vec<String> {
        self.warnings.take()
    }

    /// A bare name is searched for in this checkout's roots and, only when none matches
    /// here, in the main checkout's.
    pub fn resolve_doc(&self, kind: DocKind, name_or_path: &str) -> Result<String> {
        crate::format::validate_line(kind.name(), name_or_path)?;
        if crate::format::external_doc(name_or_path)?.is_some() {
            return Ok(self.read(kind, name_or_path)?.required()?.reference);
        }
        let dirs = self.dirs(kind);
        if name_or_path.contains('/') || name_or_path.ends_with(".md") {
            crate::format::validate_doc_path(kind.name(), dirs, name_or_path)?;
            if self.find(kind, name_or_path)?.is_none() {
                return Err(Error::DocNotFound(format!(
                    "{} {name_or_path:?} does not exist",
                    kind.name()
                )));
            }
            return Ok(name_or_path.to_string());
        }

        let found = self.walk(|_, root| {
            let matches = doc_matches(root, dirs, name_or_path)?;
            Ok((!matches.is_empty()).then_some(matches))
        })?;
        let (mut matches, main) = match found {
            None => (Vec::new(), None),
            Some((Base::Main(root), matches)) => (matches, Some(root)),
            Some((_, matches)) => (matches, None),
        };
        match matches.len() {
            0 => Err(Error::DocNotFound(format!(
                "no {} matching {name_or_path:?} under {}/{}",
                kind.name(),
                dirs.join("/ or "),
                crate::format::roots_hint(kind.name())
            ))),
            1 => {
                let found = matches.remove(0);
                if let Some(root) = main {
                    self.note_main(kind, &found, &root);
                }
                Ok(found)
            }
            _ => Err(Error::Ambiguous(format!(
                "{name_or_path:?} matches several {}s: {}",
                kind.name(),
                matches.join(", ")
            ))),
        }
    }

    /// A plan absent from both checkouts is the read error it always was.
    pub fn step_exists(&self, plan_rel: &str, step: &str) -> Result<bool> {
        Ok(has_heading(
            &self.read(DocKind::Plan, plan_rel)?.required()?.body,
            step,
        ))
    }

    pub fn read(&self, kind: DocKind, value: &str) -> Result<DocRead> {
        if crate::format::external_doc(value)?.is_none() {
            let path = match self.find(kind, value)? {
                Some(path) => path,
                None => match self.locate_entry(value)? {
                    LocatedEntry::Here(path)
                    | LocatedEntry::Main { path, .. }
                    | LocatedEntry::Code(path)
                    | LocatedEntry::Special(path) => path,
                    LocatedEntry::Missing => self.project.doc_path(value),
                },
            };
            refuse_special(&path)?;
            return Ok(DocRead::Available(Doc {
                reference: value.into(),
                body: std::fs::read_to_string(path)?,
            }));
        }
        self.read_external(value)
    }

    pub fn read_external(&self, value: &str) -> Result<DocRead> {
        let (scheme, rest) = crate::format::external_doc(value)?
            .ok_or_else(|| Error::Validation(format!("{value} is not an external reference")))?;
        if let Some(cached) = self.docs.borrow().get(value) {
            return Ok(cached.clone());
        }
        if self.fetch == Fetch::Disabled {
            return Ok(DocRead::Unavailable {
                reference: value.into(),
                cause: UnavailableCause::FetchDisabled,
            });
        }
        let host = self.host;
        let result = match host.docs_schemes.get(scheme) {
            None => self.missing_scheme(value, scheme)?,
            Some(command) => {
                let (deadline, budget_limited) = self.fetch_limit();
                crate::doc_fetch::fetch(
                    crate::doc_fetch::FetchRequest {
                        reference: value.into(),
                        command: command.clone(),
                        rest: rest.into(),
                        budget_limited,
                    },
                    deadline,
                )
            }
        };
        self.cache_doc(value, result.clone());
        Ok(result)
    }

    fn missing_scheme(&self, value: &str, scheme: &str) -> Result<DocRead> {
        Ok(DocRead::Unavailable {
            reference: value.into(),
            cause: UnavailableCause::MissingScheme {
                scheme: scheme.into(),
                config: crate::config::HostConfig::path()?,
            },
        })
    }

    fn cache_doc(&self, value: &str, result: DocRead) {
        let mut cache = self.docs.borrow_mut();
        if matches!(cache.get(value), Some(DocRead::Available(_))) {
            return;
        }
        let result = if let DocRead::Available(doc) = &result {
            match cache.get(&doc.reference) {
                Some(existing @ DocRead::Available(_)) => existing.clone(),
                _ => {
                    cache.insert(doc.reference.clone(), result.clone());
                    result
                }
            }
        } else {
            result
        };
        cache.insert(value.into(), result);
    }

    pub fn set_fetch(&mut self, fetch: Fetch) {
        self.fetch = fetch;
    }

    pub fn set_fetch_budget(&mut self, budget: Duration) {
        self.fetch_budget = Some(budget);
    }

    fn fetch_limit(&self) -> (Instant, bool) {
        let now = Instant::now();
        let strict = now + crate::doc_fetch::STRICT_TIMEOUT;
        match self.fetch_budget {
            None => (strict, false),
            Some(budget) => {
                let shared = *self.fetch_deadline.get_or_init(|| now + budget);
                (shared.min(strict), shared <= strict)
            }
        }
    }

    pub fn prefetch_external(&self, references: &[String]) -> Result<Vec<String>> {
        if references.is_empty() {
            return Ok(vec![]);
        }
        let host = self.host;
        let mut requests = Vec::new();
        for reference in references {
            if self.docs.borrow().contains_key(reference) {
                continue;
            }
            let (scheme, rest) =
                crate::format::external_doc(reference)?.expect("prefetch references are external");
            match host.docs_schemes.get(scheme) {
                None => self.cache_doc(reference, self.missing_scheme(reference, scheme)?),
                Some(command) => requests.push(crate::doc_fetch::FetchRequest {
                    reference: reference.clone(),
                    command: command.clone(),
                    rest: rest.into(),
                    budget_limited: false,
                }),
            }
        }
        if !requests.is_empty() {
            std::thread::scope(|scope| -> Result<()> {
                let (sender, receiver) = std::sync::mpsc::channel();
                let mut next = 0;
                let mut active = 0;
                loop {
                    while active < 4 && next < requests.len() {
                        if self.docs.borrow().contains_key(&requests[next].reference) {
                            next += 1;
                            continue;
                        }
                        let (deadline, budget_limited) = self.fetch_limit();
                        if Instant::now() >= deadline {
                            break;
                        }
                        let mut request = requests[next].clone();
                        request.budget_limited = budget_limited;
                        next += 1;
                        let reference = request.reference.clone();
                        let sent = sender.clone();
                        match std::thread::Builder::new().spawn_scoped(scope, move || {
                            let result = crate::doc_fetch::fetch(request, deadline);
                            let _ = sent.send((reference, result));
                        }) {
                            Ok(_) => active += 1,
                            Err(error) => self.cache_doc(
                                &requests[next - 1].reference,
                                DocRead::Unavailable {
                                    reference: requests[next - 1].reference.clone(),
                                    cause: UnavailableCause::FetchFailed(format!(
                                        "failed to start fetch worker: {error}"
                                    )),
                                },
                            ),
                        }
                    }
                    if active == 0 {
                        break;
                    }
                    let (reference, result) = receiver.recv().map_err(|error| {
                        Error::Io(format!("fetch worker disconnected: {error}"))
                    })?;
                    active -= 1;
                    self.cache_doc(&reference, result);
                }
                for request in &requests[next..] {
                    if self.docs.borrow().contains_key(&request.reference) {
                        continue;
                    }
                    self.cache_doc(
                        &request.reference,
                        DocRead::Unavailable {
                            reference: request.reference.clone(),
                            cause: UnavailableCause::BudgetExhausted,
                        },
                    );
                }
                Ok(())
            })?;
        }
        Ok(references
            .iter()
            .filter(|reference| {
                matches!(
                    self.docs.borrow().get(*reference),
                    Some(DocRead::Unavailable {
                        cause: UnavailableCause::BudgetExhausted,
                        ..
                    })
                )
            })
            .cloned()
            .collect())
    }

    /// Where `rel` is read from; this checkout's path when it is in neither.
    pub fn abs(&self, kind: DocKind, rel: &str) -> Result<String> {
        if crate::format::external_doc(rel)?.is_some() {
            return Ok(rel.into());
        }
        let path = self
            .find(kind, rel)?
            .unwrap_or_else(|| self.project.doc_path(rel));
        Ok(path.display().to_string())
    }
}

/// `<dir>/<file>` for each `.md` file under `root`'s `dirs` whose name contains `name`,
/// sorted.
fn doc_matches(root: &Path, dirs: &[String], name: &str) -> Result<Vec<String>> {
    let mut matches = Vec::new();
    for dir in dirs {
        let full = root.join(dir);
        if full.is_dir() {
            for entry in std::fs::read_dir(full)? {
                let path = entry?.path();
                let Some(file) = path.file_name().and_then(|file| file.to_str()) else {
                    continue;
                };
                if path.is_file() && file.ends_with(".md") && file.contains(name) {
                    matches.push(format!("{dir}/{file}"));
                }
            }
        }
    }
    matches.sort();
    Ok(matches)
}

/// The task if its file exists in `project`; `Ok(None)` when it does not.
pub fn read_present(project: &Project, id: &TaskId) -> Result<Option<Task>> {
    if !project.task_path(id).try_exists()? {
        return Ok(None);
    }
    match project.read_task(id) {
        Ok(task) => Ok(Some(task)),
        Err(Error::TaskNotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Follows a canonical foreign ID through the registry. Lenient on purpose: an unregistered
/// prefix or a missing root or config is `Ok(None)`, because callers report those as
/// unreachable-dependency warnings. Once those cases are excluded, the strict shared
/// opener makes malformed config or a registry/config prefix mismatch a config error.
pub(crate) fn resolve_registered_canonical(
    registry: &Registry,
    id: &TaskId,
) -> Result<Option<Task>> {
    crate::records_sync::route::check_prefix(&id.prefix)?;
    let Some(dir) = crate::scope::config_dir(registry, &id.prefix) else {
        return Ok(None);
    };
    crate::records_sync::route::check_path(&dir)?;
    if !crate::scope::has_config(&dir)? {
        return Ok(None);
    }
    let project =
        crate::scope::open_registered(registry, &id.prefix, crate::scope::Origin::Id(id))?;
    read_present(&project, id).map_err(|error| error.in_project(&project.prefix))
}

/// The colour a registered project's config sets, as leniently as
/// `resolve_registered_canonical`: an unregistered prefix or a missing root or config is `Ok(None)`.
pub fn registered_color(registry: &Registry, prefix: &str) -> Result<Option<crate::palette::Rgb>> {
    let prefix = registry.canonical_prefix(prefix);
    let Some(dir) = crate::scope::config_dir(registry, prefix) else {
        return Ok(None);
    };
    if !crate::scope::has_config(&dir)? {
        return Ok(None);
    }
    let project = crate::scope::open_registered(registry, prefix, crate::scope::Origin::Prefix)?;
    Ok(project.color)
}

/// `registered_color` for a view that only paints with it: a config that cannot be read
/// becomes a warning naming the project, and the view goes on uncoloured.
pub fn color_or_warning(
    registry: &Registry,
    prefix: &str,
    warnings: &mut Vec<String>,
) -> Option<crate::palette::Rgb> {
    registered_color(registry, prefix).unwrap_or_else(|error| {
        warnings.push(format!(
            "project {prefix}: its color is not shown ({error})"
        ));
        None
    })
}

/// `### Task 1: x` -> `Some("Task 1: x")`; non-headings -> None.
pub fn heading_text(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches('#');
    if trimmed.len() == line.len() {
        return None;
    }
    trimmed.strip_prefix(' ').map(str::trim_end)
}

/// Whether `text` has a markdown heading reading exactly `step`.
pub fn has_heading(text: &str, step: &str) -> bool {
    text.lines().any(|line| heading_text(line) == Some(step))
}

/// Heading texts of the form `Task <digits>: …`, in file order.
pub fn step_headings(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(heading_text)
        .filter(|heading| {
            heading
                .strip_prefix("Task ")
                .and_then(|rest| rest.split_once(':'))
                .is_some_and(|(number, _)| {
                    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
                })
        })
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn isolated_test(name: &str) -> bool {
        if std::env::var("TASKS_ISOLATED_TEST").as_deref() == Ok(name) {
            return false;
        }
        let home = tempfile::tempdir().unwrap();
        let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
        cmd.env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
            .env("HOME", home.path())
            .env("USER", "tester")
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .env("TASKS_ISOLATED_TEST", name)
            .args(["--exact", name, "--nocapture"]);
        for key in ["GIT_CEILING_DIRECTORIES", "TMPDIR"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "isolated {name}: {out:?}");
        true
    }

    #[test]
    fn locate_entry_finds_files_and_directories_here_first() {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::init(temp.path(), "xx", None).unwrap();
        let registry = Registry::default();
        let host = crate::config::HostConfig::default();
        let resolver = Resolver::new(&project, &registry, &host);
        let root = temp.path();
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.md"), "a").unwrap();
        std::fs::create_dir_all(root.join("results/run-12")).unwrap();
        std::os::unix::fs::symlink("docs/a.md", root.join("link")).unwrap();
        assert!(
            matches!(resolver.locate_entry("docs/a.md").unwrap(), LocatedEntry::Here(p) if p == root.join("docs/a.md") && p.is_file())
        );
        assert!(
            matches!(resolver.locate_entry("results/run-12").unwrap(), LocatedEntry::Here(p) if p == root.join("results/run-12") && p.is_dir())
        );
        assert!(
            matches!(resolver.locate_entry("link").unwrap(), LocatedEntry::Here(p) if p == root.join("link"))
        );
        assert!(matches!(
            resolver.locate_entry("nope").unwrap(),
            LocatedEntry::Missing
        ));
        assert!(matches!(
            resolver.locate("results/run-12").unwrap(),
            Located::Missing
        ));
    }

    #[test]
    fn locate_entry_reports_a_fifo_and_a_symlink_to_one_as_special() {
        if isolated_test(
            "resolve::tests::locate_entry_reports_a_fifo_and_a_symlink_to_one_as_special",
        ) {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let project = Project::init(temp.path(), "xx", None).unwrap();
        let registry = Registry::default();
        let host = crate::config::HostConfig::default();
        let resolver = Resolver::new(&project, &registry, &host);
        let root = temp.path();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(root.join("pipe"))
                .status()
                .unwrap()
                .success()
        );
        std::os::unix::fs::symlink("pipe", root.join("to-pipe")).unwrap();
        for rel in ["pipe", "to-pipe"] {
            assert!(
                matches!(resolver.locate_entry(rel).unwrap(), LocatedEntry::Special(p) if p == root.join(rel))
            );
        }
    }

    #[test]
    fn locate_entry_uses_main_only_when_absent_here_and_propagates_errors() {
        if isolated_test(
            "resolve::tests::locate_entry_uses_main_only_when_absent_here_and_propagates_errors",
        ) {
            return;
        }
        let here = tempfile::tempdir().unwrap();
        let main = tempfile::tempdir().unwrap();
        let project = Project::init(here.path(), "xx", None).unwrap();
        let registry = Registry::default();
        let host = crate::config::HostConfig::default();
        let resolver = Resolver::new(&project, &registry, &host);
        resolver.main.set(Some(main.path().to_path_buf())).unwrap();
        std::fs::create_dir(main.path().join("target")).unwrap();
        assert!(
            matches!(resolver.locate_entry("target").unwrap(), LocatedEntry::Main { root, path } if root == main.path() && path == main.path().join("target"))
        );
        assert!(
            std::process::Command::new("mkfifo")
                .arg(here.path().join("target"))
                .status()
                .unwrap()
                .success()
        );
        assert!(
            matches!(resolver.locate_entry("target").unwrap(), LocatedEntry::Special(p) if p == here.path().join("target"))
        );
        std::fs::remove_file(here.path().join("target")).unwrap();
        std::fs::remove_dir(main.path().join("target")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(main.path().join("target"))
                .status()
                .unwrap()
                .success()
        );
        assert!(
            matches!(resolver.locate_entry("target").unwrap(), LocatedEntry::Special(p) if p == main.path().join("target"))
        );
        std::os::unix::fs::symlink("loop", here.path().join("loop")).unwrap();
        assert!(matches!(resolver.locate_entry("loop"), Err(Error::Io(_))));
    }

    fn prefetch_fixture() -> (tempfile::TempDir, Project, Registry, String) {
        let temp = tempfile::tempdir().unwrap();
        let project = Project::init(temp.path(), "xx", None).unwrap();
        std::fs::create_dir(temp.path().join("started")).unwrap();
        std::fs::create_dir(temp.path().join("released")).unwrap();
        let script = temp.path().join("fetch.sh");
        std::fs::write(&script, format!("printf '%s' \"$$\" > '{0}/started/'\"$1\"\nwhile [ ! -f '{0}/released/'\"$1\" ]; do sleep 0.01; done\nprintf '{{\"id\":\"%s\",\"body\":\"ok\"}}' \"$1\"\n", temp.path().display())).unwrap();
        let command = format!("sh '{}'", script.display());
        (temp, project, Registry::default(), command)
    }

    #[test]
    fn prefetch_external_budget_is_shared_and_unstarted_refs_are_cached() {
        if isolated_test(
            "resolve::tests::prefetch_external_budget_is_shared_and_unstarted_refs_are_cached",
        ) {
            return;
        }
        let (temp, project, registry, command) = prefetch_fixture();
        let host = crate::config::HostConfig {
            headers: false,
            text_sizing: None,
            relay_identity: false,
            docs_schemes: [("stub".into(), command)].into(),
            blob_stores: std::collections::BTreeMap::new(),
            decay: Default::default(),
        };
        let mut resolver = Resolver::new(&project, &registry, &host);
        resolver.set_fetch_budget(Duration::from_millis(150));
        let refs: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|name| format!("stub:{name}"))
            .collect();
        let started = Instant::now();
        assert_eq!(resolver.prefetch_external(&refs).unwrap(), refs);
        assert!(started.elapsed() < Duration::from_secs(2));
        for reference in &refs {
            assert!(matches!(
                resolver.read(DocKind::Plan, reference).unwrap(),
                DocRead::Unavailable {
                    cause: UnavailableCause::BudgetExhausted,
                    ..
                }
            ));
        }
        let files: Vec<_> = std::fs::read_dir(temp.path().join("started"))
            .unwrap()
            .collect();
        assert_eq!(files.len(), 4);
        for entry in files {
            let pid = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            crate::doc_fetch::assert_not_running(pid.parse().expect("fixture wrote a PID"));
        }
    }

    #[test]
    fn prefetch_external_starts_at_most_four_then_refills() {
        if isolated_test("resolve::tests::prefetch_external_starts_at_most_four_then_refills") {
            return;
        }
        let (temp, project, registry, command) = prefetch_fixture();
        let root = temp.path().to_owned();
        let refs: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|name| format!("stub:{name}"))
            .collect();
        std::thread::scope(|scope| {
            let worker = scope.spawn(move || {
                let host = crate::config::HostConfig {
                    headers: false,
                    text_sizing: None,
                    relay_identity: false,
                    docs_schemes: [("stub".into(), command)].into(),
                    blob_stores: std::collections::BTreeMap::new(),
                    decay: Default::default(),
                };
                let mut resolver = Resolver::new(&project, &registry, &host);
                resolver.set_fetch_budget(Duration::from_secs(3));
                assert!(resolver.prefetch_external(&refs).unwrap().is_empty());
                for reference in refs {
                    assert_eq!(
                        resolver
                            .read(DocKind::Plan, &reference)
                            .unwrap()
                            .required()
                            .unwrap()
                            .body,
                        "ok"
                    );
                }
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while std::fs::read_dir(root.join("started")).unwrap().count() < 4 {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(std::fs::read_dir(root.join("started")).unwrap().count(), 4);
            std::fs::write(root.join("released/a"), "").unwrap();
            while !root.join("started/e").exists() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!root.join("started/f").exists());
            for name in ["b", "c", "d", "e", "f"] {
                std::fs::write(root.join("released").join(name), "").unwrap();
            }
            worker.join().unwrap();
        });
    }

    #[test]
    fn prefetch_external_alias_collision_preserves_available_body() {
        if isolated_test(
            "resolve::tests::prefetch_external_alias_collision_preserves_available_body",
        ) {
            return;
        }
        for (queued, alias_first) in [(true, true), (false, true), (false, false)] {
            let (temp, project, registry, _) = prefetch_fixture();
            let root = temp.path().to_owned();
            let script = root.join("fetch.sh");
            std::fs::write(&script, format!(
                "printf '%s' $$ > '{0}/started/'\"$1\"\nwhile [ ! -e '{0}/released/'\"$1\" ]; do sleep 0.01; done\ncase \"$1\" in old) printf '%s' '{{\"id\":\"new\",\"body\":\"### Task 1: one\\n\"}}' ;; new) exit 7 ;; *) printf '{{\"id\":\"%s\",\"body\":\"ok\"}}' \"$1\" ;; esac\n", root.display()
            )).unwrap();
            let names = if queued {
                vec!["old", "a", "b", "c", "new", "probe"]
            } else {
                vec!["old", "new", "a", "b", "probe"]
            };
            let refs: Vec<String> = names.iter().map(|name| format!("stub:{name}")).collect();
            std::thread::scope(|scope| {
                let command = format!("sh '{}'", script.display());
                let worker = scope.spawn(move || {
                    let host = crate::config::HostConfig {
                        headers: false,
                        text_sizing: None,
                        relay_identity: false,
                        docs_schemes: [("stub".into(), command)].into(),
                        blob_stores: std::collections::BTreeMap::new(),
                        decay: Default::default(),
                    };
                    let mut resolver = Resolver::new(&project, &registry, &host);
                    resolver.set_fetch_budget(Duration::from_secs(3));
                    assert!(resolver.prefetch_external(&refs).unwrap().is_empty());
                    for reference in ["stub:old", "stub:new"] {
                        assert!(
                            resolver.step_exists(reference, "Task 1: one").unwrap(),
                            "{reference}"
                        );
                    }
                    resolver.cache_doc(
                        "stub:new",
                        DocRead::Unavailable {
                            reference: "stub:new".into(),
                            cause: UnavailableCause::BudgetExhausted,
                        },
                    );
                    assert!(resolver.step_exists("stub:new", "Task 1: one").unwrap());
                });
                let deadline = Instant::now() + Duration::from_secs(2);
                while std::fs::read_dir(root.join("started")).unwrap().count() < 4 {
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(5));
                }
                let first = if alias_first { "old" } else { "new" };
                std::fs::write(root.join("released").join(first), "").unwrap();
                // A refill proves the first result has been cached by the resolver.
                while !root.join("started/probe").exists() {
                    if queued {
                        std::fs::write(root.join("released/new"), "").unwrap();
                    }
                    assert!(Instant::now() < deadline);
                    std::thread::sleep(Duration::from_millis(5));
                }
                for name in &names {
                    std::fs::write(root.join("released").join(name), "").unwrap();
                }
                worker.join().unwrap();
                if queued {
                    assert!(!root.join("started/new").exists());
                }
            });
        }
    }

    #[test]
    fn prefetch_external_missing_scheme_is_not_budget_exhaustion() {
        let (_, project, registry, _) = prefetch_fixture();
        let host = crate::config::HostConfig::default();
        let mut resolver = Resolver::new(&project, &registry, &host);
        resolver.set_fetch_budget(Duration::ZERO);
        assert!(
            resolver
                .prefetch_external(&["absent:x".into()])
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            resolver.read(DocKind::Plan, "absent:x").unwrap(),
            DocRead::Unavailable {
                cause: UnavailableCause::MissingScheme { .. },
                ..
            }
        ));
    }

    #[test]
    fn step_headings_match_only_the_task_n_convention() {
        let text = "# P\n### Task 1: one\n## Task 12: twelve\n### Notes on Task 3\n### Task x: no\nTask 4: not a heading\n";
        assert_eq!(step_headings(text), ["Task 1: one", "Task 12: twelve"]);
    }

    #[test]
    fn host_snapshot_survives_file_replacement() {
        if isolated_test("resolve::tests::host_snapshot_survives_file_replacement") {
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let project = Project::init(temp.path(), "xx", None).unwrap();
        let registry = Registry::default();
        let path = temp.path().join("host.toml");
        std::fs::write(&path, toml::to_string(&serde_json::json!({
            "output": {"headers": true},
            "docs": {"schemes": {"stub": "printf '%s' '{\"id\":\"doc\",\"body\":\"original\"}'; :"}}
        })).unwrap()).unwrap();
        let host = crate::config::HostConfig::load_from(&path).unwrap();
        std::fs::write(&path, "[output]\nheaders = false\n").unwrap();
        let resolver = Resolver::new(&project, &registry, &host);
        assert_eq!(
            resolver
                .read_external("stub:doc")
                .unwrap()
                .required()
                .unwrap()
                .body,
            "original"
        );
        assert!(host.headers);
    }
}
