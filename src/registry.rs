use crate::error::{Error, Result};
use crate::model::TaskId;
pub use crate::repo::Predecessor;
use crate::repo::atomic_write;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub projects: BTreeMap<String, PathBuf>,
    /// Retired prefix -> the live prefix it now resolves to. Never chains: every target is
    /// a live prefix, enforced on load, so resolution is always one hop.
    #[serde(default)]
    pub aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub predecessors: BTreeMap<String, Predecessor>,
    #[serde(skip)]
    pub displaced: BTreeMap<(String, String), String>,
    /// Live prefix -> the records directory of a detached project, absolute: the
    /// directory holding its `tasks/.config.toml`, not the records root. Every key is a
    /// live prefix, enforced on load. Not written when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub records: BTreeMap<String, PathBuf>,
    /// Group name -> member prefixes, each a live prefix, sorted and distinct
    /// (docs/user-guide.md). Host-local like the rest
    /// of the registry. Not written when empty, so a registry without groups keeps its
    /// shape on save.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub groups: BTreeMap<String, Vec<String>>,
    /// Live prefix -> where the project has lived on this host
    /// (docs/project-operations.md). Not written when empty.
    #[serde(
        default,
        skip_serializing_if = "locations_empty",
        serialize_with = "serialize_locations"
    )]
    pub locations: BTreeMap<String, crate::locations::Locations>,
}

fn locations_empty(locations: &BTreeMap<String, crate::locations::Locations>) -> bool {
    locations
        .values()
        .all(crate::locations::Locations::is_empty)
}

fn serialize_locations<S: serde::Serializer>(
    locations: &BTreeMap<String, crate::locations::Locations>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::Serialize;
    locations
        .iter()
        .filter(|(_, history)| !history.is_empty())
        .collect::<BTreeMap<_, _>>()
        .serialize(serializer)
}

/// What `unregister` removed with the project.
#[derive(Debug, PartialEq)]
pub struct Unregistered {
    pub root: PathBuf,
    /// Retired prefixes that resolved to the project.
    pub aliases: Vec<String>,
    /// Groups the project was the last member of, deleted with it.
    pub emptied_groups: Vec<String>,
}

impl Registry {
    pub fn path() -> Result<PathBuf> {
        if let Some(config_home) = std::env::var_os("XDG_CONFIG_HOME") {
            return Ok(PathBuf::from(config_home).join("tasks/projects.toml"));
        }
        if let Some(home) = std::env::var_os("HOME") {
            return Ok(PathBuf::from(home).join(".config/tasks/projects.toml"));
        }
        Err(Error::Config(
            "neither XDG_CONFIG_HOME nor HOME is set".into(),
        ))
    }

    /// Serialize the full read-modify-write; atomic replacement alone can lose updates.
    pub fn lock() -> Result<crate::claims::MutationLock> {
        crate::claims::MutationLock::acquire_at(&Self::path()?.with_file_name("projects.lock"))
    }

    pub fn load() -> Result<Registry> {
        Self::load_from(&Self::path()?)
    }

    pub fn load_from(path: &Path) -> Result<Registry> {
        Self::load_with_home(path, std::env::var_os("HOME"))
    }

    /// `load_from` with the home directory that expands a leading `~/` passed in, so
    /// tests never mutate the process-wide `HOME`.
    fn load_with_home(path: &Path, home: Option<OsString>) -> Result<Registry> {
        // Only an absent registry is empty. `exists` is false when an ancestor is
        // unreadable too, which would read a permission error as "no projects".
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Registry::default());
            }
            Err(error) => return Err(error.into()),
        };
        let mut registry: Registry = toml::from_str(&text)
            .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?;
        let expand = |what: &str, prefix: &str, path: &mut PathBuf| -> Result<()> {
            if let Some(rest) = path.to_str().and_then(|path| path.strip_prefix("~/")) {
                let home = home.as_ref().ok_or_else(|| {
                    Error::Config(format!("{what} {prefix} uses ~ but HOME is not set"))
                })?;
                *path = PathBuf::from(home).join(rest);
            }
            Ok(())
        };
        for (prefix, root) in &mut registry.projects {
            expand("project", prefix, root)?;
        }
        for (prefix, dir) in &mut registry.records {
            if let Some(target) = registry.aliases.get(prefix) {
                return Err(Error::Config(format!(
                    "{}: [records] names {prefix:?}, an alias of {target:?}; pair the live \
                     prefix instead",
                    path.display()
                )));
            }
            if !registry.projects.contains_key(prefix) {
                return Err(Error::Config(format!(
                    "{}: [records] names unregistered prefix {prefix:?}",
                    path.display()
                )));
            }
            if !records_dir_matches_prefix(dir, prefix) {
                return Err(Error::Config(format!(
                    "{}: [records] {prefix:?} names {}, whose name is not {prefix:?}; a \
                     pairing is <records-root>/<prefix>",
                    path.display(),
                    dir.display()
                )));
            }
            expand("records of", prefix, dir)?;
        }
        for (alias, target) in &registry.aliases {
            if registry.projects.contains_key(alias) {
                return Err(Error::Config(format!(
                    "{}: alias {alias:?} collides with a live prefix",
                    path.display()
                )));
            }
            if !registry.projects.contains_key(target) {
                return Err(Error::Config(format!(
                    "{}: alias {alias:?} targets {target:?}, which is not a registered project",
                    path.display()
                )));
            }
        }
        for (name, members) in &registry.groups {
            if let Some(problem) = registry.group_name_problem(name) {
                return Err(Error::Config(format!("{}: {problem}", path.display())));
            }
            if members.is_empty() {
                return Err(Error::Config(format!(
                    "{}: group {name:?} has no members",
                    path.display()
                )));
            }
            if let Some(member) = members
                .iter()
                .find(|member| !registry.projects.contains_key(*member))
            {
                return Err(Error::Config(format!(
                    "{}: group {name:?} names {member:?}, which is not a registered project; \
                     edit [groups] in this file",
                    path.display()
                )));
            }
        }

        for (prefix, history) in &registry.locations {
            if !registry.projects.contains_key(prefix) {
                return Err(Error::Config(format!(
                    "{}: [locations] names {prefix:?}, which is not a registered project; \
                     edit [locations] in this file",
                    path.display()
                )));
            }
            if let Some(problem) = history.problem() {
                return Err(Error::Config(format!(
                    "{}: locations of {prefix:?}: {problem}",
                    path.display()
                )));
            }
        }
        registry.rebuild_displaced()?;
        Ok(registry)
    }

    pub fn set_predecessor(&mut self, live: &str, pred: Option<Predecessor>) -> Result<()> {
        let mut proposed = self.clone();
        match pred {
            Some(pred) => {
                pred.validate(live)?;
                let alias = &pred.successor_alias;
                if proposed.projects.contains_key(alias)
                    || proposed.groups.contains_key(alias)
                    || proposed
                        .aliases
                        .get(alias)
                        .is_some_and(|target| target != live)
                    || proposed.predecessors.iter().any(|(owner, p)| {
                        owner != live && (p.prefix == *alias || p.successor_alias == *alias)
                    })
                {
                    return Err(Error::Config(format!(
                        "successor alias {alias:?} conflicts with another project, group, alias or predecessor owner"
                    )));
                }
                proposed.aliases.insert(alias.clone(), live.into());
                proposed.predecessors.insert(live.into(), pred);
            }
            None => {
                proposed.predecessors.remove(live);
            }
        }
        proposed.rebuild_displaced()?;
        *self = proposed;
        Ok(())
    }

    fn rebuild_displaced(&mut self) -> Result<()> {
        let mut displaced = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut aliases = BTreeSet::new();
        for (live, pred) in &self.predecessors {
            pred.validate(live)?;
            if !self.projects.contains_key(live)
                || self.aliases.contains_key(&pred.prefix)
                || !seen.insert(&pred.prefix)
                || !aliases.insert(&pred.successor_alias)
                || self
                    .predecessors
                    .values()
                    .any(|other| other.prefix == pred.successor_alias)
            {
                return Err(Error::Config(format!(
                    "invalid predecessor {:?} for {live:?}: live key must be registered, predecessor must not be an alias or shared",
                    pred.prefix
                )));
            }
            for suffix in &pred.suffixes {
                displaced.insert((live.clone(), suffix.clone()), pred.prefix.clone());
            }
        }
        self.displaced = displaced;
        Ok(())
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path()?)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        for (prefix, dir) in &self.records {
            if !records_dir_matches_prefix(dir, prefix) {
                return Err(Error::Config(format!(
                    "[records] {prefix:?} names {}, whose name is not {prefix:?}; a pairing is \
                     <records-root>/<prefix>",
                    dir.display()
                )));
            }
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        atomic_write(
            path,
            toml::to_string(self)
                .expect("registry serializes")
                .as_bytes(),
        )
    }

    /// Claims `prefix` for `root`. A prefix already pointing somewhere else is a conflict,
    /// never a silent takeover; the message names both ways out.
    pub fn register(&mut self, prefix: &str, root: &Path) -> Result<()> {
        self.refuse_group_name(prefix)?;
        if let Some(target) = self.aliases.get(prefix) {
            return Err(Error::Config(format!(
                "prefix {prefix:?} is retired; it resolves to {target:?}"
            )));
        }
        if let Some(existing) = self.projects.get(prefix)
            && existing != root
        {
            return Err(Error::Config(format!(
                "prefix {prefix:?} is already registered to {}; re-point it with \
                 `tasks init --prefix {prefix} --force`, or drop it with \
                 `tasks unregister {prefix}`",
                existing.display()
            )));
        }
        self.projects.insert(prefix.into(), root.into());
        Ok(())
    }

    /// Points `prefix` at `root` whatever it pointed at before, returning the displaced
    /// root when that changed anything. The deliberate override behind `init --force`.
    pub fn repoint(&mut self, prefix: &str, root: &Path) -> Result<Option<PathBuf>> {
        self.refuse_group_name(prefix)?;
        if let Some(target) = self.aliases.get(prefix) {
            return Err(Error::Config(format!(
                "prefix {prefix:?} is retired; it resolves to {target:?}"
            )));
        }
        Ok(match self.projects.insert(prefix.into(), root.into()) {
            Some(previous) if previous != root => Some(previous),
            _ => None,
        })
    }

    /// Removes a project, every alias that targeted it, and its membership in every group.
    /// A group it leaves empty is deleted with it and reported. Leaving an alias or a
    /// member behind would break the load invariants and fail every later command. Once
    /// the project is gone its ids cannot resolve anyway, alias or not.
    pub fn unregister(&mut self, prefix: &str) -> Result<Unregistered> {
        if let Some(target) = self.aliases.get(prefix) {
            return Err(Error::Config(format!(
                "{prefix:?} is a retired prefix of {target:?}; unregister {target:?} to remove the project"
            )));
        }
        let root = self
            .projects
            .remove(prefix)
            .ok_or_else(|| Error::Config(format!("no project registered as {prefix:?}")))?;
        let aliases: Vec<String> = self
            .aliases
            .iter()
            .filter(|(_, target)| target.as_str() == prefix)
            .map(|(alias, _)| alias.clone())
            .collect();
        for alias in &aliases {
            self.aliases.remove(alias);
        }
        let mut emptied_groups = Vec::new();
        self.groups.retain(|name, members| {
            members.retain(|member| member != prefix);
            if members.is_empty() {
                emptied_groups.push(name.clone());
            }
            !members.is_empty()
        });
        self.locations.remove(prefix);
        self.records.remove(prefix);
        self.predecessors.remove(prefix);
        self.rebuild_displaced()?;
        Ok(Unregistered {
            root,
            aliases,
            emptied_groups,
        })
    }

    pub(crate) fn check_rename_bound(&self, source: &str) -> Result<()> {
        if self.predecessors.contains_key(source)
            || self.predecessors.values().any(|p| p.prefix == source)
        {
            return Err(Error::Validation(format!(
                "{source} participates in a predecessor handoff; later generation renames or unretire are unsupported because historical ID routing must be preserved"
            )));
        }
        Ok(())
    }

    /// Move the live key and flatten every retired name directly to the new key.
    pub fn rename(&mut self, source: &str, target: &str) -> Result<()> {
        self.rename_with_predecessor(source, target, None)
    }

    pub fn rename_with_predecessor(
        &mut self,
        source: &str,
        target: &str,
        predecessor: Option<Predecessor>,
    ) -> Result<()> {
        let mut proposed = self.clone();
        proposed.check_rename_bound(source)?;
        let handoff = predecessor
            .as_ref()
            .is_some_and(|p| proposed.aliases.get(target) == Some(&p.prefix));
        if !crate::model::is_valid_prefix(target) || (proposed.is_taken(target) && !handoff) {
            return Err(Error::Config(format!(
                "target prefix {target:?} is invalid or taken"
            )));
        }
        let root = proposed
            .projects
            .remove(source)
            .ok_or_else(|| Error::Config(format!("no project registered as {source:?}")))?;
        if handoff {
            proposed.aliases.remove(target);
        }
        proposed.projects.insert(target.into(), root);
        for live in proposed.aliases.values_mut() {
            if live == source {
                *live = target.into();
            }
        }
        proposed.retarget_groups(source, target);
        if let Some(history) = proposed.locations.remove(source) {
            proposed.locations.insert(target.into(), history);
        }
        proposed.move_records(source, target);

        proposed.aliases.insert(source.into(), target.into());
        proposed.set_predecessor(target, predecessor)?;
        *self = proposed;
        Ok(())
    }

    /// Adopt a checkout that already has `target` in its synced files.
    pub fn adopt(
        &mut self,
        source: &str,
        target: &str,
        root: &Path,
        predecessor: Option<Predecessor>,
    ) -> Result<crate::locations::Displaced> {
        let mut proposed = self.clone();
        proposed.check_rename_bound(source)?;
        if source == target || !crate::model::is_valid_prefix(target) {
            return Err(Error::Config(format!("invalid adoption target {target:?}")));
        }
        if !proposed.projects.contains_key(source) {
            return Err(Error::Config(format!(
                "no project registered as {source:?}"
            )));
        }
        if proposed.aliases.contains_key(target)
            && !predecessor
                .as_ref()
                .is_some_and(|p| proposed.aliases.get(target) == Some(&p.prefix))
        {
            return Err(Error::Config(format!(
                "target prefix {target:?} is retired"
            )));
        }
        if proposed.groups.contains_key(target) {
            return Err(Error::Config(format!(
                "target prefix {target:?} is the name of a group; remove it with \
                 `tasks group rm {target}` first"
            )));
        }
        let root = crate::rename::root_identity(root)?;
        for (prefix, registered) in &proposed.projects {
            if prefix == source {
                continue;
            }
            let same_root = crate::rename::root_identity(registered)? == root;
            if prefix == target && !same_root || prefix != target && same_root {
                return Err(Error::Config(format!(
                    "project {prefix:?} is registered at conflicting root {}",
                    registered.display()
                )));
            }
        }
        let previous = proposed.projects[source].clone();
        let history = proposed.locations.get(source).cloned().unwrap_or_default();
        if proposed.projects.contains_key(target) {
            proposed.projects.remove(source);
            for live in proposed.aliases.values_mut() {
                if live == source {
                    *live = target.into();
                }
            }
            proposed.retarget_groups(source, target);
            proposed.move_records(source, target);
            proposed.aliases.insert(source.into(), target.into());
        } else {
            proposed.rename_with_predecessor(source, target, predecessor.clone())?;
        }
        proposed.set_predecessor(target, predecessor)?;
        proposed.repoint(target, &root)?;
        // In the rename branch the source's table already moved to the target, and the
        // merge collapses its own pairs. In the registered-target branch it joins the
        // target's. The source's storage record leaves with `Displaced`, never
        // as the target's record.
        proposed.locations.remove(source);
        let storage = history.storage.clone();
        let merged = proposed
            .locations
            .remove(target)
            .unwrap_or_default()
            .merge(history);
        if !merged.is_empty() {
            proposed.locations.insert(target.into(), merged);
        }
        *self = proposed;
        Ok(crate::locations::Displaced {
            root: previous,
            storage,
        })
    }

    /// `root` with `prefix`'s current storage record: what `init --force` passes to
    /// `note_root_change` for the root it re-pointed away from.
    pub fn displaced(&self, prefix: &str, root: PathBuf) -> crate::locations::Displaced {
        crate::locations::Displaced {
            root,
            storage: self.locations.get(prefix).and_then(|h| h.storage.clone()),
        }
    }

    /// Records `prefix`'s location history after a command wrote its entry (docs/task-model.md).
    /// `previous` is the root it was registered at before, with that root's storage
    /// record, when the command may have moved it. A different root joins `former` with
    /// its storage: the live link if it still resolves, else `previous.storage`. Then the
    /// record is refreshed from the current root; it never describes another root.
    /// Returns warnings.
    pub fn note_root_change(
        &mut self,
        prefix: &str,
        previous: Option<crate::locations::Displaced>,
        today: &str,
    ) -> Result<Vec<String>> {
        use crate::locations::{Former, StorageState, storage_state};
        let root = self
            .projects
            .get(prefix)
            .cloned()
            .ok_or_else(|| Error::Config(format!("no project registered as {prefix:?}")))?;
        let mut warnings = Vec::new();
        let mut history = self.locations.remove(prefix).unwrap_or_default();
        let mut root_changed = false;
        if let Some(displaced) = previous {
            let previous = crate::rename::root_identity(&displaced.root)?;
            if previous != crate::rename::root_identity(&root)? {
                root_changed = true;
                let storage = match storage_state(&previous)? {
                    StorageState::Link(real) => Some(real),
                    StorageState::InTree | StorageState::Dangling | StorageState::Absent => {
                        displaced.storage
                    }
                };
                if storage.is_none() {
                    warnings.push(format!(
                        "former root {} of {prefix} has no known worktree storage; paths under \
                         its storage will not resolve (spec §2.3)",
                        previous.display()
                    ));
                }
                history.push_former(Former {
                    root: previous,
                    storage,
                    until: today.into(),
                });
            }
        }
        match storage_state(&root)? {
            StorageState::Link(real) => history.storage = Some(real),
            StorageState::InTree | StorageState::Absent => history.storage = None,
            StorageState::Dangling => {
                if root_changed {
                    history.storage = None;
                }
                warnings.push(format!(
                    "{}/.worktrees points at missing storage; the storage record for {prefix} is {}",
                    root.display(),
                    if root_changed { "empty until a later init --force there" } else { "unchanged" }
                ));
            }
        }
        if !history.is_empty() {
            self.locations.insert(prefix.into(), history);
        }
        Ok(warnings)
    }

    pub fn project_root(&self, prefix: &str) -> Option<&Path> {
        self.projects.get(prefix).map(PathBuf::as_path)
    }

    /// The records directory `[records]` pairs with `prefix`, a live prefix; `None` for an
    /// in-tree or linked project.
    pub fn records_dir(&self, prefix: &str) -> Option<&Path> {
        self.records.get(prefix).map(PathBuf::as_path)
    }

    /// Pairs `prefix` with the records directory `dir`, replacing any earlier pairing.
    /// Refuses a directory whose final path component is not `prefix`, matching `Registry::load`.
    pub fn pair_records(&mut self, prefix: &str, dir: &Path) -> Result<()> {
        if !records_dir_matches_prefix(dir, prefix) {
            return Err(Error::Config(format!(
                "[records] {prefix:?} cannot pair with {}, whose name is not {prefix:?}; a \
                 pairing is <records-root>/<prefix>",
                dir.display()
            )));
        }
        self.records.insert(prefix.into(), dir.into());
        Ok(())
    }

    /// Removes `prefix`'s pairing, returning the records directory it named.
    pub fn unpair_records(&mut self, prefix: &str) -> Option<PathBuf> {
        self.records.remove(prefix)
    }

    /// Moves `from`'s pairing, if any, to `to`, its directory unchanged: a rename moves
    /// the key in memory before the caller pairs `to` with the renamed records directory.
    fn move_records(&mut self, from: &str, to: &str) {
        if let Some(dir) = self.records.remove(from) {
            self.records.insert(to.into(), dir);
        }
    }

    /// The live prefix `prefix` resolves to. One hop: aliases never chain.
    pub fn canonical_prefix<'a>(&'a self, prefix: &'a str) -> &'a str {
        self.aliases.get(prefix).map_or(prefix, String::as_str)
    }

    /// Interpret a literal ID once: frozen predecessor suffixes take priority over aliases.
    /// Do not canonicalize the result again; an alias to the successor is not the reclaimed literal prefix.
    pub fn canonical_id(&self, id: &TaskId) -> TaskId {
        let prefix = self
            .displaced
            .get(&(id.prefix.clone(), id.hex.clone()))
            .map(String::as_str)
            .unwrap_or_else(|| self.canonical_prefix(&id.prefix));
        if prefix == id.prefix {
            return id.clone();
        }
        TaskId {
            prefix: prefix.to_string(),
            hex: id.hex.clone(),
        }
    }

    /// Whether a prefix is registered on this host (live or retired). Does not include group names.
    pub fn knows_prefix(&self, prefix: &str) -> bool {
        self.projects.contains_key(prefix) || self.aliases.contains_key(prefix)
    }

    /// Whether a prefix may be claimed. A live prefix, a retired one and a group's name
    /// are all taken, because a name must never mean two things.
    pub fn is_taken(&self, prefix: &str) -> bool {
        self.projects.contains_key(prefix)
            || self.aliases.contains_key(prefix)
            || self.groups.contains_key(prefix)
    }

    /// Why `name` cannot name a group, if anything. The grammar is checked first. Then the
    /// two namespaces a group name shares: a live prefix and a retired one. `load` reports
    /// a problem as `config`.
    fn group_name_problem(&self, name: &str) -> Option<String> {
        if !is_valid_group_name(name) {
            return Some(format!(
                "group name {name:?} must use lowercase letters, digits, and -, \
                 not starting with -"
            ));
        }
        if self.projects.contains_key(name) {
            return Some(format!("group name {name:?} is a registered prefix"));
        }
        if let Some(target) = self.aliases.get(name) {
            return Some(format!(
                "group name {name:?} is a retired prefix of {target:?}"
            ));
        }
        None
    }

    /// Creates or replaces group `name`. A retired prefix resolves to its live one, and
    /// each member is stored once, in prefix order. Returns the stored members.
    pub fn set_group(&mut self, name: &str, members: &[String]) -> Result<Vec<String>> {
        if let Some(problem) = self.group_name_problem(name) {
            return Err(Error::Validation(problem));
        }
        if members.is_empty() {
            return Err(Error::Validation(format!(
                "group {name:?} needs at least one member"
            )));
        }
        let mut resolved = BTreeSet::new();
        for member in members {
            let live = self.canonical_prefix(member);
            if !self.projects.contains_key(live) {
                return Err(Error::Config(format!(
                    "no project registered as {member:?}"
                )));
            }
            resolved.insert(live.to_string());
        }
        let stored: Vec<String> = resolved.into_iter().collect();
        self.groups.insert(name.into(), stored.clone());
        Ok(stored)
    }

    /// Deletes group `name`, returning the members it had. Its projects stay registered.
    pub fn remove_group(&mut self, name: &str) -> Result<Vec<String>> {
        self.groups.remove(name).ok_or_else(|| unknown_group(name))
    }

    /// The members of group `name`, or `unknown_group` for a name not declared here.
    pub fn group(&self, name: &str) -> Result<&[String]> {
        self.groups
            .get(name)
            .map(Vec::as_slice)
            .ok_or_else(|| unknown_group(name))
    }

    /// `init` and `register` never claim a group's name as a prefix.
    fn refuse_group_name(&self, prefix: &str) -> Result<()> {
        if self.groups.contains_key(prefix) {
            return Err(Error::Config(format!(
                "prefix {prefix:?} is the name of a group; remove it with \
                 `tasks group rm {prefix}` or choose another prefix"
            )));
        }
        Ok(())
    }

    /// Points every group's `from` member at `to`, keeping each member once and in order.
    fn retarget_groups(&mut self, from: &str, to: &str) {
        for members in self.groups.values_mut() {
            for member in members.iter_mut() {
                if member.as_str() == from {
                    *member = to.into();
                }
            }
            members.sort();
            members.dedup();
        }
    }
}

/// Whether a `[records]` directory's final path component matches `prefix`.
/// Registry load and `init --records` share this rule so `init` never writes a pairing
/// that `Registry::load` rejects.
pub(crate) fn records_dir_matches_prefix(dir: &Path, prefix: &str) -> bool {
    dir.file_name().and_then(|name| name.to_str()) == Some(prefix)
}

fn unknown_group(name: &str) -> Error {
    Error::UnknownGroup(format!(
        "no group named {name:?}; `tasks groups` lists them"
    ))
}

/// The need-name grammar: non-empty, lowercase ASCII letters, digits, and `-`, not
/// starting with `-`.
fn is_valid_group_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TaskId;

    #[test]
    fn succession_alias_admission_is_atomic_in_memory() {
        let predecessor = Predecessor {
            prefix: "old".into(),
            successor_alias: "former".into(),
            suffixes: ["000001".into()].into(),
        };
        for conflict in ["alias", "live", "group", "owner", "pred-prefix"] {
            let mut registry = Registry::default();
            registry.register("current", Path::new("/current")).unwrap();
            registry.register("other", Path::new("/other")).unwrap();
            match conflict {
                "alias" => {
                    registry.aliases.insert("former".into(), "other".into());
                }
                "live" => {
                    registry.projects.insert("former".into(), "/former".into());
                }
                "group" => {
                    registry
                        .groups
                        .insert("former".into(), vec!["other".into()]);
                }
                "owner" => {
                    registry.predecessors.insert(
                        "other".into(),
                        Predecessor {
                            prefix: "older".into(),
                            successor_alias: "former".into(),
                            suffixes: Default::default(),
                        },
                    );
                }
                _ => {
                    registry.predecessors.insert(
                        "other".into(),
                        Predecessor {
                            prefix: "former".into(),
                            successor_alias: "earlier".into(),
                            suffixes: Default::default(),
                        },
                    );
                }
            }
            registry.rebuild_displaced().unwrap();
            let before = toml::to_string(&registry).unwrap();
            let index = registry.displaced.clone();
            assert!(
                registry
                    .set_predecessor("current", Some(predecessor.clone()))
                    .is_err(),
                "{conflict}"
            );
            assert_eq!(toml::to_string(&registry).unwrap(), before, "{conflict}");
            assert_eq!(registry.displaced, index);
        }
    }

    #[test]
    fn predecessor_successor_alias_validates_in_registry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.toml");
        for field in [
            "",
            "successor_alias = \"BAD\"",
            "successor_alias = \"current\"",
            "successor_alias = \"old\"",
            "successor_alias = \"former\"\nunknown = true",
        ] {
            std::fs::write(&path, format!("[projects]\ncurrent = \"/current\"\n[predecessors.current]\nprefix = \"old\"\nsuffixes = []\n{field}\n")).unwrap();
            assert!(Registry::load_from(&path).is_err(), "{field}");
        }
        std::fs::write(&path, "[projects]\ncurrent = \"/current\"\nother = \"/other\"\n[aliases]\nformer = \"other\"\n[predecessors.current]\nprefix = \"old\"\nsuccessor_alias = \"former\"\nsuffixes = []\n").unwrap();
        assert!(
            Registry::load_from(&path).is_ok(),
            "conflicting aliases must stay diagnosable/repairable"
        );
    }

    #[test]
    fn predecessor_registry_rejects_invalid_and_conflicting_metadata() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.toml");
        for (live, body, extra) in [
            ("missing", "prefix = \"forge1\"\nsuffixes = []", ""),
            ("forge", "prefix = \"forge\"\nsuffixes = []", ""),
            ("forge", "prefix = \"bad-prefix\"\nsuffixes = []", ""),
            ("forge", "prefix = \"forge1\"\nsuffixes = [\"ABCDEF\"]", ""),
            (
                "forge",
                "prefix = \"forge1\"\nsuffixes = []\nunknown = true",
                "",
            ),
            (
                "forge",
                "prefix = \"forge1\"\nsuffixes = []",
                "[aliases]\nforge1 = \"forge\"",
            ),
            (
                "forge",
                "prefix = \"forge1\"\nsuffixes = []",
                "[predecessors.other]\nsuccessor_alias = \"older\"\nprefix = \"forge1\"\nsuffixes = []",
            ),
        ] {
            std::fs::write(&path, format!("[projects]\nforge = \"/missing\"\nother = \"/other\"\n[predecessors.{live}]\nsuccessor_alias = \"forge2\"\n{body}\n{extra}\n")).unwrap();
            assert!(
                matches!(Registry::load_from(&path), Err(Error::Config(_))),
                "{body} {extra}"
            );
        }
    }

    #[test]
    fn canonical_id_routes_displaced_suffixes_only_on_reclaimed_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.toml");
        std::fs::write(
            &path,
            r#"
[projects]
forge = "/missing/current"
forge1 = "/missing/old"
[aliases]
forge2 = "forge"
[predecessors.forge]
successor_alias = "forge2"
prefix = "forge1"
suffixes = ["0e720e"]
"#,
        )
        .unwrap();
        let mut registry = Registry::load_from(&path).unwrap();
        for (given, expected) in [
            ("forge-0e720e", "forge1-0e720e"),
            ("forge1-0e720e", "forge1-0e720e"),
            ("forge-18dae2", "forge-18dae2"),
            ("forge2-18dae2", "forge-18dae2"),
            ("forge2-0e720e", "forge-0e720e"),
        ] {
            assert_eq!(
                registry
                    .canonical_id(&TaskId::parse(given).unwrap())
                    .to_string(),
                expected
            );
        }
        registry.set_predecessor("forge", None).unwrap();
        assert_eq!(
            registry
                .canonical_id(&TaskId::parse("forge-0e720e").unwrap())
                .to_string(),
            "forge-0e720e"
        );
    }

    #[test]
    fn adopt_flattens_aliases_with_free_or_pre_registered_target() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("new");
        std::fs::create_dir(&root).unwrap();
        for partial_init in [false, true] {
            let mut registry = Registry::default();
            registry
                .register("old", &home.path().join("missing"))
                .unwrap();
            registry.aliases.insert("older".into(), "old".into());
            if partial_init {
                registry.register("new", &root.join(".")).unwrap();
            }
            registry.adopt("old", "new", &root, None).unwrap();
            assert_eq!(registry.projects.len(), 1);
            assert_eq!(registry.project_root("new"), Some(root.as_path()));
            assert!(registry.project_root("old").is_none());
            assert_eq!(registry.canonical_prefix("older"), "new");
            assert_eq!(registry.canonical_prefix("old"), "new");
        }
    }

    #[test]
    fn adopt_refuses_foreign_target_or_duplicate_live_root_without_mutation() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("new");
        std::fs::create_dir(&root).unwrap();
        for (key, path) in [
            ("new", home.path().join("foreign")),
            ("third", root.clone()),
        ] {
            let mut registry = Registry::default();
            registry
                .register("old", &home.path().join("missing"))
                .unwrap();
            registry.register(key, &path).unwrap();
            assert!(registry.adopt("old", "new", &root, None).is_err());
            assert!(registry.project_root("old").is_some());
            assert!(registry.aliases.is_empty());
        }
    }

    #[test]
    fn roundtrip_and_conflict() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("tasks/projects.toml");
        let mut r = Registry::load_from(&path).unwrap();
        assert!(r.projects.is_empty());
        r.register("sci", std::path::Path::new("/tmp/sci")).unwrap();
        r.register("sci", std::path::Path::new("/tmp/sci")).unwrap();
        assert!(
            r.register("sci", std::path::Path::new("/tmp/other"))
                .is_err()
        );
        r.save_to(&path).unwrap();
        let r2 = Registry::load_from(&path).unwrap();
        assert_eq!(
            r2.project_root("sci").unwrap(),
            std::path::Path::new("/tmp/sci")
        );
        assert!(r2.project_root("nope").is_none());
    }

    #[test]
    fn repoint_replaces_and_reports_the_displaced_root() {
        let mut r = Registry::default();
        assert_eq!(r.repoint("sci", Path::new("/tmp/a")).unwrap(), None);
        assert_eq!(
            r.repoint("sci", Path::new("/tmp/b")).unwrap(),
            Some(PathBuf::from("/tmp/a"))
        );
        assert_eq!(r.project_root("sci").unwrap(), Path::new("/tmp/b"));
        assert_eq!(
            r.repoint("sci", Path::new("/tmp/b")).unwrap(),
            None,
            "re-pointing at the same root displaces nothing"
        );
    }

    #[test]
    fn unregister_removes_once_and_then_reports_the_prefix_is_absent() {
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        assert_eq!(
            r.unregister("sci").unwrap(),
            Unregistered {
                root: PathBuf::from("/tmp/a"),
                aliases: Vec::new(),
                emptied_groups: Vec::new(),
            }
        );
        assert!(r.project_root("sci").is_none());
        assert_eq!(r.unregister("sci").unwrap_err().kind(), "config");
        r.register("sci", Path::new("/tmp/c")).unwrap();
        assert_eq!(
            r.project_root("sci").unwrap(),
            Path::new("/tmp/c"),
            "the prefix is free again after removal"
        );
    }

    #[test]
    fn expands_leading_tilde_on_load() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("projects.toml");
        std::fs::write(&path, "[projects]\nsci = \"~/src/science\"\n").unwrap();
        let r = Registry::load_with_home(&path, Some(home.path().into())).unwrap();
        assert_eq!(
            r.project_root("sci").unwrap(),
            home.path().join("src/science")
        );
    }

    #[test]
    fn aliases_canonicalize_and_reserve_names() {
        let mut r = Registry::default();
        r.register("dots", Path::new("/tmp/dotfiles")).unwrap();
        r.aliases.insert("dot".into(), "dots".into());

        assert_eq!(r.canonical_prefix("dot"), "dots");
        assert_eq!(r.canonical_prefix("dots"), "dots");
        assert_eq!(
            r.canonical_prefix("nope"),
            "nope",
            "an unknown prefix is left alone"
        );

        let retired = TaskId::parse("dot-a00088").unwrap();
        assert_eq!(r.canonical_id(&retired).to_string(), "dots-a00088");
        let live = TaskId::parse("dots-a00088").unwrap();
        assert_eq!(r.canonical_id(&live).to_string(), "dots-a00088");

        assert!(r.is_taken("dots"), "a live prefix is taken");
        assert!(r.is_taken("dot"), "an alias is taken");
        assert!(!r.is_taken("free"));

        assert!(r.knows_prefix("dots"), "a live prefix is known");
        assert!(r.knows_prefix("dot"), "an alias is known");
        assert!(!r.knows_prefix("free"));
    }

    #[test]
    fn load_rejects_a_dangling_or_colliding_alias() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");

        std::fs::write(
            &path,
            "[projects]\ndots = \"/tmp/d\"\n\n[aliases]\ndot = \"gone\"\n",
        )
        .unwrap();
        let error = Registry::load_from(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.to_string().contains("dot"), "{error}");

        std::fs::write(
            &path,
            "[projects]\ndots = \"/tmp/d\"\n\n[aliases]\ndots = \"dots\"\n",
        )
        .unwrap();
        assert_eq!(Registry::load_from(&path).unwrap_err().kind(), "config");
    }

    #[test]
    fn a_registry_without_an_aliases_table_still_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        std::fs::write(&path, "[projects]\nsci = \"/tmp/a\"\n").unwrap();
        let r = Registry::load_from(&path).unwrap();
        assert!(r.aliases.is_empty());
        assert_eq!(r.project_root("sci").unwrap(), Path::new("/tmp/a"));
    }

    #[test]
    fn groups_round_trip_and_an_empty_table_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        r.save_to(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path).unwrap().contains("[groups]"),
            "a registry without groups keeps its shape"
        );
        r.groups.insert("vf".into(), vec!["sci".into()]);
        r.save_to(&path).unwrap();
        assert_eq!(Registry::load_from(&path).unwrap().groups, r.groups);
    }

    #[test]
    fn load_rejects_an_invalid_group() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        let base = "[projects]\nsci = \"/tmp/a\"\n\n[aliases]\nold = \"sci\"\n\n[groups]\n";
        for (groups, named) in [
            ("mix = [\"sci\", \"gone\"]\n", ["\"mix\"", "\"gone\""]),
            ("vf = [\"old\"]\n", ["\"vf\"", "\"old\""]),
            ("empty = []\n", ["\"empty\"", "no members"]),
            ("Bad = [\"sci\"]\n", ["\"Bad\"", "lowercase"]),
            ("\"-x\" = [\"sci\"]\n", ["\"-x\"", "lowercase"]),
            ("sci = [\"sci\"]\n", ["\"sci\"", "registered prefix"]),
            ("old = [\"sci\"]\n", ["\"old\"", "retired prefix"]),
        ] {
            std::fs::write(&path, format!("{base}{groups}")).unwrap();
            let error = Registry::load_from(&path).unwrap_err();
            assert_eq!(error.kind(), "config", "{groups}");
            for word in named {
                assert!(error.to_string().contains(word), "{groups}: {error}");
            }
        }
        std::fs::write(&path, format!("{base}data-2 = [\"sci\"]\n")).unwrap();
        assert_eq!(
            Registry::load_from(&path).unwrap().groups["data-2"],
            ["sci"],
            "digits and - are the tag grammar"
        );
    }

    #[test]
    fn set_group_resolves_aliases_stores_each_member_once_and_validates() {
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        r.register("fam", Path::new("/tmp/b")).unwrap();
        r.aliases.insert("old".into(), "fam".into());

        let stored = r
            .set_group("vf", &["sci".into(), "old".into(), "sci".into()])
            .unwrap();
        assert_eq!(stored, ["fam", "sci"]);
        assert_eq!(r.groups["vf"], ["fam", "sci"]);
        assert_eq!(r.set_group("vf", &["sci".into()]).unwrap(), ["sci"]);
        assert_eq!(r.groups["vf"], ["sci"], "set replaces");

        for name in ["", "Bad", "under_score", "fam", "old"] {
            assert_eq!(
                r.set_group(name, &["sci".into()]).unwrap_err().kind(),
                "validation",
                "{name:?}"
            );
        }
        assert_eq!(
            r.set_group("vf", &[]).unwrap_err().kind(),
            "validation",
            "a group needs a member"
        );
        assert_eq!(
            r.set_group("vf", &["nope".into()]).unwrap_err().kind(),
            "config"
        );
        assert_eq!(r.groups["vf"], ["sci"], "a refused set changes nothing");
    }

    #[test]
    fn remove_group_returns_its_members_and_an_unknown_name_is_unknown_group() {
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        r.set_group("vf", &["sci".into()]).unwrap();
        assert_eq!(r.remove_group("vf").unwrap(), ["sci"]);
        assert!(r.groups.is_empty());
        assert_eq!(r.remove_group("vf").unwrap_err().kind(), "unknown_group");
    }

    #[test]
    fn a_group_name_cannot_become_a_prefix() {
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        r.set_group("vf", &["sci".into()]).unwrap();
        for error in [
            r.register("vf", Path::new("/tmp/b")).unwrap_err(),
            r.repoint("vf", Path::new("/tmp/b")).unwrap_err(),
        ] {
            assert_eq!(error.kind(), "config");
            assert!(error.to_string().contains("tasks group rm vf"), "{error}");
        }
        assert!(r.is_taken("vf"), "a group's name is taken");
        assert_eq!(r.rename("sci", "vf").unwrap_err().kind(), "config");
        assert!(r.project_root("vf").is_none());
        assert_eq!(r.groups["vf"], ["sci"]);
    }

    #[test]
    fn rename_and_adopt_carry_group_membership() {
        let mut r = Registry::default();
        r.register("dot", Path::new("/tmp/d")).unwrap();
        r.register("ops", Path::new("/tmp/o")).unwrap();
        r.set_group("vf", &["dot".into(), "ops".into()]).unwrap();
        r.rename("dot", "dots").unwrap();
        assert_eq!(r.groups["vf"], ["dots", "ops"]);

        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("new");
        std::fs::create_dir(&root).unwrap();
        for partial_init in [false, true] {
            let mut r = Registry::default();
            r.register("old", &home.path().join("missing")).unwrap();
            let mut members = vec!["old".to_string()];
            if partial_init {
                r.register("new", &root.join(".")).unwrap();
                members.push("new".into());
            }
            r.set_group("vf", &members).unwrap();
            r.adopt("old", "new", &root, None).unwrap();
            assert_eq!(r.groups["vf"], ["new"], "partial_init={partial_init}");
        }

        let mut r = Registry::default();
        r.register("old", &home.path().join("missing")).unwrap();
        r.set_group("new", &["old".into()]).unwrap();
        assert_eq!(
            r.adopt("old", "new", &root, None).unwrap_err().kind(),
            "config"
        );
        assert!(
            r.project_root("old").is_some(),
            "a refused adopt changes nothing"
        );
    }

    #[test]
    fn unregister_prunes_groups_and_deletes_the_ones_it_empties() {
        let mut r = Registry::default();
        r.register("sci", Path::new("/tmp/a")).unwrap();
        r.register("fam", Path::new("/tmp/b")).unwrap();
        r.set_group("pair", &["sci".into(), "fam".into()]).unwrap();
        r.set_group("solo", &["fam".into()]).unwrap();
        let removed = r.unregister("fam").unwrap();
        assert_eq!(removed.emptied_groups, ["solo"]);
        assert_eq!(r.groups.keys().collect::<Vec<_>>(), ["pair"]);
        assert_eq!(r.groups["pair"], ["sci"]);
    }
    use crate::locations::{Former, Locations};

    fn history(storage: Option<&str>, former: &[(&str, Option<&str>, &str)]) -> Locations {
        Locations {
            storage: storage.map(PathBuf::from),
            former: former
                .iter()
                .map(|(root, storage, until)| Former {
                    root: root.into(),
                    storage: storage.map(PathBuf::from),
                    until: (*until).into(),
                })
                .collect(),
        }
    }

    #[test]
    fn locations_round_trip_and_an_empty_table_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        let mut r = Registry::default();
        r.register("tack", Path::new("/tmp/tack")).unwrap();
        r.save_to(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("locations")
        );
        r.locations.insert(
            "tack".into(),
            history(
                Some("/w/tack/.worktrees"),
                &[("/d/ai", Some("/w/ai/.worktrees"), "2026-09-27")],
            ),
        );
        r.save_to(&path).unwrap();
        assert_eq!(Registry::load_from(&path).unwrap().locations, r.locations);
    }

    #[test]
    fn save_omits_empty_location_entries_after_load_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        std::fs::write(
            &path,
            "[projects]\ntack = \"/tmp/tack\"\n[locations.tack]\n",
        )
        .unwrap();
        let mut r = Registry::load_from(&path).unwrap();
        r.rename("tack", "hq").unwrap();
        r.save_to(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("locations")
        );
        assert!(Registry::load_from(&path).unwrap().locations.is_empty());

        r.register("other", Path::new("/tmp/other")).unwrap();
        r.locations
            .insert("other".into(), history(Some("/store"), &[]));
        r.save_to(&path).unwrap();
        let loaded = Registry::load_from(&path).unwrap();
        assert!(!loaded.locations.contains_key("hq"));
        assert_eq!(
            loaded.locations["other"].storage,
            Some(PathBuf::from("/store"))
        );
    }

    #[test]
    fn load_rejects_invalid_locations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        let base = "[projects]\ntack = \"/tmp/tack\"\n\n";
        for (table, named) in [
            (
                "[locations.gone]\nstorage = \"/s\"\n",
                ["\"gone\"", "not a registered project"],
            ),
            (
                "[[locations.tack.former]]\nroot = \"~/src/ai\"\nuntil = \"2026-09-27\"\n",
                ["\"tack\"", "absolute"],
            ),
            (
                "[[locations.tack.former]]\nroot = \"/d/ai\"\nuntil = \"yesterday\"\n",
                ["\"tack\"", "YYYY-MM-DD"],
            ),
        ] {
            std::fs::write(&path, format!("{base}{table}")).unwrap();
            let error = Registry::load_from(&path).unwrap_err();
            assert_eq!(error.kind(), "config", "{table}");
            for word in named {
                assert!(error.to_string().contains(word), "{table}: {error}");
            }
        }
    }

    #[test]
    fn records_table_round_trips_and_expands_home() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("projects.toml");
        std::fs::write(
            &path,
            "[projects]\ndet = \"~/code\"\n\n[records]\ndet = \"~/records/det\"\n",
        )
        .unwrap();
        let r = Registry::load_with_home(&path, Some(home.path().into())).unwrap();
        let records = home.path().join("records/det");
        assert_eq!(r.records_dir("det"), Some(records.as_path()));
        assert_eq!(r.records_dir("other"), None);
        r.save_to(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[records]"), "{text}");
        let again = Registry::load_with_home(&path, Some(home.path().into())).unwrap();
        assert_eq!(again.records, r.records);

        let mut bare = Registry::default();
        bare.register("sci", Path::new("/tmp/a")).unwrap();
        bare.save_to(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("[records]"),
            "a registry without pairings keeps its shape"
        );
    }

    #[test]
    fn records_for_an_unregistered_prefix_is_a_config_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        std::fs::write(&path, "[records]\nghost = \"/x\"\n").unwrap();
        let error = Registry::load_from(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        let text = error.to_string();
        assert!(
            text.contains("[records]") && text.contains("ghost"),
            "{text}"
        );
    }

    #[test]
    fn records_for_an_alias_key_names_the_live_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        std::fs::write(
            &path,
            "[projects]\ndtx = \"/code\"\n\n[aliases]\ndet = \"dtx\"\n\n[records]\ndet = \"/records/det\"\n",
        )
        .unwrap();
        let error = Registry::load_from(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        let text = error.to_string();
        assert!(
            text.contains("an alias of") && text.contains("dtx"),
            "{text}"
        );
    }

    #[test]
    fn records_for_a_directory_not_named_for_the_prefix_is_a_config_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        std::fs::write(
            &path,
            "[projects]\ndet = \"/code\"\n\n[records]\ndet = \"/records/elsewhere\"\n",
        )
        .unwrap();
        let error = Registry::load_from(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        let text = error.to_string();
        assert!(
            text.contains("whose name is not")
                && text.contains("det")
                && text.contains("elsewhere"),
            "{text}"
        );
    }

    #[test]
    fn unregister_and_rename_carry_the_records_entry() {
        let mut r = Registry::default();
        r.register("det", Path::new("/tmp/code")).unwrap();
        r.pair_records("det", Path::new("/tmp/records/det"))
            .unwrap();
        r.pair_records("det", Path::new("/tmp/records2/det"))
            .unwrap();
        assert_eq!(r.records_dir("det"), Some(Path::new("/tmp/records2/det")));
        r.rename("det", "dtx").unwrap();
        assert_eq!(r.records_dir("dtx"), Some(Path::new("/tmp/records2/det")));
        assert_eq!(r.records_dir("det"), None);
        r.unregister("dtx").unwrap();
        assert!(r.records.is_empty());
    }

    #[test]
    fn pair_records_and_save_refuse_mismatched_directory_name() {
        let mut r = Registry::default();
        r.register("det", Path::new("/tmp/code")).unwrap();
        let error = r
            .pair_records("det", Path::new("/tmp/elsewhere"))
            .unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.to_string().contains("/tmp/elsewhere"), "{error}");
        assert_eq!(r.records_dir("det"), None);

        // Transitional rename carries the old directory until the caller pairs the target;
        // save_to refuses to persist it before that pairing lands.
        r.pair_records("det", Path::new("/tmp/records/det"))
            .unwrap();
        r.rename("det", "dtx").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.toml");
        let error = r.save_to(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.to_string().contains("/tmp/records/det"), "{error}");
        assert!(!path.exists());
    }

    #[test]
    fn rename_and_unregister_carry_locations() {
        let mut r = Registry::default();
        r.register("tack", Path::new("/tmp/tack")).unwrap();
        let h = history(None, &[("/d/ai", None, "2026-09-27")]);
        r.locations.insert("tack".into(), h.clone());
        r.rename("tack", "hq").unwrap();
        assert_eq!(r.locations.get("hq"), Some(&h));
        assert!(!r.locations.contains_key("tack"));
        r.unregister("hq").unwrap();
        assert!(r.locations.is_empty());
    }

    #[test]
    fn adopt_merges_both_histories_and_returns_what_it_displaced() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("new");
        std::fs::create_dir(&root).unwrap();
        let old_root = home.path().join("missing");
        for partial_init in [false, true] {
            let mut r = Registry::default();
            r.register("old", &old_root).unwrap();
            r.locations.insert(
                "old".into(),
                history(
                    Some("/w/old"),
                    &[("/d/older", Some("/w/older"), "2026-01-01")],
                ),
            );
            if partial_init {
                r.register("new", &root).unwrap();
                r.locations.insert(
                    "new".into(),
                    history(Some("/w/new"), &[("/d/x", None, "2026-02-01")]),
                );
            }
            assert_eq!(
                r.adopt("old", "new", &root, None).unwrap(),
                crate::locations::Displaced {
                    root: old_root.clone(),
                    storage: Some(PathBuf::from("/w/old")),
                }
            );
            assert!(!r.locations.contains_key("old"));
            let merged = &r.locations["new"];
            assert_eq!(merged.storage, None, "no record is copied into the merge");
            let roots: Vec<_> = merged.former.iter().map(|f| f.root.clone()).collect();
            let expected: Vec<PathBuf> = if partial_init {
                vec!["/d/older".into(), "/d/x".into()]
            } else {
                vec!["/d/older".into()]
            };
            assert_eq!(roots, expected, "partial_init={partial_init}");
        }
    }
    fn link_storage(root: &Path, storage: &Path) {
        std::fs::create_dir_all(root).unwrap();
        std::fs::create_dir_all(storage).unwrap();
        std::os::unix::fs::symlink(storage, root.join(".worktrees")).unwrap();
    }

    #[test]
    fn note_root_change_records_storage_then_the_displaced_root() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (a, s1, b) = (base.join("a"), base.join("w/a"), base.join("b"));
        link_storage(&a, &s1);
        std::fs::create_dir(&b).unwrap();
        let mut r = Registry::default();
        r.register("p", &a).unwrap();
        assert!(
            r.note_root_change("p", None, "2026-10-01")
                .unwrap()
                .is_empty()
        );
        assert_eq!(r.locations["p"].storage, Some(s1.clone()));

        // The checkout and its storage move away; init --force re-points the prefix.
        std::fs::remove_file(a.join(".worktrees")).unwrap();
        std::fs::remove_dir(&a).unwrap();
        let displaced = r
            .repoint("p", &b)
            .unwrap()
            .map(|root| r.displaced("p", root));
        let warnings = r.note_root_change("p", displaced, "2026-10-02").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let h = &r.locations["p"];
        assert_eq!(h.storage, None, "b keeps no .worktrees link");
        assert_eq!(h.former.len(), 1);
        assert_eq!(
            (h.former[0].root.clone(), h.former[0].storage.clone()),
            (a.clone(), Some(s1))
        );
        assert_eq!(h.former[0].until, "2026-10-02");
    }

    #[test]
    fn displaced_in_tree_storage_keeps_the_former_external_record_resolvable() {
        use crate::locations::{Answer, Index, Via};
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (a, storage, b) = (base.join("a"), base.join("w/a"), base.join("b"));
        link_storage(&a, &storage);
        std::fs::create_dir_all(b.join(".worktrees")).unwrap();
        let mut r = Registry::default();
        r.register("p", &a).unwrap();
        r.note_root_change("p", None, "2026-10-01").unwrap();
        std::fs::remove_file(a.join(".worktrees")).unwrap();
        std::fs::create_dir(a.join(".worktrees")).unwrap();
        let displaced = r
            .repoint("p", &b)
            .unwrap()
            .map(|root| r.displaced("p", root));
        assert!(
            r.note_root_change("p", displaced, "2026-10-02")
                .unwrap()
                .is_empty()
        );
        assert_eq!(r.locations["p"].storage, None);
        assert_eq!(r.locations["p"].former[0].storage, Some(storage.clone()));
        let index = Index::build(&r);
        let Answer::Resolved(found) = index.resolve(&storage.join("old/src"), &mut Vec::new())
        else {
            panic!("former external storage must resolve");
        };
        assert_eq!(
            (found.prefix.as_str(), found.via),
            ("p", Via::FormerStorage)
        );
        assert_eq!(found.location, storage);
        assert_eq!(found.relpath, PathBuf::from("src"));
    }

    #[test]
    fn an_extant_displaced_root_without_storage_warns() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let mut r = Registry::default();
        r.register("p", &a).unwrap();
        let displaced = r
            .repoint("p", &b)
            .unwrap()
            .map(|root| r.displaced("p", root));
        let warnings = r.note_root_change("p", displaced, "2026-10-02").unwrap();
        assert_eq!(r.locations["p"].former[0].storage, None);
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].contains("no known worktree storage"),
            "{warnings:?}"
        );
        assert!(
            warnings[0].contains(&a.display().to_string()),
            "{warnings:?}"
        );
    }

    #[test]
    fn moving_back_keeps_the_storage_the_root_used_before() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (a, s1, s2, b) = (
            base.join("a"),
            base.join("w/s1"),
            base.join("w/s2"),
            base.join("b"),
        );
        link_storage(&a, &s1);
        std::fs::create_dir(&b).unwrap();
        let mut r = Registry::default();
        r.register("p", &a).unwrap();
        r.note_root_change("p", None, "2026-10-01").unwrap();
        let displaced = r
            .repoint("p", &b)
            .unwrap()
            .map(|root| r.displaced("p", root));
        r.note_root_change("p", displaced, "2026-10-02").unwrap();
        std::fs::remove_file(a.join(".worktrees")).unwrap();
        std::os::unix::fs::symlink(&s2, a.join(".worktrees")).unwrap();
        std::fs::create_dir_all(&s2).unwrap();
        let displaced = r
            .repoint("p", &a)
            .unwrap()
            .map(|root| r.displaced("p", root));
        r.note_root_change("p", displaced, "2026-10-03").unwrap();
        let h = &r.locations["p"];
        assert_eq!(h.storage, Some(s2));
        let pairs: Vec<_> = h
            .former
            .iter()
            .map(|f| (f.root.clone(), f.storage.clone()))
            .collect();
        assert_eq!(
            pairs,
            [(a, Some(s1)), (b, None)],
            "(a, s1) survives the move back"
        );
    }

    #[test]
    fn a_vanished_root_without_a_record_is_kept_without_storage_and_warned() {
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (gone, b) = (base.join("gone"), base.join("b"));
        std::fs::create_dir(&b).unwrap();
        let mut r = Registry::default();
        r.register("p", &gone).unwrap();
        let displaced = r
            .repoint("p", &b)
            .unwrap()
            .map(|root| r.displaced("p", root));
        let warnings = r.note_root_change("p", displaced, "2026-10-02").unwrap();
        assert_eq!(r.locations["p"].former[0].storage, None);
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("no known worktree storage") && w.contains("gone")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_dangling_link_at_a_new_root_leaves_no_record_and_the_old_storage_under_former() {
        // The second host: --adopt runs before its storage move, so the new link dangles
        // and the old root is already gone (docs/task-model.md).
        let base = tempfile::tempdir().unwrap();
        let base = base.path().canonicalize().unwrap();
        let (gone, s_old, b) = (base.join("tack"), base.join("w/tack"), base.join("hq"));
        std::fs::create_dir(&b).unwrap();
        std::os::unix::fs::symlink(base.join("w/hq"), b.join(".worktrees")).unwrap();
        let mut r = Registry::default();
        r.register("p", &b).unwrap();
        let previous = crate::locations::Displaced {
            root: gone.clone(),
            storage: Some(s_old.clone()),
        };
        let warnings = r
            .note_root_change("p", Some(previous), "2026-10-07")
            .unwrap();
        let h = &r.locations["p"];
        assert_eq!(
            h.storage, None,
            "the old record never becomes the current one"
        );
        assert_eq!(
            (h.former[0].root.clone(), h.former[0].storage.clone()),
            (gone, Some(s_old))
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("points at missing storage")),
            "{warnings:?}"
        );

        // With the root unchanged, a dangling link keeps the record it had.
        r.locations.get_mut("p").unwrap().storage = Some(base.join("w/hq"));
        r.note_root_change("p", None, "2026-10-07").unwrap();
        assert_eq!(r.locations["p"].storage, Some(base.join("w/hq")));
    }
}
