use crate::error::{Error, Result};
use crate::output::{InitOut, Output};
use crate::registry::Registry;
use crate::repo::{Kind, Project};
use std::path::{Path, PathBuf};

const SKILL_REL: &str = "skills/tasks/SKILL.md";

pub fn run(
    dir: Option<&Path>,
    prefix: Option<String>,
    checkout: Option<PathBuf>,
    records: Option<PathBuf>,
    force: bool,
) -> Result<Output> {
    let start = super::start_dir(dir)?;
    crate::records_sync::route::check_checkout(&start)?;
    let root = crate::repo::canonical_start(&start)?;
    let prefix = match prefix {
        Some(prefix) => prefix,
        None => default_prefix(&root)?,
    };
    // Before the prefix names a lock file or, with `--records`, a directory.
    if !crate::model::is_valid_prefix(&prefix) {
        return Err(Error::Config(format!(
            "prefix {prefix:?} must match [a-z][a-z0-9]{{1,7}}"
        )));
    }
    crate::records_sync::route::check_prefix(&prefix)?;
    if let Some(records) = &records {
        crate::records_sync::route::check_path(&root.join(records))?;
        crate::records_sync::route::check_path(&root.join(records).join(&prefix))?;
    }
    if let Some(checkout) = &checkout {
        crate::records_sync::route::check_checkout(&root.join(checkout))?;
    }
    // Lock order (retired-projects plan): the project lock, then the registry lock, as
    // rename takes them. `init --force` repoints the root `retire` and every writer consult.
    let _project_lock = match records.as_deref() {
        Some(records) => crate::claims::MutationLock::acquire_project(&prefix, Some(records))?,
        None => crate::claims::MutationLock::acquire(&prefix)?,
    };
    let _lock = Registry::lock()?;
    let mut registry = Registry::load()?;
    for inventory in crate::rename::inventory::Inventory::pending()? {
        if inventory.target == prefix {
            return Err(Error::Config(format!(
                "prefix {prefix:?} is reserved by unfinished rename {} -> {}",
                inventory.source, inventory.target
            )));
        }
    }
    super::reject_pending_operations(Some(&root), registry.canonical_prefix(&prefix))?;
    // Resolve and validate the records root and derived entry before opening any target
    // config (Project::open runs attachment recovery on its directory).
    let resolved_records = records
        .as_deref()
        .map(|records_root| resolve_records_entry(&root, records_root, &prefix))
        .transpose()?;
    // The registry is only mutated in memory here: `save` runs after `Project::init`, so
    // an init that fails leaves the registry exactly as it was.
    if force {
        let derived = resolved_records.as_ref().map(|r| r.derived.as_path());
        validate_repointing_retirement(&registry, &prefix, &root, derived)?;
    }
    if resolved_records.is_none() {
        Project::refuse_detached_config(&root)?;
    }
    // Admit shared metadata against the proposed registration before scans or config writes.
    let target = resolved_records
        .as_ref()
        .map(|r| r.derived.as_path())
        .unwrap_or(&root);
    if target.join(crate::repo::CONFIG_REL).is_file() {
        let project = Project::open(target)?;
        if project.prefix == prefix {
            let mut proposed = registry.clone();
            if force {
                proposed.repoint(&prefix, &root)?;
            } else {
                proposed.register(&prefix, &root)?;
            }
            proposed.set_predecessor(&prefix, project.predecessor)?;
            if !registry.projects.contains_key(&prefix) {
                registry.register(&prefix, &root)?;
            }
            registry.aliases = proposed.aliases;
            registry.predecessors = proposed.predecessors;
            registry.displaced = proposed.displaced;
        }
    }
    let records = match resolved_records {
        Some(resolved) => Some(validate_records(&root, resolved, &registry, &prefix)?),
        None => {
            reject_linked_destination(&root, &registry)?;
            None
        }
    };
    // Current contract (docs/task-model.md): re-pairing with another records directory is a repoint, so it needs
    // `--force`; a mistyped records root must not silently replace the pairing.
    let repaired = match (&records, registry.records_dir(&prefix)) {
        (Some(derived), Some(current)) if crate::rename::dir_identity(current)? != *derived => {
            if !force {
                return Err(Error::Config(format!(
                    "prefix {prefix:?} is paired with {}; re-pair it with {} by adding \
                     `--force`",
                    current.display(),
                    derived.display()
                )));
            }
            Some(current.to_path_buf())
        }
        _ => None,
    };
    let checkout = checkout
        .map(|checkout| validate_checkout(&root, &root.join(checkout), &registry, &prefix))
        .transpose()?;
    let displaced = if force {
        registry.repoint(&prefix, &root)?
    } else {
        registry.register(&prefix, &root)?;
        None
    };
    let today = crate::time::day(&crate::time::now()).to_string();
    let mut warnings = Vec::new();
    if let Some(previous) = &displaced {
        warnings.push(format!(
            "prefix {prefix:?} was registered to {}",
            previous.display()
        ));
    }
    if let Some(dir) = repaired {
        warnings.push(format!(
            "prefix {prefix:?} was paired with {}",
            dir.display()
        ));
    }
    let previous = displaced.map(|root| registry.displaced(&prefix, root));
    let (project_root, records) = match records {
        // Current contract (docs/project-operations.md): every refusal and computation first, then the config,
        // then the registry; a failed save puts the config back.
        Some(derived) => {
            let plan = Project::plan_detached(&derived, &prefix, &root, force)?;
            registry.pair_records(&prefix, &derived)?;
            warnings.extend(registry.note_root_change(&prefix, previous, &today)?);
            let pred = if derived.join(crate::repo::CONFIG_REL).is_file() {
                Project::open(&derived)?.predecessor
            } else {
                None
            };
            registry.set_predecessor(&prefix, pred)?;
            plan.write()?;
            let saved = registry.save();
            if let Err(error) = saved {
                return Err(match plan.restore() {
                    Ok(()) => error,
                    Err(restore) => Error::Config(format!(
                        "{error}; restoring {} also failed ({restore}): it now names {} while \
                         the registry does not; rerun this command to complete the re-point",
                        plan.config.display(),
                        root.display()
                    )),
                });
            }
            if let Some(declared) = &plan.relocated_from {
                warnings.push(format!(
                    "prefix {prefix:?} was declared at {}; [checkout] path now names {}",
                    declared.display(),
                    root.display()
                ));
            }
            if plan.commit_records && plan.after.is_some() && inside_git(&derived) {
                warnings.push(format!(
                    "{} was written and is not committed; init does not commit \
                     configuration, so run `tasks commit --project {prefix}` to record it",
                    plan.config.display()
                ));
            }
            (root.clone(), Some(derived))
        }
        None => {
            let pred = if root.join(crate::repo::CONFIG_REL).is_file() {
                Project::open(&root)?.predecessor
            } else {
                None
            };
            registry.set_predecessor(&prefix, pred)?;
            let project = Project::init(&root, &prefix, checkout.as_deref())?;
            // A plain init makes the project in-tree or linked: a pairing left from a
            // detached registration would send `locate` to the old records directory
            // (`records_moved`).
            if let Some(dir) = registry.unpair_records(&prefix) {
                warnings.push(format!(
                    "prefix {prefix:?} was paired with {}; the pairing is removed",
                    dir.display()
                ));
            }
            warnings.extend(registry.note_root_change(&prefix, previous, &today)?);
            registry.save()?;
            (project.root, None)
        }
    };
    let refreshed = Project::open(records.as_deref().unwrap_or(&project_root))
        .and_then(|project| super::identity::refresh(&registry, &project, &crate::time::now()))
        .and_then(|report| report.result);
    if let Err(error) = refreshed {
        warnings.push(format!(
            "{}: {error}; run `tasks identity refresh {prefix}` after resolving the cause",
            error.kind()
        ));
    }
    if !skill_installed(&project_root) {
        warnings.push(
            "no tasks skill found at user or project level; install skills/tasks (see README)"
                .into(),
        );
    }
    Ok(Output::Init(InitOut {
        prefix,
        root: project_root.display().to_string(),
        records: records.map(|derived| derived.display().to_string()),
        warnings,
        aliases: Vec::new(),
    }))
}

fn default_prefix(root: &Path) -> Result<String> {
    let name = root
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            Error::Config("cannot derive a prefix from this directory; pass --prefix".into())
        })?;
    let prefix = name
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .take(3)
        .collect::<String>()
        .to_lowercase();
    if !crate::model::is_valid_prefix(&prefix) {
        return Err(Error::Config(format!(
            "derived prefix {prefix:?} is invalid; pass --prefix"
        )));
    }
    Ok(prefix)
}

fn skill_installed(root: &Path) -> bool {
    let mut candidates = vec![root.join(".claude").join(SKILL_REL)];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        candidates.push(home.join(".claude").join(SKILL_REL));
        candidates.push(home.join(".agents").join(SKILL_REL));
    }
    candidates.iter().any(|path| path.is_file())
}

/// A repoint preserves a reachable authority's retirement exactly. If an in-tree
/// checkout was moved away, its destination config is the remaining authority.
fn validate_repointing_retirement(
    registry: &Registry,
    prefix: &str,
    root: &Path,
    records: Option<&Path>,
) -> Result<()> {
    let old_dir = registry
        .records_dir(prefix)
        .or_else(|| registry.project_root(prefix));
    let old_state = old_dir
        .filter(|dir| dir.join(crate::repo::CONFIG_REL).exists())
        .map(|dir| Project::open(dir).map(|project| project.retired))
        .transpose()?;
    let target = records.unwrap_or(root);
    let new_retired = if target.join(crate::repo::CONFIG_REL).exists() {
        Project::open(target)?.retired
    } else {
        None
    };
    match old_state {
        Some(Some(old)) if new_retired.as_ref() != Some(&old) => {
            Err(Error::RetiredProject(format!(
                "{prefix} is retired; init --force requires {} to preserve the exact [retired] table",
                target.display()
            )))
        }
        Some(None) if new_retired.is_some() && registry.records_dir(prefix) != Some(target) => {
            Err(Error::RetiredProject(format!(
                "{prefix} is not retired; cannot repoint to retired target {} with init --force",
                target.display()
            )))
        }
        _ => Ok(()),
    }
}

/// No command writes into a linked checkout (docs/project-operations.md), `init` included:
/// a destination in a repository that a registered project declares as its checkout is
/// refused, whichever of that repository's working trees it is in, because the
/// repository's records already live in that project's root. A detached project's checkout
/// is `records_moved`, naming the `init --records` that pairs it again (decision 6).
fn reject_linked_destination(root: &Path, registry: &Registry) -> Result<()> {
    let Some(tree) = crate::link::GitTree::of(root)? else {
        return Ok(());
    };
    let Some(main) = tree.main_checkout() else {
        return Ok(());
    };
    // A detached project's checkout: its records moved out (decision 6), and pairing the
    // checkout again is `init --records`. Read from the registry, not the scan, so a
    // records directory not on this host yet still refuses.
    for (other, other_root) in &registry.projects {
        if let Some(dir) = registry.records_dir(other)
            && crate::rename::root_identity(other_root)? == main
        {
            let records_root = dir.parent().unwrap_or(dir);
            return Err(Error::RecordsMoved(format!(
                "{other}'s records live at {}; to pair this checkout again run `tasks init \
                 --prefix {other} --records {} --force`",
                dir.display(),
                records_root.display()
            )));
        }
    }
    let owners: Vec<_> = crate::locations::scan_checkouts(registry)
        .strict()?
        .into_iter()
        .filter(|linked| linked.kind == Kind::Linked && linked.checkout == main)
        .map(|linked| linked.prefix)
        .collect();
    if owners.is_empty() {
        return Ok(());
    }
    Err(Error::Config(format!(
        "{} is in {}, the linked checkout of {}; its records live in that project's root \
         (`tasks where` names it), and nothing is written into the code tree",
        root.display(),
        main.display(),
        owners.join(" and ")
    )))
}

/// The git tree of `dir` (canonical), refused unless `dir` is the main checkout of its
/// repository: the preamble `validate_checkout` and `validate_records` share. `refuse`
/// wraps the flag-specific wording around the reason.
fn main_checkout(dir: &Path, refuse: impl FnOnce(String) -> Error) -> Result<crate::link::GitTree> {
    let Some(tree) = crate::link::GitTree::of(dir)? else {
        return Err(refuse("is not in a git repository".into()));
    };
    if tree.top != dir {
        return Err(refuse(format!(
            "is not the top level of its repository ({})",
            tree.top.display()
        )));
    }
    if !tree.is_main() {
        let main = tree
            .main_checkout()
            .map(|m| m.display().to_string())
            .unwrap_or_default();
        return Err(refuse(format!(
            "is a linked worktree; pass its main checkout {main}"
        )));
    }
    if tree.main_checkout().as_deref() != Some(dir) {
        return Err(refuse(
            "has no main checkout (a bare repository or a separate git dir)".into(),
        ));
    }
    Ok(tree)
}

/// Whether `dir` (canonical, in the git tree `tree`) overlaps another project's registered
/// directory `other`: containment either way, or the same repository (a shared common git
/// directory, so a worktree stored outside the checkout is still its code tree). A
/// directory that does not exist cannot overlap.
fn overlaps(dir: &Path, tree: &crate::link::GitTree, other: &Path) -> Result<bool> {
    Ok(nests(dir, other)? || shares_repository(tree, other)?)
}

/// Whether `dir` (canonical, or absent under a canonical parent) contains `other` or lies
/// inside it. An `other` that does not exist cannot.
fn nests(dir: &Path, other: &Path) -> Result<bool> {
    if !other.try_exists()? {
        return Ok(false);
    }
    let other = other.canonicalize()?;
    Ok(dir.starts_with(&other) || other.starts_with(dir))
}

/// Whether `dir` is inside `holder` (canonical). A `dir` that does not exist is not.
fn lies_inside(dir: &Path, holder: &Path) -> Result<bool> {
    Ok(dir.try_exists()? && dir.canonicalize()?.starts_with(holder))
}

/// Whether `other` is in the repository of `tree`: the same common git directory, from
/// any of its worktrees. An `other` that does not exist is in none.
fn shares_repository(tree: &crate::link::GitTree, other: &Path) -> Result<bool> {
    if !other.try_exists()? {
        return Ok(false);
    }
    Ok(crate::link::GitTree::of(&other.canonicalize()?)?
        .is_some_and(|theirs| theirs.common == tree.common))
}

/// Whether `records_root` (canonical) itself belongs to `tree`'s repository, including a
/// bare-repository store whose root is not a working tree. Uses `--git-common-dir` without
/// `--show-toplevel`, and treats any non-repository or broken git metadata on
/// `records_root` as `false` (fail-closed, so an overlapping sibling refuses as `config`
/// instead of surfacing an unrelated metadata error).
fn records_root_shares_repository(
    tree: &crate::link::GitTree,
    records_root: &Path,
) -> Result<bool> {
    let output = match crate::git::at(records_root)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
    {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return match records_root.metadata() {
                Ok(_) => Ok(false),
                Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => {
                    Err(Error::Io(format!(
                        "{} disappeared before git rev-parse could run in it",
                        records_root.display()
                    )))
                }
                Err(other) => Err(other.into()),
            };
        }
        Err(error) => return Err(error.into()),
    };
    if !output.status.success() {
        return Ok(false);
    }
    let Some(line) = output
        .stdout
        .split(|byte| *byte == b'\n')
        .find(|line| !line.is_empty())
    else {
        return Ok(false);
    };
    let Ok(common) = crate::link::path_from_git(line).canonicalize() else {
        return Ok(false);
    };
    Ok(common == tree.common)
}

/// Linked checkout (docs/project-operations.md): the checkout must be the main checkout of a git repository that
/// keeps no records, outside every registered project's tree, not containing this
/// project, and declared by no other project.
fn validate_checkout(
    root: &Path,
    checkout: &Path,
    registry: &Registry,
    prefix: &str,
) -> Result<PathBuf> {
    let refuse = |why: String| {
        Err(Error::Config(format!(
            "--checkout {}: {why}",
            checkout.display()
        )))
    };
    let Ok(checkout) = checkout.canonicalize() else {
        return refuse("does not exist".into());
    };
    let tree = main_checkout(&checkout, |why| {
        Error::Config(format!("--checkout {}: {why}", checkout.display()))
    })?;
    if checkout.join(crate::repo::CONFIG_REL).exists() {
        return refuse("keeps records in-tree".into());
    }
    // Repository identity, not only containment: a worktree of this repository stored
    // anywhere (`.worktrees` linked into separate storage) is still its code tree.
    if root.starts_with(&checkout)
        || crate::link::GitTree::of(root)?.is_some_and(|here| here.common == tree.common)
    {
        return refuse("holds this project; records must live outside the code tree".into());
    }
    // A registered project in any working tree of this repository, wherever that tree is
    // stored, already gives the repository an identity: containment misses a worktree
    // stored outside the checkout, so the common git directory decides (plan review
    // round 2). A nested repository inside the checkout's tree is caught by containment.
    for (other, other_root) in &registry.projects {
        if other == prefix || !other_root.try_exists()? {
            continue;
        }
        if overlaps(&checkout, &tree, other_root)? {
            return refuse(format!(
                "overlaps registered project {other} ({}): that project already keeps this \
                 repository's records",
                other_root.display()
            ));
        }
    }
    if crate::link::holds_records(registry, &tree)? {
        return refuse("keeps records in-tree".into());
    }
    let taken: Vec<_> = crate::locations::scan_checkouts(registry)
        .strict()?
        .into_iter()
        .filter(|linked| linked.prefix != prefix && linked.checkout == checkout)
        .map(|linked| linked.prefix)
        .collect();
    if !taken.is_empty() {
        return Err(Error::CheckoutConflict(format!(
            "{} is already the checkout of {}",
            checkout.display(),
            taken.join(" and ")
        )));
    }
    Ok(checkout)
}

/// Validated records root and derived `<records-root>/<prefix>` entry, resolved without
/// consulting the registry or opening any config file in the target directory.
struct ResolvedRecords {
    named: PathBuf,
    records_root: PathBuf,
    derived: PathBuf,
    exists: bool,
}

/// Resolves `--records <records_root>` and validates `<records-root>/<prefix>` before any
/// config open: refuses a nonexistent or non-directory records root, and a derived entry
/// that is a file, a broken symlink (dangling or looping), or a symlink whose resolved
/// target is not named `prefix`.
fn resolve_records_entry(
    root: &Path,
    records_root: &Path,
    prefix: &str,
) -> Result<ResolvedRecords> {
    let named = root.join(records_root);
    let records_root = match named.canonicalize() {
        Ok(dir) if dir.is_dir() => dir,
        Ok(_) => {
            return Err(Error::Config(format!(
                "--records {}: is not a directory",
                named.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::Config(format!(
                "--records {}: does not exist",
                named.display()
            )));
        }
        Err(error) => return Err(error.into()),
    };
    let entry = records_root.join(prefix);
    let symlink_meta = match entry.symlink_metadata() {
        Ok(meta) => Some(meta),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let is_symlink = symlink_meta
        .as_ref()
        .is_some_and(|meta| meta.file_type().is_symlink());
    let exists = match std::fs::metadata(&entry) {
        Ok(meta) => {
            if !meta.is_dir() {
                return Err(Error::Config(format!(
                    "--records {}: {} exists and is not a directory",
                    named.display(),
                    entry.display()
                )));
            }
            true
        }
        Err(error)
            if is_symlink
                && (matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) || error.raw_os_error() == Some(libc::ELOOP)) =>
        {
            let target = std::fs::read_link(&entry)?;
            let reason = if error.raw_os_error() == Some(libc::ELOOP) {
                "is a symlink loop to"
            } else {
                "is a dangling symlink to"
            };
            return Err(Error::Config(format!(
                "--records {}: {} {reason} {}",
                named.display(),
                entry.display(),
                target.display()
            )));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.into()),
    };
    let derived = if exists {
        let canonical = entry.canonicalize()?;
        if !crate::registry::records_dir_matches_prefix(&canonical, prefix) {
            let link = if is_symlink {
                "is a symlink to"
            } else {
                "resolves to"
            };
            return Err(Error::Config(format!(
                "--records {}: {} {link} {}, whose name is not {prefix:?}; a pairing is \
                 <records-root>/<prefix>",
                named.display(),
                entry.display(),
                canonical.display()
            )));
        }
        canonical
    } else {
        entry
    };
    Ok(ResolvedRecords {
        named,
        records_root,
        derived,
        exists,
    })
}

/// Current contract (docs/project-operations.md): `root`, the checkout running `init --records`, must be the
/// main checkout of a git repository that keeps no records in its working tree or index,
/// overlapping no other registered project, and declared by no other prefix; the records
/// directory `<records_root>/<prefix>` must lie outside its repository, neither contain nor
/// lie inside another registered project's root or records directory, and be in no other
/// project's code repository. Projects may share one records root, and its repository.
/// Returns that directory, canonical when it
/// exists and otherwise under the canonical records root; a derived path that exists as
/// a file, a broken symlink, or a symlink whose resolved target is not named `prefix`
/// is refused by `resolve_records_entry` before any config is opened, and nothing is
/// created here, so every refusal before `run` creates it leaves no trace. `run` has
/// checked that `prefix` is valid, so it is one path component.
fn validate_records(
    root: &Path,
    resolved: ResolvedRecords,
    registry: &Registry,
    prefix: &str,
) -> Result<PathBuf> {
    let ResolvedRecords {
        named,
        records_root,
        derived,
        exists,
    } = resolved;
    let refuse = |why: String| {
        Err(Error::Config(format!(
            "--records: {} {why}",
            root.display()
        )))
    };
    let tree = main_checkout(root, |why| {
        Error::Config(format!("--records: {} {why}", root.display()))
    })?;
    // The derived directory need not exist yet; its nearest existing ancestor carries its
    // repository identity.
    let records_tree = crate::link::GitTree::of(if exists { &derived } else { &records_root })?;
    if derived.starts_with(root)
        || root.starts_with(&derived)
        || records_tree
            .as_ref()
            .is_some_and(|theirs| theirs.common == tree.common)
    {
        return Err(Error::Config(format!(
            "--records {}: {} is in this checkout's repository; records must live outside \
             the code tree",
            named.display(),
            derived.display()
        )));
    }
    if root.join(crate::repo::CONFIG_REL).is_file() || crate::link::config_in_index(&tree.top)? {
        return Err(Error::RecordsInTree(format!(
            "{}: tasks/.config.toml is in the working tree or the index; `git rm -r tasks` \
             (and the docs you are moving) first, then rerun; a staged deletion is allowed",
            root.display()
        )));
    }
    let declared = crate::locations::scan_declared_checkouts(registry, prefix).strict()?;
    let mut taken: Vec<_> = declared
        .iter()
        .filter(|linked| linked.prefix != prefix && linked.checkout == root)
        .map(|linked| linked.prefix.clone())
        .collect();
    for (other, other_root) in &registry.projects {
        if other != prefix
            && registry.records_dir(other).is_some()
            && crate::rename::root_identity(other_root)? == root
            && !taken.contains(other)
        {
            taken.push(other.clone());
        }
    }
    if !taken.is_empty() {
        return Err(Error::CheckoutConflict(format!(
            "{} is already the checkout of {}",
            root.display(),
            taken.join(" and ")
        )));
    }
    let mut in_store_repository: Option<bool> = None;
    // A repository nested in, or holding, another project's tree would be reached by the
    // walk up to that project's config before the pairing; one sharing a common git
    // directory with it is the same repository (validate_checkout's overlap rule). A
    // records directory nested with another project's tree would likewise be reached by
    // that walk first. The derived directory is compared, never the records root, which
    // holds every sibling. Siblings share the records repository, so that repository is
    // compared only with the other projects' code: a records root in a worktree of one,
    // stored outside its checkout, would put these records in its history.
    for other in registry.projects.keys() {
        if other == prefix {
            continue;
        }
        let dirs = registry
            .project_root(other)
            .into_iter()
            .chain(registry.records_dir(other));
        for dir in dirs {
            if overlaps(root, &tree, dir)? || nests(&derived, dir)? {
                return refuse(format!(
                    "overlaps registered project {other} at {}",
                    dir.display()
                ));
            }
        }
        let Some(records_tree) = &records_tree else {
            continue;
        };
        // Its code is the checkout it declares and its registered root, which differ for a
        // detached project whose relocation is pending here. Two roots are records instead:
        // a linked project's, and that of an entry of this store (an in-tree one inside a
        // records root that itself shares this repository). Read the records root's
        // repository lazily so a bare-repository store or broken root metadata never fails
        // an init when no sibling root shares the derived directory's repository.
        let linked = declared.iter().find(|linked| linked.prefix == *other);
        if let Some(checkout) = linked.map(|linked| linked.checkout.as_path())
            && shares_repository(records_tree, checkout)?
        {
            return refuse(format!(
                "overlaps registered project {other} at {}",
                checkout.display()
            ));
        }
        if let Some(other_root) = registry.project_root(other)
            && linked.is_none_or(|linked| linked.kind != crate::repo::Kind::Linked)
            && shares_repository(records_tree, other_root)?
        {
            let store_entry = if registry.records_dir(other).is_none()
                && lies_inside(other_root, &records_root)?
            {
                match in_store_repository {
                    Some(value) => value,
                    None => {
                        let value = records_root_shares_repository(records_tree, &records_root)?;
                        in_store_repository = Some(value);
                        value
                    }
                }
            } else {
                false
            };
            if !store_entry {
                return refuse(format!(
                    "overlaps registered project {other} at {}",
                    other_root.display()
                ));
            }
        }
    }
    Ok(derived)
}

/// Whether `dir` is inside a git working tree; a missing git executable counts as outside.
fn inside_git(dir: &Path) -> bool {
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}
