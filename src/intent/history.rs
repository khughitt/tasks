//! Local original-object proofs. No index, filters, replacement refs or network.
use super::{Failure, Result};
use crate::{
    entries,
    history::{load_logical, sha256},
    model::{Task, TaskId},
    repo::Project,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn git(dir: &Path) -> Command {
    let mut cmd = crate::git::bounded_at(dir);
    cmd.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("LC_ALL", "C")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-replace-objects",
            "--literal-pathspecs",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=never",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
fn run(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = git(dir).args(args).output().ok()?;
    out.status.success().then_some(out.stdout)
}
fn line(dir: &Path, args: &[&str]) -> Option<String> {
    String::from_utf8(run(dir, args)?)
        .ok()?
        .strip_suffix('\n')
        .map(String::from)
}
pub(crate) struct Local {
    root: PathBuf,
    prefix: String,
    detached_parent: Option<String>,
    pub head: String,
    cap: u64,
}
pub(crate) struct Pin {
    pub path: String,
    pub commit: String,
}
impl Local {
    pub fn open(p: &Project) -> Option<Self> {
        let dir = p.content_root();
        let root = PathBuf::from(line(dir, &["rev-parse", "--show-toplevel"])?);
        let rel = dir.strip_prefix(&root).ok()?.to_str()?;
        let prefix = if rel.is_empty() {
            String::new()
        } else {
            format!("{rel}/")
        };
        let detached_parent = if p.kind == crate::repo::Kind::Detached && !rel.is_empty() {
            let parent = prefix.strip_suffix(&format!("{}/", p.prefix))?;
            if !parent.is_empty() && !parent.ends_with('/') {
                return None;
            }
            Some(parent.to_owned())
        } else {
            None
        };
        let head = line(&root, &["rev-parse", "--verify", "HEAD^{commit}"])?;
        entries::is_git_commit_hex(&head).then_some(Self {
            root,
            prefix,
            detached_parent,
            head,
            cap: p.attachments_max_bytes,
        })
    }
    // Only detached renames move the records directory. The caller verifies
    // the original ID against the registry before looking up its history.
    fn tasks_path(&self, id: &TaskId) -> String {
        match &self.detached_parent {
            Some(parent) => format!("{parent}{}/tasks", id.prefix),
            None => format!("{}tasks", self.prefix),
        }
    }
    pub fn path(&self, id: &TaskId) -> String {
        format!("{}/{id}.md", self.tasks_path(id))
    }
    fn tree(&self, commit: &str, path: &str) -> Option<Vec<u8>> {
        if !entries::is_git_commit_hex(commit) {
            return None;
        }
        run(
            &self.root,
            &["ls-tree", "-rz", "--full-tree", commit, "--", path],
        )
    }
    fn bytes(&self, commit: &str, path: &str) -> Option<Vec<u8>> {
        let tree = self.tree(commit, path)?;
        let (metadata, file) = std::str::from_utf8(&tree)
            .ok()?
            .strip_suffix('\0')?
            .split_once('\t')?;
        if file != path || !metadata.starts_with("100") {
            return None;
        }
        let oid = metadata.split_whitespace().nth(2)?;
        run(&self.root, &["cat-file", "blob", oid])
    }
    pub fn task_at(&self, commit: &str, id: &TaskId) -> Result<Option<Task>> {
        // ls-tree also accepts trees and tags. A missing object leaves a gap,
        // but an available non-commit is a malformed claim.
        if !entries::is_git_commit_hex(commit) || commit.len() != self.head.len() {
            return Err(Failure::Corrupt);
        }
        match line(&self.root, &["cat-file", "-t", commit]).as_deref() {
            Some("commit") => Ok(self.read_task(commit, id)),
            Some(_) => Err(Failure::Corrupt),
            None => Ok(None),
        }
    }
    fn read_task(&self, commit: &str, id: &TaskId) -> Option<Task> {
        let path = self.path(id);
        let raw = self.bytes(commit, &path)?;
        let physical =
            crate::format::parse_physical(std::str::from_utf8(&raw).ok()?, &path).ok()?;
        if physical.id() != id {
            return None;
        }
        load_logical(physical, |a| {
            let path = format!("{}/files/{id}/{}", self.tasks_path(id), a.file_name());
            self.bytes(commit, &path)
                .filter(|b| b.len() as u64 <= self.cap)
                .ok_or_else(|| crate::error::Error::Validation("Missing historical notes".into()))
        })
        .ok()
    }
    pub fn pin(&self, id: &TaskId, raw: &str) -> Result<Pin> {
        let path = self.path(id);
        if self.bytes(&self.head, &path).as_deref() != Some(raw.as_bytes())
            || self.task_at(&self.head, id)?.is_none()
        {
            return Err(Failure::Subject);
        }
        Ok(Pin {
            path,
            commit: self.head.clone(),
        })
    }
    // Stream the selected blobs through one bounded reader per project. The private pipe
    // carries validated object IDs only and is closed before waiting for the process.
    pub fn matches(&self, files: &BTreeMap<String, String>) -> bool {
        let Some(tree) = self.tree(&self.head, &format!("{}tasks", self.prefix)) else {
            return false;
        };
        let mut objects = BTreeMap::new();
        let mut records = BTreeSet::new();
        for row in tree.split(|&x| x == 0).filter(|r| !r.is_empty()) {
            let Some((meta, path)) = std::str::from_utf8(row)
                .ok()
                .and_then(|r| r.split_once('\t'))
            else {
                continue;
            };
            let Some(rel) = path.strip_prefix(&self.prefix) else {
                continue;
            };
            if let Some(s) = rel
                .strip_prefix("tasks/")
                .and_then(|x| x.strip_suffix(".md"))
                && !s.contains('/')
                && !s.starts_with('.')
            {
                records.insert(rel);
            }
            if files.contains_key(rel)
                && meta.starts_with("100")
                && let Some(oid) = meta.split_whitespace().nth(2)
            {
                objects.insert(rel, oid);
            }
        }
        if objects.len() != files.len() || records.iter().any(|s| !files.contains_key(*s)) {
            return false;
        }
        if objects.is_empty() {
            return true;
        }
        let Ok(mut child) = git(&self.root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
        else {
            return false;
        };
        let ok = (|| -> Option<()> {
            let mut input = child.stdin.take()?;
            let mut out = BufReader::new(child.stdout.take()?);
            for (rel, oid) in objects {
                writeln!(input, "{oid}").ok()?;
                let mut header = String::new();
                out.read_line(&mut header).ok()?;
                let n = header
                    .trim_end()
                    .strip_prefix(&format!("{oid} blob "))?
                    .parse::<u64>()
                    .ok()?;
                let mut data = Vec::new();
                if out.by_ref().take(n).read_to_end(&mut data).ok()? as u64 != n
                    || sha256(&data) != files[rel]
                {
                    return None;
                }
                let mut sep = [0];
                out.read_exact(&mut sep).ok()?;
                if sep[0] != b'\n' {
                    return None;
                }
            }
            Some(())
        })();
        child.wait().is_ok_and(|s| s.success()) && ok.is_some()
    }
}
