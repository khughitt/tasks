//! The documents approvals pin: which copy a job would read, and whether it still holds
//! the approved bytes. Places are tried in a fixed order and the first that has the file
//! decides, so an unchanged copy further along never hides a changed one. Only an absent
//! file moves on to the next place; one that cannot be read leaves the answer unknown.

use super::declaration::PinSubject;
use crate::entries::{CommitPinSubject, DigestPinSubject};
use crate::pin::{InputInvalidReason, file_sha256};
use crate::registry::Registry;
use crate::repo::Project;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io::Write;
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

/// The copy of a document the job would read.
pub(super) struct Copy {
    /// The directory the pin's path was read from.
    base: PathBuf,
    sha256: String,
    /// Whether it is the one approved.
    pub unchanged: bool,
}

/// The digests a commit pin's bytes go by here.
#[derive(Default)]
pub(super) struct Digests {
    pub known: BTreeSet<String>,
    /// Why there may be others, when something could not be read or compared.
    pub unread: Option<Unread>,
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
    /// checked them out where the job reads them. Empty when no place has them.
    pub(super) fn digests(&self, pin: &CommitPinSubject) -> Digests {
        let mut digests = Digests::default();
        let compared = self.commit_places(&pin.repo).and_then(|places| {
            let Some((holder, approved)) = committed(&places, pin) else {
                return Ok(None);
            };
            digests.known.insert(approved.sha256.clone());
            compared_copy(&places, holder, &approved, pin)
        });
        match compared {
            Ok(copy) => {
                let unchanged = copy.filter(|copy| copy.unchanged);
                digests.known.extend(unchanged.map(|copy| copy.sha256));
            }
            Err(why) => digests.unread = Some(why),
        }
        digests
    }

    fn digest_copy(&self, pin: &DigestPinSubject) -> Result<Copy, Unread> {
        for base in self.digest_bases()? {
            if let Some(sha256) = copy_in(&base, &pin.path)? {
                let unchanged = sha256 == pin.sha256;
                return Ok(Copy {
                    base,
                    sha256,
                    unchanged,
                });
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
        let (holder, approved) =
            committed(&places, pin).ok_or("no repository here has it at that commit")?;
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
        let unchanged = sha256 == approved.sha256 || stored_as(top, &pin.path, &approved.object)?;
        return Ok(Some(Copy {
            base: top.clone(),
            sha256,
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
fn stored_as(top: &Path, path: &str, object: &str) -> Result<bool, Unread> {
    let copy = top.join(path);
    let unread = |why: String| format!("Git could not compare {}: {why}", copy.display());
    let copy = copy
        .canonicalize()
        .map_err(|error| unread(error.to_string()))?;
    // Attributes go by the file's own path, not by that of a link to it.
    let Some(own) = below(&copy, top) else {
        return Ok(false);
    };
    let mut command = git(top, &["hash-object"]);
    let mut attributes = std::ffi::OsString::from("--path=");
    attributes.push(own);
    let output = command.arg(attributes).arg("--").arg(&copy).output();
    let output = output.map_err(|error| unread(error.to_string()))?;
    if !output.status.success() {
        return Err(unread(on_one_line(&output.stderr)));
    }
    Ok(output.stdout.trim_ascii_end() == object.as_bytes())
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
    let said = on_one_line(&output.stderr);
    if said.contains("not a git repository (or any") {
        Ok(None)
    } else {
        Err(unread(said))
    }
}

/// What Git said, as a row's `detail` takes it: a list prints each on a line of its own.
fn on_one_line(stderr: &[u8]) -> String {
    let said = String::from_utf8_lossy(stderr);
    let lines = said.lines().map(str::trim).filter(|line| !line.is_empty());
    lines.collect::<Vec<_>>().join("; ")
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
