use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::registry::Registry;
use crate::repo::{CONFIG_REL, Kind, Project};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// How a prefix reached the resolver, which decides the error kind when it cannot be
/// opened (docs/task-model.md): an id that cannot be followed is `unresolvable_id`; a prefix a
/// person typed is `config`. A registered project whose config disagrees with the
/// registry is `config` either way.
#[derive(Clone, Copy)]
pub enum Origin<'a> {
    Id(&'a TaskId),
    Prefix,
}

/// The config file exists and is a file. `try_exists` so a permission error surfaces
/// instead of reading as absent; `is_file` so a directory at that path is not mistaken
/// for a config. Every reachability test in the tool goes through this one function.
/// A root (or `tasks/` below it) that is a plain file holds no config either.
pub fn has_config(root: &Path) -> Result<bool> {
    let config = root.join(CONFIG_REL);
    match config.try_exists() {
        Ok(exists) => Ok(exists && config.is_file()),
        Err(error) if error.kind() == std::io::ErrorKind::NotADirectory => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Where `prefix`'s config lives on this host: the records directory `[records]` pairs it
/// with, else its registered root; `None` when it is not registered. `prefix` is the
/// canonical (live) prefix.
pub fn config_dir(registry: &Registry, prefix: &str) -> Option<PathBuf> {
    registry
        .records_dir(prefix)
        .or_else(|| registry.project_root(prefix))
        .map(Path::to_path_buf)
}

/// Opens the project registered as `prefix`, applying the checks every cross-project
/// path shares: registered, config present (in its `config_dir`), prefix agrees, and for
/// a paired prefix a detached config whose checkout is the registered root. A pairing
/// mismatch is a `config` error naming the `init --records --force` that repairs it
/// (docs/project-operations.md).
pub fn open_registered(registry: &Registry, prefix: &str, origin: Origin) -> Result<Project> {
    let project = open_registered_config(registry, prefix, origin)?;
    check_predecessor_pairing(registry, &project)?;
    Ok(project)
}

/// The same opener without predecessor pairing: `check` diagnoses that disagreement.
pub(crate) fn open_registered_config(
    registry: &Registry,
    prefix: &str,
    origin: Origin,
) -> Result<Project> {
    open_registered_config_with(registry, prefix, origin, Project::open)
}

/// `open_registered_config` through `open`, which reads the config directory's project:
/// `Project::open` to work on its records, or one of the read-only openers.
pub(crate) fn open_registered_config_with(
    registry: &Registry,
    prefix: &str,
    origin: Origin,
    open: fn(&Path) -> Result<Project>,
) -> Result<Project> {
    match open_registered_declared(registry, prefix, origin, open)? {
        Registered::Paired(project) => Ok(project),
        Registered::Mismatched(project) => Err(Error::Config(pairing_mismatch(
            registry.canonical_prefix(prefix),
            &project,
        ))),
    }
}

pub(crate) fn check_predecessor_pairing(registry: &Registry, project: &Project) -> Result<()> {
    if registry.predecessors.get(&project.prefix) != project.predecessor.as_ref()
        || project
            .predecessor
            .as_ref()
            .is_some_and(|p| registry.aliases.get(&p.successor_alias) != Some(&project.prefix))
    {
        let records = if project.kind == Kind::Detached {
            format!(
                " --records {}",
                project
                    .records
                    .parent()
                    .unwrap_or(&project.records)
                    .display()
            )
        } else {
            String::new()
        };
        return Err(Error::Config(format!(
            "predecessor configuration for {:?} disagrees with this host's registry; adopt both steps: `tasks rename <pred> <pred1> --adopt`, then `tasks rename <succ> <pred> --adopt`, or repair with `tasks init --prefix {}{records} --force` run in {}",
            project.prefix,
            project.prefix,
            project.root.display()
        )));
    }
    Ok(())
}

/// What `open_registered_declared` found for a registered prefix.
pub(crate) enum Registered {
    /// The config agrees with the registry.
    Paired(Project),
    /// A paired prefix whose detached config parses and declares another checkout than
    /// the registry's root: the state every host is in between the sync of a relocated
    /// checkout and its own re-point (docs/project-operations.md). The project is the config's,
    /// so its `root` and `checkout` are the declared checkout.
    Mismatched(Project),
}

/// The repair a pairing mismatch names: the records root is the records directory's
/// parent, and the command runs in the checkout the config declares.
fn pairing_mismatch(prefix: &str, project: &Project) -> String {
    let records_root = project.records.parent().unwrap_or(&project.records);
    format!(
        "registry pairs {prefix} with {}, whose config declares checkout {}; re-point it with \
         `tasks init --prefix {prefix} --records {} --force` run in {}",
        project.records.display(),
        project.root.display(),
        records_root.display(),
        project.root.display()
    )
}

/// `open_registered_config_with`, with a pairing mismatch returned as
/// `Registered::Mismatched` instead of an error; every other failure is the same.
pub(crate) fn open_registered_declared(
    registry: &Registry,
    prefix: &str,
    origin: Origin,
    open: fn(&Path) -> Result<Project>,
) -> Result<Registered> {
    let fail = |detail: String| match origin {
        Origin::Id(id) => Error::UnresolvableId(format!("{id}: {detail}")),
        Origin::Prefix => Error::Config(detail),
    };
    // A retired prefix is a name of the project, so it resolves like the live one. The
    // guard below then compares against the *canonical* prefix, so it keeps catching a
    // registry that points a name at the wrong root.
    let live = registry.canonical_prefix(prefix);
    crate::records_sync::route::check_prefix(live)?;
    let (Some(root), Some(dir)) = (registry.project_root(live), config_dir(registry, live)) else {
        return Err(fail(format!("no project registered as {prefix:?}")));
    };
    crate::records_sync::route::check_path(&dir)?;
    if !has_config(&dir)? {
        // Nothing at all at the config path of an existing root (a directory there is a
        // broken config, reported below).
        if registry.records_dir(live).is_none()
            && dir.is_dir()
            && !crate::rename::snapshot::present(&dir.join(CONFIG_REL))?
        {
            return Err(crate::link::records_unpaired(live, &dir));
        }
        // A paired prefix whose records directory exists without a config is repaired
        // by re-running the pairing command, which writes the missing config there; a
        // plain `init` in the records directory would create an in-tree project instead.
        let advice = if dir.is_dir() {
            match registry.records_dir(live) {
                Some(_) => {
                    let records_root = dir.parent().unwrap_or(&dir);
                    format!(
                        "re-pair it with `tasks init --prefix {live} --records {}` in the \
                         checkout, which writes the missing config there",
                        records_root.display()
                    )
                }
                None => "run `tasks init` there".into(),
            }
        } else if dir.exists() {
            "it is not a directory; repoint it with `tasks init --force` in the checkout".into()
        } else {
            "it is not on this machine; restore it, or repoint it with `tasks init --force` \
             in the checkout"
                .into()
        };
        return Err(fail(format!(
            "project {live:?} at {} has no {CONFIG_REL}; {advice}",
            dir.display()
        )));
    }
    let project = open(&dir)?;
    // A detached config reached through `[projects]` alone: the registry calls the records
    // directory the root, the config names another checkout, and `tasks root` and
    // `tasks projects` would disagree with every command run from the checkout.
    if registry.records_dir(live).is_none() && project.kind == Kind::Detached {
        let records_root = project.records.parent().unwrap_or(&project.records);
        return Err(Error::Config(format!(
            "registry maps {live} to {}, whose config is detached; pair it with `tasks init \
             --prefix {live} --records {} --force` from {} (the registry already names \
             {live}, so the re-point needs `--force`)",
            dir.display(),
            records_root.display(),
            project.root.display()
        )));
    }
    if project.prefix != live {
        return Err(Error::Config(format!(
            "registry maps {live:?} to {}, whose prefix is {:?}; fix the registry",
            dir.display(),
            project.prefix
        )));
    }
    if registry.records_dir(live).is_some() {
        if project.kind != Kind::Detached {
            return Err(Error::Config(format!(
                "registry pairs {live} with {}, whose config declares checkout {}; fix the \
                 registry or the config",
                dir.display(),
                project.root.display()
            )));
        }
        if crate::rename::root_identity(root)? != project.root {
            return Ok(Registered::Mismatched(project));
        }
    }
    Ok(Registered::Paired(project))
}

/// The first two of three conditions for reading a project: `prefix`'s `config_dir` exists and holds a
/// config. The third (a config that does not parse or disagrees with the key) surfaces
/// from `open_registered`, which every reachable project then goes through.
pub fn is_reachable(registry: &Registry, prefix: &str) -> Result<bool> {
    let Some(dir) = config_dir(registry, prefix) else {
        return Ok(false);
    };
    match crate::records_sync::route::check_prefix(prefix)
        .and_then(|()| crate::records_sync::route::check_path(&dir))
    {
        Err(Error::RecordsOnTitan) => return Ok(false),
        result => result?,
    }
    Ok(dir.try_exists()? && has_config(&dir)?)
}

/// Typed scope-opening warnings shared by wide reads (`to_string`) and `check`
/// (which emits structured findings).
pub(crate) enum ScopeWarning {
    RegistryEmpty,
    CurrentUnregistered(String),
    RecordsUnpaired(String),
    ProjectUnreachable {
        prefix: String,
        /// The directory reachability was tested in: the records directory a paired
        /// prefix keeps, else the registered root. Naming the code root for a detached
        /// project whose records are missing would send the reader to a checkout that
        /// cannot repair it.
        dir: PathBuf,
    },
}

impl std::fmt::Display for ScopeWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegistryEmpty => f.write_str("registry is empty"),
            Self::CurrentUnregistered(prefix) => {
                write!(f, "current project {prefix} is not registered")
            }
            Self::RecordsUnpaired(detail) => f.write_str(detail),
            Self::ProjectUnreachable { prefix, dir } => {
                write!(f, "project {prefix} at {} is unreachable", dir.display())
            }
        }
    }
}

fn registry_warnings_typed(registry: &Registry, cwd: &Path) -> Result<Vec<ScopeWarning>> {
    let mut warnings = Vec::new();
    if registry.projects.is_empty() {
        warnings.push(ScopeWarning::RegistryEmpty);
    }
    match Project::locate_with(registry, cwd) {
        Ok(current) if !registry.projects.contains_key(&current.prefix) => {
            warnings.push(ScopeWarning::CurrentUnregistered(current.prefix));
        }
        Ok(_) | Err(Error::NoProject(_)) => {}
        // Current contract (docs/task-model.md): only a registered root can be unpaired. A portfolio read does not
        // open the cwd's project, so it reports the remedy and carries on.
        Err(Error::RecordsUnpaired(detail)) => warnings.push(ScopeWarning::RecordsUnpaired(detail)),
        Err(error) => return Err(error),
    }
    Ok(warnings)
}

/// Reachability warning matching wide scope scans (`Scope::open_all` / `open_group`).
pub(crate) fn unreachable_warning(registry: &Registry, prefix: &str) -> String {
    ScopeWarning::ProjectUnreachable {
        prefix: prefix.to_owned(),
        dir: config_dir(registry, prefix).expect("a registered prefix has a config directory"),
    }
    .to_string()
}

/// The two warnings every registry-wide command shares: an empty registry, and a `cwd`
/// inside a project the registry does not know, which would otherwise vanish from its
/// own portfolio view. The only look at `cwd` a wide command takes, and read-only.
pub fn registry_warnings(registry: &Registry, cwd: &Path) -> Result<Vec<String>> {
    Ok(registry_warnings_typed(registry, cwd)?
        .into_iter()
        .map(|w| w.to_string())
        .collect())
}

/// What a read command looks at: one project, or a selection from the registry.
pub enum Scope {
    Local(Box<Project>),
    /// `projects` are the reachable ones among `members`, opened. `members` is what was
    /// asked for: every registered prefix, a group's members, or an explicit list.
    /// Warnings about absent projects name `members` only.
    All {
        projects: Vec<Project>,
        members: Vec<String>,
        group: Option<String>,
    },
}

impl Scope {
    /// Every registered project that is reachable, in registry (prefix) order, plus the
    /// warnings the walk produced. Never locates a local project; the only look at `cwd`
    /// is to warn when it lies inside a project the registry does not know.
    pub fn open_all(registry: &Registry, cwd: &Path) -> Result<(Scope, Vec<String>)> {
        let members = registry.projects.keys().cloned().collect();
        Self::open_members(registry, cwd, members, None, false)
    }

    /// Every reachable registered project for `tasks check`, skipping predecessor-pairing
    /// failure at open so `check` reports `predecessor_registry_mismatch` as a finding.
    pub(crate) fn open_all_for_check(
        registry: &Registry,
        cwd: &Path,
    ) -> Result<(Scope, Vec<ScopeWarning>)> {
        let members = registry.projects.keys().cloned().collect();
        Self::open_members_typed(registry, cwd, members, None, false, false)
    }

    /// Every reachable registered project, retired ones included. Only an inventory that
    /// must see history in projects that are over (`move`'s inbound dependents, see
    /// docs/project-operations.md) reads this; wide reads use `open_all`.
    pub fn open_all_with_retired(registry: &Registry, cwd: &Path) -> Result<(Scope, Vec<String>)> {
        let members = registry.projects.keys().cloned().collect();
        Self::open_members(registry, cwd, members, None, true)
    }

    /// `--group <name>`: the group's members, walked as `open_all` walks the registry.
    /// A member that is unreachable is a warning, as it is under `--all-projects`. An
    /// undeclared name is `unknown_group`.
    pub fn open_group(registry: &Registry, cwd: &Path, name: &str) -> Result<(Scope, Vec<String>)> {
        let members = registry.group(name)?.to_vec();
        Self::open_members(registry, cwd, members, Some(name.to_string()), false)
    }

    /// `--group <name>` for `tasks check`, with typed scope warnings and check-mode open.
    pub(crate) fn open_group_for_check(
        registry: &Registry,
        cwd: &Path,
        name: &str,
    ) -> Result<(Scope, Vec<ScopeWarning>)> {
        let members = registry.group(name)?.to_vec();
        Self::open_members_typed(registry, cwd, members, Some(name.to_string()), false, false)
    }

    /// Search a list of registered prefixes using the same scan as a project group.
    pub(crate) fn open_selected(
        registry: &Registry,
        cwd: &Path,
        prefixes: &str,
    ) -> Result<(Scope, Vec<String>)> {
        let mut members = BTreeSet::new();
        for prefix in prefixes.split(',').map(str::trim) {
            if prefix.is_empty() {
                return Err(Error::Validation(
                    "--projects requires a nonempty prefix between commas".into(),
                ));
            }
            let canonical = registry.canonical_prefix(prefix);
            crate::records_sync::route::check_prefix(canonical)?;
            if !registry.projects.contains_key(canonical) {
                return Err(Error::Config(format!(
                    "no project registered as {prefix:?}"
                )));
            }
            members.insert(canonical.to_owned());
        }
        Self::open_members(registry, cwd, members.into_iter().collect(), None, false)
    }

    fn open_members(
        registry: &Registry,
        cwd: &Path,
        members: Vec<String>,
        group: Option<String>,
        keep_retired: bool,
    ) -> Result<(Scope, Vec<String>)> {
        let (scope, warnings) =
            Self::open_members_typed(registry, cwd, members, group, keep_retired, true)?;
        Ok((scope, warnings.into_iter().map(|w| w.to_string()).collect()))
    }

    fn open_members_typed(
        registry: &Registry,
        cwd: &Path,
        members: Vec<String>,
        group: Option<String>,
        keep_retired: bool,
        check_predecessor: bool,
    ) -> Result<(Scope, Vec<ScopeWarning>)> {
        let mut warnings = registry_warnings_typed(registry, cwd)?;
        let mut projects = Vec::new();
        let mut retired = Vec::new();
        for (prefix, _) in registry
            .projects
            .iter()
            .filter(|(prefix, _)| members.contains(prefix))
        {
            if !is_reachable(registry, prefix)? {
                warnings.push(ScopeWarning::ProjectUnreachable {
                    prefix: prefix.clone(),
                    dir: config_dir(registry, prefix)
                        .expect("a registered prefix has a config directory"),
                });
                continue;
            }
            let project = if check_predecessor {
                open_registered(registry, prefix, Origin::Prefix)?
            } else {
                open_registered_config(registry, prefix, Origin::Prefix)?
            };
            // A retired project is over (docs/project-operations.md): wide reads leave it out
            // without a warning, so it leaves `members` too, which the warnings about
            // absent projects read; `--project` still reads it.
            if project.retired.is_some() && !keep_retired {
                retired.push(prefix.clone());
            } else {
                projects.push(project);
            }
        }
        let members = members
            .into_iter()
            .filter(|prefix| !retired.contains(prefix))
            .collect();
        Ok((
            Scope::All {
                projects,
                members,
                group,
            },
            warnings,
        ))
    }

    pub fn projects(&self) -> &[Project] {
        match self {
            Scope::Local(project) => std::slice::from_ref(project.as_ref()),
            Scope::All { projects, .. } => projects,
        }
    }

    /// The group named on the command line, under `--group`.
    pub fn group(&self) -> Option<&str> {
        match self {
            Scope::All { group, .. } => group.as_deref(),
            Scope::Local(_) => None,
        }
    }

    pub fn prefixes(&self) -> Vec<String> {
        self.projects()
            .iter()
            .map(|project| project.prefix.clone())
            .collect()
    }

    /// Canonical prefixes requested by this scope that were unreachable when opened.
    pub fn unavailable_members(&self) -> Vec<String> {
        match self {
            Scope::Local(_) => Vec::new(),
            Scope::All {
                projects, members, ..
            } => {
                let reachable: std::collections::BTreeSet<&str> =
                    projects.iter().map(|p| p.prefix.as_str()).collect();
                let mut missing: Vec<String> = members
                    .iter()
                    .filter(|m| !reachable.contains(m.as_str()))
                    .cloned()
                    .collect();
                missing.sort();
                missing.dedup();
                missing
            }
        }
    }

    /// Narrow a multi-project scope to a subset of its already-opened reachable projects.
    /// Excluded reachable prefixes leave `members` too so `unavailable_members` keeps
    /// reporting only genuinely unreachable projects from the requested scope.
    pub(crate) fn retain_projects(&mut self, keep: &BTreeSet<String>) {
        if let Scope::All {
            projects, members, ..
        } = self
        {
            let excluded: BTreeSet<String> = projects
                .iter()
                .filter(|project| !keep.contains(&project.prefix))
                .map(|project| project.prefix.clone())
                .collect();
            projects.retain(|project| keep.contains(&project.prefix));
            members.retain(|prefix| !excluded.contains(prefix));
        }
    }

    /// The union of every project's supported tasks plus intact future-format envelopes.
    pub fn scan_mixed(&self) -> Result<(Vec<Task>, Vec<crate::entries::FutureRecord>)> {
        let mut all = Vec::new();
        let mut unsupported = Vec::new();
        let qualify = matches!(self, Scope::All { .. });
        for project in self.projects() {
            let mixed = project.scan_mixed().map_err(|error| {
                if qualify {
                    error.in_project(&project.prefix)
                } else {
                    error
                }
            })?;
            all.extend(mixed.tasks);
            unsupported.extend(mixed.unsupported);
        }
        Ok((all, unsupported))
    }

    /// One scan per project, for commands that group by project (`tree`), carrying intact
    /// future-format envelopes separately.
    #[allow(clippy::type_complexity)]
    pub fn scan_each_mixed(
        &self,
    ) -> Result<(
        Vec<(&Project, Vec<Task>)>,
        Vec<crate::entries::FutureRecord>,
    )> {
        let qualify = matches!(self, Scope::All { .. });
        let mut per_project = Vec::new();
        let mut unsupported = Vec::new();
        for project in self.projects() {
            let mixed = project.scan_mixed().map_err(|error| {
                if qualify {
                    error.in_project(&project.prefix)
                } else {
                    error
                }
            })?;
            per_project.push((project, mixed.tasks));
            unsupported.extend(mixed.unsupported);
        }
        Ok((per_project, unsupported))
    }

    /// The union of every project's tasks, projects in scope order.
    pub fn scan(&self) -> Result<Vec<Task>> {
        let mut all = Vec::new();
        let qualify = matches!(self, Scope::All { .. });
        for project in self.projects() {
            let tasks = project.scan().map_err(|error| {
                if qualify {
                    error.in_project(&project.prefix)
                } else {
                    error
                }
            })?;
            all.extend(tasks);
        }
        Ok(all)
    }

    /// One scan per project, for commands that group by project (`tree`).
    pub fn scan_each(&self) -> Result<Vec<(&Project, Vec<Task>)>> {
        let qualify = matches!(self, Scope::All { .. });
        self.projects()
            .iter()
            .map(|project| {
                let tasks = project.scan().map_err(|error| {
                    if qualify {
                        error.in_project(&project.prefix)
                    } else {
                        error
                    }
                })?;
                Ok((project, tasks))
            })
            .collect()
    }

    /// Resolve a canonical ID from this scope or its registered project.
    pub fn resolve_canonical_task(&self, registry: &Registry, id: &TaskId) -> Result<Option<Task>> {
        match self
            .projects()
            .iter()
            .find(|project| project.prefix == id.prefix)
        {
            Some(project) => crate::resolve::read_present(project, id),
            None => crate::resolve::resolve_registered_canonical(registry, id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry_with(prefix: &str, root: &Path) -> Registry {
        let mut registry = Registry::default();
        registry.register(prefix, root).unwrap();
        registry
    }

    fn write_config(root: &Path, prefix: &str) {
        std::fs::create_dir_all(root.join("tasks")).unwrap();
        std::fs::write(root.join(CONFIG_REL), format!("prefix = \"{prefix}\"\n")).unwrap();
    }

    #[test]
    fn unregistered_prefix_kind_follows_origin() {
        let registry = Registry::default();
        let id = TaskId::parse("sci-000001").unwrap();
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Id(&id)),
            Err(Error::UnresolvableId(_))
        ));
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Prefix),
            Err(Error::Config(_))
        ));
    }

    /// Current contract (docs/project-operations.md): an existing root with no config and no `[records]` row
    /// is `records_unpaired` whatever the origin, never "run `tasks init` there" alone.
    #[test]
    fn missing_config_is_records_unpaired_whatever_the_origin() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry_with("sci", dir.path());
        let id = TaskId::parse("sci-000001").unwrap();
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Id(&id)),
            Err(Error::RecordsUnpaired(_))
        ));
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Prefix),
            Err(Error::RecordsUnpaired(_))
        ));
    }

    #[test]
    fn prefix_mismatch_is_config_whatever_the_origin() {
        let dir = tempfile::tempdir().unwrap();
        write_config(dir.path(), "fam");
        let registry = registry_with("sci", dir.path());
        let id = TaskId::parse("sci-000001").unwrap();
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Id(&id)),
            Err(Error::Config(_))
        ));
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Prefix),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn opens_a_matching_project() {
        let dir = tempfile::tempdir().unwrap();
        write_config(dir.path(), "sci");
        let registry = registry_with("sci", dir.path());
        let project = open_registered(&registry, "sci", Origin::Prefix).unwrap();
        assert_eq!(project.prefix, "sci");
        assert_eq!(project.root, dir.path().canonicalize().unwrap());
    }

    #[test]
    fn open_all_skips_unreachable_and_errors_on_malformed() {
        let good = tempfile::tempdir().unwrap();
        write_config(good.path(), "sci");
        let gone = tempfile::tempdir().unwrap();
        let mut registry = registry_with("sci", good.path());
        registry.register("fam", gone.path()).unwrap();
        let (scope, warnings) = Scope::open_all(&registry, gone.path()).unwrap();
        assert_eq!(scope.prefixes(), ["sci"]);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].starts_with("project fam at "), "{warnings:?}");

        std::fs::create_dir_all(gone.path().join("tasks")).unwrap();
        std::fs::write(gone.path().join(CONFIG_REL), "not toml = [").unwrap();
        assert!(matches!(
            Scope::open_all(&registry, gone.path()),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn scope_and_dependency_resolution_share_config_rules() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(CONFIG_REL)).unwrap();
        let registry = registry_with("sci", dir.path());
        let id = TaskId::parse("sci-000001").unwrap();
        assert!(!is_reachable(&registry, "sci").unwrap());
        assert!(
            crate::resolve::resolve_registered_canonical(&registry, &id)
                .unwrap()
                .is_none(),
            "dependency resolution treats a non-file config as unreachable"
        );
        let (scope, warnings) = Scope::open_all(&registry, dir.path()).unwrap();
        assert!(scope.projects().is_empty());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(matches!(
            open_registered(&registry, "sci", Origin::Prefix),
            Err(Error::Config(_))
        ));

        std::fs::remove_dir_all(dir.path().join(CONFIG_REL)).unwrap();
        write_config(dir.path(), "zzz");
        assert!(matches!(
            crate::resolve::resolve_registered_canonical(&registry, &id),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn open_all_warns_on_empty_registry_and_unregistered_cwd() {
        let registry = Registry::default();
        let nowhere = tempfile::tempdir().unwrap();
        let (_, warnings) = Scope::open_all(&registry, nowhere.path()).unwrap();
        assert_eq!(warnings, ["registry is empty"]);

        let lone = tempfile::tempdir().unwrap();
        write_config(lone.path(), "lon");
        let (_, warnings) = Scope::open_all(&registry, lone.path()).unwrap();
        assert_eq!(
            warnings,
            ["registry is empty", "current project lon is not registered"]
        );
    }

    #[test]
    fn open_group_opens_and_warns_about_members_only() {
        let sci = tempfile::tempdir().unwrap();
        write_config(sci.path(), "sci");
        let gone = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let mut registry = registry_with("sci", sci.path());
        registry.register("fam", gone.path()).unwrap();
        registry.register("ops", other.path()).unwrap();
        registry
            .set_group("vf", &["sci".into(), "fam".into()])
            .unwrap();
        let (scope, warnings) = Scope::open_group(&registry, sci.path(), "vf").unwrap();
        assert_eq!(scope.prefixes(), ["sci"]);
        assert_eq!(scope.group(), Some("vf"));
        assert_eq!(
            warnings.len(),
            1,
            "ops is unreachable but not asked for: {warnings:?}"
        );
        assert!(warnings[0].starts_with("project fam at "), "{warnings:?}");
        assert!(matches!(
            Scope::open_group(&registry, sci.path(), "nope"),
            Err(Error::UnknownGroup(_))
        ));
        let (all, _) = Scope::open_all(&registry, sci.path()).unwrap();
        assert_eq!(all.group(), None);

        let lon = tempfile::tempdir().unwrap();
        write_config(lon.path(), "lon");
        let moved = tempfile::tempdir().unwrap();
        registry.register("lon", lon.path()).unwrap();
        registry.records.insert("lon".into(), moved.path().into());
        assert!(matches!(
            Scope::open_group(&registry, lon.path(), "vf"),
            Err(Error::RecordsMoved(_))
        ));
    }

    #[test]
    fn retain_projects_narrows_opened_projects_without_marking_excluded_unavailable() {
        let aa = tempfile::tempdir().unwrap();
        let bb = tempfile::tempdir().unwrap();
        let gone = tempfile::tempdir().unwrap();
        write_config(aa.path(), "aa");
        write_config(bb.path(), "bb");
        let mut registry = registry_with("aa", aa.path());
        registry.register("bb", bb.path()).unwrap();
        registry.register("gone", gone.path()).unwrap();
        let (mut scope, _) = Scope::open_all(&registry, aa.path()).unwrap();
        assert_eq!(scope.prefixes(), ["aa", "bb"]);
        assert_eq!(scope.unavailable_members(), ["gone"]);

        scope.retain_projects(&BTreeSet::from(["aa".to_string()]));
        assert_eq!(scope.prefixes(), ["aa"]);
        assert_eq!(scope.unavailable_members(), ["gone"]);
    }
}
