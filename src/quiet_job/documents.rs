//! The documents approvals pin: which copy a job would read, and whether it still holds
//! the approved bytes. Places are tried in a fixed order and the first that has the file
//! decides, so an unchanged copy further along never hides a changed one. Only an absent
//! file moves on to the next place; one that cannot be read leaves the answer unknown.

use super::checks::on_one_line;
use super::declaration::PinSubject;
use crate::entries::{CommitPinSubject, DigestPinSubject};
use crate::pin::{InputInvalidReason, file_sha256};
use crate::registry::Registry;
use crate::repo::Project;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// Where one job's documents can be: around its directory, then in its project.
pub(super) struct Documents<'a> {
    pub project: &'a Project,
    pub registry: &'a Registry,
    pub cwd: &'a Path,
}

/// Why nothing can be said about a document here.
type Unread = String;

const NOWHERE: &str = "no repository here has it at that commit";

/// The copy of a document the job would read.
pub(super) struct Copy {
    /// The directory the pin's path was read from.
    base: PathBuf,
    /// Whether it is the one approved.
    pub unchanged: bool,
}

/// The digests a pin's bytes go by here.
#[derive(Default)]
pub(super) struct Digests {
    known: BTreeSet<String>,
    /// The copy at its path, when Git could not say whether it is the same file, and why.
    possible: Option<(String, Unread)>,
    /// Why no digest can be ruled out: what the pin names, or the copy, cannot be read.
    unread: Option<Unread>,
    /// Set when the file is no longer at its path, so it may be under another name.
    moved: Option<Moved>,
}

/// A file Git has at a commit and no place has at its path.
struct Moved {
    holder: PathBuf,
    object: String,
}

impl Digests {
    pub(super) fn of(sha256: &str) -> Digests {
        Digests {
            known: BTreeSet::from([sha256.to_string()]),
            ..Digests::default()
        }
    }

    pub(super) fn unread(why: impl Into<Unread>) -> Digests {
        Digests {
            unread: Some(why.into()),
            ..Digests::default()
        }
    }

    /// Whether both are known to be the same bytes.
    pub(super) fn is(&self, other: &Digests) -> bool {
        !self.known.is_disjoint(&other.known)
    }

    /// Why it cannot be told that they are different bytes, when they may be the same.
    pub(super) fn may_be(&self, other: &Digests) -> Option<Unread> {
        let unread = self.unread.as_ref().or(other.unread.as_ref());
        unread
            .or_else(|| self.possibly(other))
            .or_else(|| other.possibly(self))
            .cloned()
    }

    fn possibly(&self, other: &Digests) -> Option<&Unread> {
        let (sha256, why) = self.possible.as_ref()?;
        let possible = other.possible.as_ref().map(|(sha256, _)| sha256);
        (other.known.contains(sha256) || possible == Some(sha256)).then_some(why)
    }
}

impl Documents<'_> {
    /// The copy the job would read, compared with the one approved.
    pub(super) fn copy(&self, pin: &PinSubject) -> Result<Copy, Unread> {
        if !self.cwd.is_dir() {
            return Err("the job's directory is not here".into());
        }
        match pin {
            PinSubject::Commit(pin) => self.commit_copy(pin),
            PinSubject::Digest(pin) => self.digest_copy(pin),
        }
    }

    /// The directory a copy was read from, when that is not the job's own.
    pub(super) fn elsewhere<'a>(&self, copy: &'a Copy) -> Option<&'a Path> {
        let own = self.cwd.canonicalize().ok();
        (copy.base.canonicalize().ok() != own).then_some(copy.base.as_path())
    }

    /// Every digest the bytes a commit pin names go by here: as Git stores them, and as it
    /// checked them out where the job reads them.
    pub(super) fn digests(&self, pin: &CommitPinSubject) -> Digests {
        let places = match self.commit_places(&pin.repo) {
            Ok(places) => places,
            Err(why) => return Digests::unread(why),
        };
        let Some((holder, approved)) = committed(&places, pin) else {
            return Digests::unread(NOWHERE);
        };
        let mut digests = Digests::of(&approved.sha256);
        let copy = places.iter().find_map(|top| {
            let sha256 = bytes_in(top, &pin.path).transpose()?;
            (!unrelated(top, holder, &pin.commit)).then_some((top, sha256))
        });
        let moved = Moved {
            holder: holder.to_path_buf(),
            object: approved.object,
        };
        match copy {
            None => digests.moved = Some(moved),
            Some((_, Err(why))) => digests.unread = Some(why),
            Some((_, Ok(sha256))) if sha256 == approved.sha256 => {}
            Some((top, Ok(sha256))) => match stored_as(top, holder, &pin.path, &moved.object) {
                Ok(true) => {
                    digests.known.insert(sha256);
                }
                Ok(false) => digests.moved = Some(moved),
                Err(why) => digests.possible = Some((sha256, why)),
            },
        }
        digests
    }

    /// Whether the copy `cited` holds is the file `declined` names under another name. Git
    /// is asked to store it as it stored that file, by the attributes of that commit.
    pub(super) fn is_moved(
        &self,
        cited: &DigestPinSubject,
        declined: &CommitPinSubject,
        digests: &Digests,
    ) -> Result<bool, Unread> {
        let Some(moved) = &digests.moved else {
            return Ok(false);
        };
        // One that is not here, or was changed, already keeps the job out by its own row.
        let Some(copy) = self.digest_copy(cited).ok().filter(|copy| copy.unchanged) else {
            return Ok(false);
        };
        let file = copy.base.join(&cited.path);
        let from = [format!("--attr-source={}", declined.commit).into()];
        let object = object_of(&moved.holder, &from, Path::new(&declined.path), &file)?;
        Ok(object == moved.object)
    }

    fn digest_copy(&self, pin: &DigestPinSubject) -> Result<Copy, Unread> {
        for base in self.digest_bases()? {
            if let Some(sha256) = copy_in(&base, &pin.path)? {
                let unchanged = sha256 == pin.sha256;
                return Ok(Copy { base, unchanged });
            }
        }
        Err("no place has it".into())
    }

    /// A digest pin names no repository: its path starts at the project's directory or at
    /// its repository's top, here in the job's checkout before the project's own.
    fn digest_bases(&self) -> Result<Vec<PathBuf>, Unread> {
        let checkout = &self.project.checkout;
        let own = toplevel(checkout)?;
        let within = own
            .as_deref()
            .and_then(|top| below(checkout, top))
            .unwrap_or_default();
        let around = self.checkouts_around_cwd()?;
        let mut bases = Vec::new();
        for top in own_first(&around, own.as_deref()) {
            bases.push(top.join(&within));
            bases.push(top.clone());
        }
        if around.is_empty() {
            if below(self.cwd, checkout).is_some() {
                bases.push(checkout.clone());
            }
            for dir in self.directories_above_cwd()? {
                bases.push(dir.join(&within));
                bases.push(dir);
            }
        }
        bases.push(self.cwd.to_path_buf());
        for dir in [checkout, &self.project.records] {
            bases.push(dir.clone());
            bases.extend(toplevel(dir)?);
        }
        Ok(bases)
    }

    /// A commit pin belongs to the repositories that share its commit's history, so a
    /// checkout that has not fetched the commit still counts and a namesake elsewhere does
    /// not. Its path starts at the repository's top.
    fn commit_copy(&self, pin: &CommitPinSubject) -> Result<Copy, Unread> {
        let places = self.commit_places(&pin.repo)?;
        let (holder, approved) = committed(&places, pin).ok_or(NOWHERE)?;
        let copy = compared_copy(&places, holder, &approved, pin)?;
        copy.ok_or_else(|| "no place has it".into())
    }

    fn commit_places(&self, label: &str) -> Result<Vec<PathBuf>, Unread> {
        let mut places = self.checkouts_around_cwd()?;
        if places.is_empty() {
            places = self.directories_above_cwd()?;
        }
        let mut dirs = vec![self.project.checkout.clone(), self.project.records.clone()];
        dirs.extend(self.labelled(label));
        for dir in dirs {
            if let Some(top) = toplevel(&dir)?
                && !places.contains(&top)
            {
                places.push(top);
            }
        }
        Ok(places)
    }

    /// Another repository a commit pin's free-text label names: an absolute path, or a
    /// registered `<prefix>` with an optional `:code` or `:records`.
    fn labelled(&self, label: &str) -> Vec<PathBuf> {
        if label.starts_with('/') {
            return vec![label.into()];
        }
        let prefix = label.split_once(':').map_or(label, |(prefix, _)| prefix);
        let canonical = self.registry.canonical_prefix(prefix);
        crate::scope::open_registered(self.registry, canonical, crate::scope::Origin::Prefix)
            .map(|named| vec![named.checkout, named.records])
            .unwrap_or_default()
    }

    /// The checkout that holds `cwd`, then each one around it: a directory inside a
    /// submodule also belongs to the worktree the submodule is in.
    fn checkouts_around_cwd(&self) -> Result<Vec<PathBuf>, Unread> {
        let mut found: Vec<PathBuf> = Vec::new();
        let mut from = Some(self.cwd.to_path_buf());
        while let Some(dir) = from {
            let Some(top) = toplevel(&dir)? else { break };
            from = top.parent().map(Path::to_path_buf);
            found.push(top);
        }
        Ok(found)
    }

    /// `cwd` and each directory above it, for one outside Git: nothing there says where an
    /// exported tree starts. Inside the project they end at its own directory.
    fn directories_above_cwd(&self) -> Result<Vec<PathBuf>, Unread> {
        if !self.cwd.is_dir() {
            return Ok(Vec::new());
        }
        let cwd = self.cwd.canonicalize();
        let cwd = cwd.map_err(|error| format!("the job's directory cannot be read: {error}"))?;
        let inside = below(&cwd, &self.project.checkout);
        let depth = inside.map_or(usize::MAX, |inside| inside.components().count() + 1);
        Ok(cwd.ancestors().take(depth).map(Path::to_path_buf).collect())
    }
}

/// The first of `places` that has the file a commit pin names at that commit.
fn committed<'a>(places: &'a [PathBuf], pin: &CommitPinSubject) -> Option<(&'a Path, Stored)> {
    places
        .iter()
        .find_map(|top| Some((top.as_path(), committed_in(top, pin)?)))
}

/// The copy in the first of `places` that has one, compared with the `approved` one that
/// `holder` stores; `None` when no place has one.
fn compared_copy(
    places: &[PathBuf],
    holder: &Path,
    approved: &Stored,
    pin: &CommitPinSubject,
) -> Result<Option<Copy>, Unread> {
    for top in places {
        let Some(sha256) = copy_in(top, &pin.path).transpose() else {
            continue;
        };
        if unrelated(top, holder, &pin.commit) {
            continue;
        }
        let sha256 = sha256?;
        let unchanged =
            sha256 == approved.sha256 || stored_as(top, holder, &pin.path, &approved.object)?;
        return Ok(Some(Copy {
            base: top.clone(),
            unchanged,
        }));
    }
    Ok(None)
}

/// The checkouts a job reads its project's files from: those of the project at `own`, then
/// the innermost whatever it is.
fn own_first<'a>(around: &'a [PathBuf], own: Option<&Path>) -> Vec<&'a PathBuf> {
    let (Some(own), [_, _, ..]) = (own, around) else {
        return around.iter().collect();
    };
    let mut ordered: Vec<_> = around
        .iter()
        .filter(|top| !unrelated(top, own, "HEAD"))
        .collect();
    ordered.extend(around.first().filter(|top| !ordered.contains(top)));
    ordered
}

/// The digest of the file at `path` under `dir`, or `None` when it has no such entry.
fn copy_in(dir: &Path, path: &str) -> Result<Option<String>, Unread> {
    let copy = dir.join(path);
    match file_sha256(&copy) {
        Ok(sha256) => Ok(Some(sha256)),
        Err(InputInvalidReason::Missing) if !through_dangling_link(&copy, dir) => Ok(None),
        Err(reason) => Err(format!("{} is {}", copy.display(), reason.as_str())),
    }
}

/// The digest of the bytes at `path` under `dir`, or `None` where there are none to have: a
/// directory and a link to nothing count as absent.
fn bytes_in(dir: &Path, path: &str) -> Result<Option<String>, Unread> {
    let copy = dir.join(path);
    match file_sha256(&copy) {
        Ok(sha256) => Ok(Some(sha256)),
        Err(InputInvalidReason::Missing | InputInvalidReason::NotAFile) => Ok(None),
        Err(reason) => Err(format!("{} is {}", copy.display(), reason.as_str())),
    }
}

fn through_dangling_link(copy: &Path, dir: &Path) -> bool {
    copy.ancestors()
        .take_while(|entry| *entry != dir)
        .any(|entry| entry.symlink_metadata().is_ok() && entry.metadata().is_err())
}

/// A file as Git stores it.
struct Stored {
    object: String,
    sha256: String,
}

/// The file a commit pin names. A stored link is followed, as reading the path would.
fn committed_in(top: &Path, pin: &CommitPinSubject) -> Option<Stored> {
    let mut child = git(top, &["cat-file", "--batch", "--follow-symlinks", "-z"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let asked = write!(child.stdin.take()?, "{}:{}\0", pin.commit, pin.path);
    let output = child.wait_with_output().ok()?;
    asked.ok().filter(|()| output.status.success())?;
    // `<id> blob <size>`, a newline and the bytes; anything else names no file.
    let end = output.stdout.iter().position(|byte| *byte == b'\n')?;
    let (header, rest) = output.stdout.split_at(end);
    let header = std::str::from_utf8(header).ok()?;
    let (object, size) = header.split_once(" blob ")?;
    let bytes = rest.get(1..=size.parse().ok()?)?;
    Some(Stored {
        object: object.to_string(),
        sha256: format!("{:x}", Sha256::digest(bytes)),
    })
}

/// Whether Git would store the file at `path` under `top` as `object`: line endings and
/// filters can make the bytes it checked out differ from those it holds.
fn stored_as(top: &Path, holder: &Path, path: &str, object: &str) -> Result<bool, Unread> {
    let copy = top.join(path);
    let copy = copy
        .canonicalize()
        .map_err(|error| uncompared(&copy, &error.to_string()))?;
    // Attributes go by the file's own path, not by that of a link to it.
    let Some(own) = below(&copy, top) else {
        return Ok(false);
    };
    Ok(object_of(top, &repository(top, holder)?, &own, &copy)? == object)
}

/// What makes Git judge a tree outside Git by the repository at `holder`; nothing for a
/// checkout, which has its own.
fn repository(top: &Path, holder: &Path) -> Result<Vec<OsString>, Unread> {
    if toplevel(top)?.is_some() {
        return Ok(Vec::new());
    }
    let own = answered(holder, &["rev-parse", "--absolute-git-dir"]);
    let own = own.ok_or_else(|| format!("Git could not read {}", holder.display()))?;
    let mut repository = OsString::from("--git-dir=");
    repository.push(OsStr::from_bytes(own.trim_ascii_end()));
    Ok(vec![repository, "--work-tree=.".into()])
}

/// The object Git, run in `top` with `options`, would store the bytes of `file` as at `path`.
/// The path's filter counts as `required`:
/// Git stores the bytes as they are when an optional one cannot run, and says so only in
/// passing, which would read as another file.
fn object_of(top: &Path, options: &[OsString], path: &Path, file: &Path) -> Result<String, Unread> {
    let asked = |mut command: Command| {
        let output = command.output();
        let output = output.map_err(|error| uncompared(file, &error.to_string()))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(uncompared(file, &on_one_line(&said)));
        }
        Ok(output.stdout)
    };
    let mut attribute = git(top, &[]);
    attribute.args(options);
    attribute.args(["check-attr", "-z", "filter", "--"]);
    attribute.arg(path);
    let said = asked(attribute)?;
    // `<path>`, `filter` and the value, each ended by a NUL.
    let filter = said.split(|byte| *byte == 0).nth(2).unwrap_or_default();
    let mut hash = git(top, &[]);
    hash.args(options);
    if !matches!(filter, b"unspecified" | b"unset" | b"set") {
        // Taken from the environment, so that a name may hold a `=`.
        let mut required = OsString::from("--config-env=filter.");
        required.push(OsStr::from_bytes(filter));
        required.push(".required=TASKS_FILTER_REQUIRED");
        hash.env("TASKS_FILTER_REQUIRED", "true").arg(required);
    }
    let mut attributes = OsString::from("--path=");
    attributes.push(path);
    hash.arg("hash-object").arg(attributes).arg("--").arg(file);
    let object = asked(hash)?;
    Ok(String::from_utf8_lossy(object.trim_ascii_end()).into_owned())
}

fn uncompared(file: &Path, why: &str) -> Unread {
    format!("Git could not compare {}: {why}", file.display())
}

/// Whether `top` is known to be another repository than the one at `holder`, whose
/// `commit` it lacks: neither history is cut short, and they start at different commits.
fn unrelated(top: &Path, holder: &Path, commit: &str) -> bool {
    let has = |commit: &str| answered(top, &["cat-file", "-e", commit]).is_some();
    let whole = |dir: &Path| {
        answered(dir, &["rev-parse", "--is-shallow-repository"])
            .is_some_and(|out| out == b"false\n")
    };
    if top == holder || commit != "HEAD" && has(commit) || !whole(top) || !whole(holder) {
        return false;
    }
    let roots = answered(holder, &["rev-list", "--max-parents=0", commit]).unwrap_or_default();
    let roots = String::from_utf8_lossy(&roots);
    !roots.is_empty() && !roots.lines().any(has)
}

/// `dir`'s path below `top`; `None` when it is not there.
fn below(dir: &Path, top: &Path) -> Option<PathBuf> {
    let (dir, top) = (dir.canonicalize().ok()?, top.canonicalize().ok()?);
    dir.strip_prefix(top).ok().map(Path::to_path_buf)
}

/// The top of the checkout that holds `dir`; `None` for one that is absent or outside Git.
fn toplevel(dir: &Path) -> Result<Option<PathBuf>, Unread> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let unread = |why: String| format!("Git could not read {}: {why}", dir.display());
    let output = git(dir, &["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|error| unread(error.to_string()))?;
    if output.status.success() {
        let text = String::from_utf8(output.stdout).map_err(|error| unread(error.to_string()))?;
        return Ok(Some(PathBuf::from(text.trim_end_matches('\n'))));
    }
    // A broken link to a repository says "not a git repository: <path>" instead.
    let said = on_one_line(&String::from_utf8_lossy(&output.stderr));
    if said.contains("not a git repository (or any") {
        Ok(None)
    } else {
        Err(unread(said))
    }
}

/// What Git printed, when it succeeded.
fn answered(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let done = |output: &Output| output.status.success();
    let output = git(dir, args).output().ok().filter(done)?;
    Some(output.stdout)
}

/// A partial clone would otherwise fetch a missing object from its remote.
fn git(dir: &Path, args: &[&str]) -> Command {
    let mut command = crate::git::at(dir);
    command.env("GIT_NO_LAZY_FETCH", "1").args(args);
    command
}
