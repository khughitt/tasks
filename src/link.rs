//! Linked checkouts: a path's git facts and the registered project whose `[checkout]`
//! names its repository (docs/project-operations.md), and
//! the detached project whose registered root is that repository's main checkout
//! (docs/project-operations.md).

use crate::error::{Error, Result};
use crate::registry::Registry;
use crate::repo::{Kind, Project};
use std::path::{Path, PathBuf};

/// A path git printed, kept as the bytes git wrote: a path need not be UTF-8, and a lossy
/// decode names a different, usually missing, path.
pub fn path_from_git(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// git's view of a directory, canonical: the repository's common git directory.
#[derive(Debug, Clone, PartialEq)]
pub struct GitTree {
    pub top: PathBuf,
    pub common: PathBuf,
    pub git_dir: PathBuf,
}

impl GitTree {
    /// `None` when git says `dir` is not inside a repository and no ancestor git
    /// examined (below its ceilings and filesystem boundary) has a `.git` marker, or
    /// there is no git executable; broken metadata is an `io` error naming the nearest
    /// marker, typed `EmptyGitMarker` when that marker is an empty directory.
    /// `LC_ALL=C` pins the message matched, as `Project::git_toplevel` does. One line per requested fact, in
    /// the order of the flags.
    pub fn of(dir: &Path) -> Result<Option<GitTree>> {
        let output = match crate::git::at(dir)
            .args([
                "rev-parse",
                "--path-format=absolute",
                "--show-toplevel",
                "--git-common-dir",
                "--absolute-git-dir",
            ])
            .output()
        {
            Ok(output) => output,
            // A spawn `NotFound` is a missing git executable only while `dir` still
            // exists: git runs in it, so a directory that vanished fails the same way.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return match dir.metadata() {
                    Ok(_) => Ok(None),
                    Err(gone) if gone.kind() == std::io::ErrorKind::NotFound => {
                        Err(Error::Io(format!(
                            "{} disappeared before git rev-parse could run in it",
                            dir.display()
                        )))
                    }
                    Err(other) => Err(other.into()),
                };
            }
            Err(error) => return Err(error.into()),
        };
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let failed = format!(
                "git rev-parse in {} failed ({}): {}",
                dir.display(),
                output.status,
                stderr.trim()
            );
            if stderr.contains("not a git repository") {
                // A failed discovery names its scope `(or any …)`; a rejected gitdir
                // target names its path directly, without a discovery boundary.
                let discovery = stderr.contains("not a git repository (or any");
                let start = dir.canonicalize()?;
                let mut stops = Vec::new();
                if discovery {
                    stops.extend(ceilings(&start));
                    stops.extend(mount_point(&stderr));
                }
                // Only the directories git examined: those strictly below every stop.
                let examined = start.ancestors().take_while(|ancestor| {
                    stops
                        .iter()
                        .all(|stop| ancestor.starts_with(stop) && ancestor != stop)
                });
                // Every marker git examined, nearest first: git walks past a `.git` that
                // is not a repository, so one broken marker anywhere in the examined range
                // is broken metadata even when a nearer one is merely empty.
                let mut markers = Vec::new();
                for ancestor in examined {
                    let candidate = ancestor.join(".git");
                    match candidate.symlink_metadata() {
                        Ok(metadata) => markers.push((candidate, metadata)),
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                if markers.is_empty() {
                    return Ok(None);
                }
                if discovery {
                    let mut nearest_empty = None;
                    for (marker, metadata) in markers {
                        let empty = if metadata.is_dir() {
                            std::fs::read_dir(&marker).map(|mut entries| entries.next().is_none())
                        } else {
                            Ok(false)
                        };
                        if !matches!(empty, Ok(true)) {
                            return Err(Error::Io(format!(
                                "{failed}; {}",
                                obstruction(&marker, &empty)
                            )));
                        }
                        nearest_empty.get_or_insert(marker);
                    }
                    let marker = nearest_empty.expect("at least one marker was examined");
                    let detail = format!("{failed}; {}", obstruction(&marker, &Ok(true)));
                    return Err(Error::EmptyGitMarker { marker, detail });
                }
            }
            if let Some(orphan) = orphaned(dir, &stderr) {
                return Err(orphan);
            }
            return Err(Error::Io(failed));
        }
        let mut lines = output
            .stdout
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(|line| path_from_git(line).canonicalize());
        let mut next = || -> Result<PathBuf> {
            lines
                .next()
                .ok_or_else(|| {
                    Error::Io(format!(
                        "git rev-parse in {} printed too little",
                        dir.display()
                    ))
                })?
                .map_err(Error::from)
        };
        Ok(Some(GitTree {
            top: next()?,
            common: next()?,
            git_dir: next()?,
        }))
    }

    /// This working tree is the main checkout, not a linked worktree.
    pub fn is_main(&self) -> bool {
        self.git_dir == self.common
    }

    /// Every working tree of the repository, canonical where it still exists, main first.
    pub fn worktrees(&self) -> Result<Vec<PathBuf>> {
        let output = crate::git::at(&self.top)
            .args(["worktree", "list", "--porcelain", "-z"])
            .output()?;
        if !output.status.success() {
            return Err(Error::Io(format!(
                "git worktree list in {} failed: {}",
                self.top.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(output
            .stdout
            .split(|byte| *byte == 0)
            .filter_map(|field| field.strip_prefix(b"worktree "))
            .map(|listed| {
                let listed = path_from_git(listed);
                listed.canonicalize().unwrap_or(listed)
            })
            .collect())
    }

    /// The repository's main checkout: the common directory's parent when that is a
    /// `.git` directory. `None` for a bare repository or a separate git dir.
    pub fn main_checkout(&self) -> Option<PathBuf> {
        if self.common.file_name()? != ".git" {
            return None;
        }
        self.common.parent().map(Path::to_path_buf)
    }
}

/// `GIT_CEILING_DIRECTORIES` as git's discovery reads it (setup.c): absolute entries,
/// resolved through symlinks until an empty entry and taken as written after it, where
/// git compares bytes and forgives one trailing `/`. Git skips an entry it cannot
/// resolve, and one that is not a proper ancestor of `start` bounds nothing, so neither
/// is a stop.
fn ceilings(start: &Path) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let Some(list) = std::env::var_os("GIT_CEILING_DIRECTORIES") else {
        return Vec::new();
    };
    let mut resolve = true;
    let mut stops = Vec::new();
    for entry in std::env::split_paths(&list) {
        if entry.as_os_str().is_empty() {
            resolve = false;
            continue;
        }
        if !entry.is_absolute() {
            continue;
        }
        let ceiling = if resolve {
            match entry.canonicalize() {
                Ok(ceiling) => ceiling,
                Err(_) => continue,
            }
        } else {
            let written = entry.as_os_str().as_bytes();
            let written = match written.strip_suffix(b"/") {
                Some(trimmed) if !trimmed.is_empty() => trimmed,
                _ => written,
            };
            let under = start.as_os_str().as_bytes();
            let proper = written == b"/"
                || (under.starts_with(written) && under.get(written.len()) == Some(&b'/'));
            if !proper {
                continue;
            }
            PathBuf::from(std::ffi::OsStr::from_bytes(written))
        };
        if start.starts_with(&ceiling) && start != ceiling {
            stops.push(ceiling);
        }
    }
    stops
}

/// The filesystem boundary git stopped at, from its `LC_ALL=C` message
/// `not a git repository (or any parent up to mount point <dir>)`; git never examined
/// `<dir>` or anything above it.
fn mount_point(stderr: &str) -> Option<PathBuf> {
    let (_, rest) = stderr.split_once("(or any parent up to mount point ")?;
    let line = rest.lines().next()?;
    line.strip_suffix(')').map(PathBuf::from)
}

/// After git rejected `dir`: `worktree_orphaned` when the nearest `.git` at or above it
/// is a gitfile (`gitdir: <path>`, relative to the marker's directory when relative)
/// whose target does not exist, and git's message names that gitfile (git 2.56:
/// `gitfile does not point to a valid repository: <marker>`) or its target (older git:
/// `not a git repository: <target>`), each as the tail of a line, so a failure git had
/// for another reason (a bare repository below the worktree, whose quoted path may
/// contain the gitdir text or the target) is never renamed. Read through a `.git` symlink, or
/// past an empty `.git` directory git skips, the probe finds no gitfile and git's `io`
/// stands. Every other outcome (no marker, a `.git` directory, an
/// unreadable or unparseable gitfile, a target that exists, a target `lstat` cannot
/// read) is `None`, and git's own failure stands: corruption and permission failures are
/// never read as absence. A missing target also follows a main checkout moved without
/// `git worktree repair` or a deleted main repository, so the detail names both.
fn orphaned(dir: &Path, stderr: &str) -> Option<Error> {
    use std::os::unix::ffi::OsStrExt;
    let start = dir.canonicalize().ok()?;
    let mut nearest = None;
    for ancestor in start.ancestors() {
        let marker = ancestor.join(".git");
        match marker.symlink_metadata() {
            Ok(metadata) => {
                nearest = Some((ancestor, marker, metadata));
                break;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return None,
        }
    }
    let (worktree, marker, metadata) = nearest?;
    if !metadata.is_file() {
        return None;
    }
    let text = std::fs::read(&marker).ok()?;
    let written = text.strip_prefix(b"gitdir: ")?;
    let end = written
        .iter()
        .rposition(|byte| *byte != b'\n' && *byte != b'\r')?;
    let written = Path::new(std::ffi::OsStr::from_bytes(&written[..=end]));
    let target = worktree.join(written);
    match target.symlink_metadata() {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => return None,
    }
    // Only a line that ends in `: <marker>` or `: <target>` names them: a path that merely
    // contains one (a bare `vendor.git` beside `gitdir: vendor`) is another failure.
    let named = stderr.lines().any(|line| {
        [marker.as_path(), target.as_path()].iter().any(|path| {
            line.trim_end()
                .strip_suffix(&*path.to_string_lossy())
                .is_some_and(|head| head.ends_with(": "))
        })
    });
    if !named {
        return None;
    }
    let shown = if written.is_absolute() {
        written.display().to_string()
    } else {
        format!("{} ({})", written.display(), target.display())
    };
    Some(Error::WorktreeOrphaned(format!(
        "worktree {0} is orphaned: its .git file points at {shown}, which does not exist; \
         if its main checkout moved, run `git worktree repair {0}` in the main checkout; \
         if the worktree was removed from git, nothing at {0} is tracked any more",
        worktree.display()
    )))
}

/// What to do about the `.git` marker git would not read. Only a directory confirmed
/// empty is offered for removal; anything else may hold repository data, so it is
/// named for inspection and never treated as absent.
fn obstruction(marker: &Path, empty: &std::io::Result<bool>) -> String {
    let parent = marker.parent().unwrap_or(marker);
    let elsewhere = "run tasks from the project's checkout instead (`tasks -C <checkout> ...`; \
                     give `attach` an absolute source, since a relative one resolves against \
                     the current directory)";
    let inspect = format!(
        "or inspect it with `git -C {} status` and repair it; tasks will not treat it as absent",
        parent.display()
    );
    match empty {
        Ok(true) => format!(
            "the nearest .git, {0}, is an empty directory, which git does not take for a \
             repository; {elsewhere}; if no repository belongs at {1}, remove it with \
             `rmdir {0}`",
            marker.display(),
            parent.display()
        ),
        Ok(false) => format!(
            "the nearest .git, {}, is not a repository git can read; {elsewhere}; {inspect}",
            marker.display()
        ),
        Err(error) => format!(
            "the nearest .git, {}, could not be read ({error}); {elsewhere}; {inspect}",
            marker.display()
        ),
    }
}

/// docs/task-model.md step 2: the project registered at `tree`'s main checkout (compared
/// canonically), when `[records]` pairs it, opened from its records directory with
/// `worktree` set to `tree`'s top level. A registered root that holds a config is an
/// in-tree project reached from a worktree without the file, `Ok(None)` as before; one
/// with neither a config nor a pairing is `records_unpaired`.
fn paired_project(registry: &Registry, tree: &GitTree, checking: bool) -> Result<Option<Project>> {
    let Some(main) = tree.main_checkout() else {
        return Ok(None);
    };
    for (prefix, root) in &registry.projects {
        if crate::rename::root_identity(root)? != main {
            continue;
        }
        if registry.records_dir(prefix).is_some() {
            let open = if checking {
                crate::scope::open_registered_config
            } else {
                crate::scope::open_registered
            };
            let mut project = open(registry, prefix, crate::scope::Origin::Prefix)?;
            project.worktree = Some(tree.top.clone());
            return Ok(Some(project));
        }
        if crate::scope::has_config(root)? {
            return Ok(None);
        }
        return Err(records_unpaired(prefix, root));
    }
    Ok(None)
}

/// Current contract (docs/task-model.md): a registered root that holds no config while `[records]` pairs the prefix
/// with nothing (the second host between the sync and its own `init --records`). Never
/// opened as anything; the remedy that pairs it comes first, then the one for a root that
/// truly keeps no records anywhere.
pub fn records_unpaired(prefix: &str, root: &Path) -> Error {
    Error::RecordsUnpaired(format!(
        "{prefix} is registered at {}, which holds no {CONFIG_PATH} and is paired with no \
         records directory; pair it with `tasks init --prefix {prefix} --records \
         <records-root>` run there, or, if {prefix} keeps no records anywhere yet, run \
         `tasks init --prefix {prefix}` there",
        root.display()
    ))
}

/// The project a code tree without a config of its own belongs to: the detached project
/// paired with its main checkout, else the linked project declaring it.
pub fn project_of_tree(registry: &Registry, tree: &GitTree) -> Result<Option<Project>> {
    project_of_tree_inner(registry, tree, false)
}

pub(crate) fn project_of_tree_for_check(
    registry: &Registry,
    tree: &GitTree,
) -> Result<Option<Project>> {
    project_of_tree_inner(registry, tree, true)
}

fn project_of_tree_inner(
    registry: &Registry,
    tree: &GitTree,
    checking: bool,
) -> Result<Option<Project>> {
    match paired_project(registry, tree, checking)? {
        Some(project) => Ok(Some(project)),
        None => linked_project(registry, tree, checking),
    }
}

/// The `records_moved` refusal for `prefix`, whose records live at `dir`.
pub fn records_moved(prefix: &str, dir: &Path) -> Error {
    Error::RecordsMoved(format!(
        "{prefix}'s records live at {}; this tree's tasks/ is read-only history: rebase or \
         merge the branch onto the main branch",
        dir.display()
    ))
}

/// Current contract (docs/task-model.md): an in-tree config whose prefix `[records]` pairs with another directory is
/// a branch that predates the detach. Its `tasks/` is history, never written.
pub fn refuse_moved(registry: &Registry, project: &Project) -> Result<()> {
    if project.kind != Kind::InTree {
        return Ok(());
    }
    // The pairing compares by identity (rename/mod.rs, `dir_identity`): a raw `[records]`
    // value that resolves to this tree's records is not a move.
    match registry.records_dir(&project.prefix) {
        Some(dir) if crate::rename::dir_identity(dir)? != project.records => {
            Err(records_moved(&project.prefix, dir))
        }
        _ => Ok(()),
    }
}

/// The registered linked project whose `[checkout]` is `tree`'s main checkout. Two such
/// projects are `checkout_conflict`. Opened with `worktree` set to `tree`'s top level.
fn linked_project(registry: &Registry, tree: &GitTree, checking: bool) -> Result<Option<Project>> {
    let Some(main) = tree.main_checkout() else {
        return Ok(None);
    };
    let scan = if checking {
        crate::locations::scan_checkouts_for_check(registry)
    } else {
        crate::locations::scan_checkouts(registry)
    };
    let matches: Vec<_> = scan
        .strict()?
        .into_iter()
        .filter(|linked| linked.kind == Kind::Linked && linked.checkout == main)
        .collect();
    match matches.as_slice() {
        [] => Ok(None),
        [one] => {
            let open = if checking {
                crate::scope::open_registered_config
            } else {
                crate::scope::open_registered
            };
            let mut project = open(registry, &one.prefix, crate::scope::Origin::Prefix)?;
            project.worktree = Some(tree.top.clone());
            Ok(Some(project))
        }
        many => Err(Error::CheckoutConflict(format!(
            "{} is declared as the checkout of {}; keep one project's [checkout]",
            main.display(),
            many.iter()
                .map(|l| l.prefix.as_str())
                .collect::<Vec<_>>()
                .join(" and ")
        ))),
    }
}

/// Linked-checkouts decision 5 and : the repository holding `tree` keeps our records
/// when a registered project's config directory (`scope::config_dir`: a detached
/// project's records directory, else its root) is in it (the same common git directory),
/// or its top level holds a `tasks/.config.toml` tracked in `HEAD` as a regular file. Only
/// directories inside one of the repository's working trees can share its common
/// directory, so git runs only for those.
pub fn holds_records(registry: &Registry, tree: &GitTree) -> Result<bool> {
    let worktrees = tree.worktrees()?;
    let dirs = registry
        .projects
        .keys()
        .filter_map(|prefix| crate::scope::config_dir(registry, prefix));
    for dir in dirs {
        if !dir.try_exists()? {
            continue;
        }
        let dir = dir.canonicalize()?;
        if !worktrees.iter().any(|worktree| dir.starts_with(worktree)) {
            continue;
        }
        if GitTree::of(&dir)?.is_some_and(|theirs| theirs.common == tree.common) {
            return Ok(true);
        }
    }
    tracked_config(&tree.top)
}

/// `tasks/.config.toml` is tracked in `HEAD` at `top` as a regular file: `ls-tree` names a
/// `blob` of mode `100644` or `100755`. A tree at that path (which `git cat-file -e`
/// accepts) or a symlink (`120000`) is not a config. A genuinely unborn branch tracks
/// nothing; every other failure to read `HEAD` (a malformed loose ref, a corrupt
/// `packed-refs`) is an `io` error, never "no records".
fn tracked_config(top: &Path) -> Result<bool> {
    let git = |args: &[&str]| {
        let mut command = crate::git::at(top);
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_TRACE") {
                command.env_remove(key);
            }
        }
        command.args(args).output()
    };
    let listed = git(&["ls-tree", "-z", "HEAD", "--", CONFIG_PATH])?;
    if !listed.status.success() {
        if unborn(top)? {
            return Ok(false);
        }
        return Err(Error::Io(format!(
            "git ls-tree HEAD in {} failed: {}",
            top.display(),
            String::from_utf8_lossy(&listed.stderr).trim()
        )));
    }
    // `<mode> SP <type> SP <object> TAB <path> NUL`, or nothing when the path is untracked.
    let entry = String::from_utf8_lossy(&listed.stdout);
    let Some((meta, path)) = entry.trim_end_matches('\0').split_once('\t') else {
        return Ok(false);
    };
    let mut fields = meta.split(' ');
    Ok(path == CONFIG_PATH
        && matches!(
            (fields.next(), fields.next()),
            (Some("100644" | "100755"), Some("blob"))
        ))
}

const CONFIG_PATH: &str = crate::repo::CONFIG_REL;

/// `tasks/.config.toml` is in the index at `top` (docs/project-operations.md): `git
/// ls-files --cached` names it. A staged deletion takes it out, whatever `HEAD` tracks. A
/// failing git run is an `io` error, never "absent". Keep the invoking hook's index:
/// this checks the code commit being made, not the records repository.
pub fn config_in_index(top: &Path) -> Result<bool> {
    let listed = crate::git::at(top)
        .envs(std::env::var_os("GIT_INDEX_FILE").map(|index| ("GIT_INDEX_FILE", index)))
        .args(["ls-files", "-z", "--cached", "--", CONFIG_PATH])
        .output()?;
    if !listed.status.success() {
        return Err(Error::Io(format!(
            "git ls-files in {} failed: {}",
            top.display(),
            String::from_utf8_lossy(&listed.stderr).trim()
        )));
    }
    Ok(!listed.stdout.is_empty())
}

/// `HEAD` names a branch that does not exist yet, and nothing is wrong: `symbolic-ref`
/// resolves `HEAD` to a ref name, and `for-each-ref` on that name lists nothing and says
/// nothing. A malformed loose ref fails `symbolic-ref` ("No such ref: HEAD"), and a
/// corrupt `packed-refs` fails both, so neither reads as unborn (both reproduced in
/// scratch repositories while planning).
fn unborn(top: &Path) -> Result<bool> {
    let git = |args: &[&str]| {
        let mut command = crate::git::at(top);
        // Trace noise must not mask the corrupt-ref warnings checked below.
        for (key, _) in std::env::vars_os() {
            if key.as_encoded_bytes().starts_with(b"GIT_TRACE") {
                command.env_remove(key);
            }
        }
        command.args(args).output()
    };
    let head = git(&["symbolic-ref", "-q", "HEAD"])?;
    if !head.status.success() {
        return Ok(false);
    }
    let name = String::from_utf8_lossy(&head.stdout).trim().to_string();
    let listed = git(&["for-each-ref", "--format=%(refname)", &name])?;
    Ok(listed.status.success() && listed.stdout.is_empty() && listed.stderr.is_empty())
}

/// `to` relative to `from`, both absolute and canonical: the shared prefix dropped, one
/// `..` per remaining component of `from`, then the rest of `to`.
pub fn relative_path(from: &Path, to: &Path) -> PathBuf {
    let from: Vec<_> = from.components().collect();
    let to: Vec<_> = to.components().collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in shared..from.len() {
        out.push("..");
    }
    for component in &to[shared..] {
        out.push(component.as_os_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mount_point_comes_from_gits_boundary_message_only() {
        let stopped = "fatal: not a git repository (or any parent up to mount point /mnt/a b)\n\
                       Stopping at filesystem boundary (GIT_DISCOVERY_ACROSS_FILESYSTEM not set).\n";
        assert_eq!(mount_point(stopped), Some(PathBuf::from("/mnt/a b")));
        let searched = "fatal: not a git repository (or any of the parent directories): .git\n";
        assert_eq!(mount_point(searched), None);
    }

    #[test]
    fn main_checkout_is_the_parent_of_a_dot_git_common_dir_only() {
        let tree = |common: &str| GitTree {
            top: "/r".into(),
            common: common.into(),
            git_dir: common.into(),
        };
        assert_eq!(tree("/r/.git").main_checkout(), Some(PathBuf::from("/r")));
        assert_eq!(
            tree("/srv/r.git").main_checkout(),
            None,
            "a bare repository has none"
        );
    }

    #[test]
    fn relative_path_climbs_then_descends() {
        assert_eq!(
            relative_path(Path::new("/d/o/nexc"), Path::new("/d/code")),
            PathBuf::from("../../code")
        );
        assert_eq!(
            relative_path(Path::new("/d/o"), Path::new("/d/o/x")),
            PathBuf::from("x")
        );
    }

    #[test]
    fn a_directory_that_vanished_is_an_error_not_a_missing_git() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone");
        let error = GitTree::of(&gone).unwrap_err();
        assert_eq!(error.kind(), "io");
        assert!(
            error.to_string().contains(gone.to_str().unwrap()),
            "{error}"
        );
    }

    #[test]
    fn outside_a_repository_there_is_no_tree() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(GitTree::of(dir.path()).unwrap(), None);
    }
}
