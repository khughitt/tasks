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
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Where one job's documents can be: around its directory, then in its project.
pub(super) struct Documents<'a> {
    pub project: &'a Project,
    pub registry: &'a Registry,
    pub cwd: &'a Path,
}

/// Why nothing can be said about a document here.
type Unread = String;

impl Documents<'_> {
    /// Whether the copy the job would read is the one approved.
    pub(super) fn unchanged(&self, pin: &PinSubject) -> Result<bool, Unread> {
        if !self.cwd.is_dir() {
            return Err("the job's directory is not here".into());
        }
        match pin {
            PinSubject::Commit(pin) => self.commit_unchanged(pin),
            PinSubject::Digest(pin) => self.digest_unchanged(pin),
        }
    }

    /// The digest of the bytes a commit pin names, from any place that has them.
    pub(super) fn committed_sha256(&self, pin: &CommitPinSubject) -> Option<String> {
        let places = self.commit_places(&pin.repo).ok()?;
        places.iter().find_map(|top| committed_in(top, pin))
    }

    fn digest_unchanged(&self, pin: &DigestPinSubject) -> Result<bool, Unread> {
        for dir in self.digest_bases()? {
            if let Some(sha256) = copy_in(&dir, &pin.path)? {
                return Ok(sha256 == pin.sha256);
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
        if around.is_empty() && below(self.cwd, checkout).is_some() {
            bases.push(checkout.clone());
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
    fn commit_unchanged(&self, pin: &CommitPinSubject) -> Result<bool, Unread> {
        let places = self.commit_places(&pin.repo)?;
        let (holder, approved) = places
            .iter()
            .find_map(|top| Some((top, committed_in(top, pin)?)))
            .ok_or("no repository here has it at that commit")?;
        for top in &places {
            let copy = copy_in(top, &pin.path);
            if matches!(copy, Ok(None)) || unrelated(top, holder, &pin.commit) {
                continue;
            }
            return copy.map(|sha256| sha256.as_ref() == Some(&approved));
        }
        Err("no place has it".into())
    }

    fn commit_places(&self, label: &str) -> Result<Vec<PathBuf>, Unread> {
        let mut places = self.checkouts_around_cwd()?;
        if places.is_empty() {
            places.push(self.cwd.to_path_buf());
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

fn committed_in(top: &Path, pin: &CommitPinSubject) -> Option<String> {
    let object = format!("{}:{}", pin.commit, pin.path);
    let blob = answered(top, &["cat-file", "blob", &object])?;
    Some(format!("{:x}", Sha256::digest(&blob)))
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
    let said = String::from_utf8_lossy(&output.stderr);
    if said.contains("not a git repository (or any") {
        Ok(None)
    } else {
        Err(unread(said.trim_end().to_string()))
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
