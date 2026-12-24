//! Per-repository batched Git object, tree, ancestry, and path-log readers for
//! pinned retention lineage audits and retained state queries.
use super::{ReadOutput, RepoKey, Snapshot, invalid, oid_is_full, reply};
use crate::error::{Error, Result};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::{self, BufRead, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Stdio},
    sync::Arc,
};

/// Bounds raw binary Git tree bytes cached in memory per repository.
const MAX_TREE_CACHE_BYTES: usize = 32 * 1024 * 1024;
const MAX_TREE_CACHE_ENTRIES: usize = 4096;
/// Distinct ancestry questions a query leaves to plain Git before walking HEAD's chain.
const MAX_PLAIN_ANCESTRY: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TreeEntry {
    mode: &'static str,
    kind: &'static str,
    oid: String,
}

type TreeEntries = BTreeMap<Vec<u8>, TreeEntry>;

struct BatchChild {
    child: Child,
    stdin: Option<BufWriter<ChildStdin>>,
    stdout: Option<BufReader<ChildStdout>>,
}

impl Drop for BatchChild {
    fn drop(&mut self) {
        // Closing stdin signals EOF to `git cat-file --batch*` for a clean exit.
        drop(self.stdin.take());
        drop(self.stdout.take());
        let _ = self.child.wait();
    }
}

impl BatchChild {
    fn spawn(root: &Path, args: &[&str]) -> Result<Self> {
        super::super::test_observer::git_start("immutable_read", root, args)?;
        let mut cmd = crate::git::at(root);
        cmd.arg("--literal-pathspecs")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn()?;
        let stdin = BufWriter::new(
            child
                .stdin
                .take()
                .ok_or_else(|| Error::Io("missing cat-file stdin".into()))?,
        );
        let stdout = BufReader::new(
            child
                .stdout
                .take()
                .ok_or_else(|| Error::Io("missing cat-file stdout".into()))?,
        );
        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: Some(stdout),
        })
    }

    fn kill_and_reap(mut self) {
        drop(self.stdin.take());
        drop(self.stdout.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn query_header(&mut self, spec: &str) -> Result<String> {
        if spec.is_empty() || spec.bytes().any(|b| matches!(b, b'\n' | b'\r' | 0)) {
            return Err(invalid(format!("invalid batch object spec {spec:?}")));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| invalid("cat-file batch stdin closed"))?;
        writeln!(stdin, "{spec}")?;
        stdin.flush()?;
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| invalid("cat-file batch stdout closed"))?;
        let mut line = Vec::new();
        let n = stdout.read_until(b'\n', &mut line)?;
        if n == 0 || !line.ends_with(b"\n") {
            return Err(invalid(format!(
                "cat-file batch returned truncated header for {spec}"
            )));
        }
        let text = String::from_utf8(line).map_err(|_| {
            invalid(format!(
                "cat-file batch returned non-UTF-8 header for {spec}"
            ))
        })?;
        Ok(text.trim_end_matches(['\r', '\n']).to_string())
    }

    fn read_payload(&mut self, size: u64, spec: &str) -> Result<Vec<u8>> {
        let len = usize::try_from(size)
            .map_err(|_| invalid(format!("object {spec} exceeds address space")))?;
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| invalid("cat-file batch stdout closed"))?;
        let mut buf = vec![0u8; len];
        stdout.read_exact(&mut buf)?;
        let mut nl = [0u8; 1];
        stdout.read_exact(&mut nl)?;
        if nl != *b"\n" {
            return Err(invalid(format!(
                "cat-file --batch missing trailing newline for {spec}"
            )));
        }
        Ok(buf)
    }

    fn drain_payload(&mut self, size: u64, spec: &str) -> Result<()> {
        let stdout = self
            .stdout
            .as_mut()
            .ok_or_else(|| invalid("cat-file batch stdout closed"))?;
        let mut take = stdout.by_ref().take(size);
        let copied = io::copy(&mut take, &mut io::sink())?;
        if copied != size {
            return Err(invalid(format!(
                "cat-file --batch truncated payload while draining {spec}"
            )));
        }
        let mut nl = [0u8; 1];
        stdout.read_exact(&mut nl)?;
        if nl != *b"\n" {
            return Err(invalid(format!(
                "cat-file --batch missing trailing newline while draining {spec}"
            )));
        }
        Ok(())
    }
}

enum HeaderInfo {
    Object {
        oid: String,
        kind: String,
        size: u64,
    },
    Missing,
}

fn parse_header(header: &str, spec: &str) -> Result<HeaderInfo> {
    if header.ends_with(" missing") || header.ends_with(" ambiguous") {
        return Ok(HeaderInfo::Missing);
    }
    let mut parts = header.split(' ');
    let oid = parts.next().unwrap_or("");
    let kind = parts.next().unwrap_or("");
    let size_str = parts.next().unwrap_or("");
    if oid.is_empty() || kind.is_empty() || size_str.is_empty() || parts.next().is_some() {
        return Err(invalid(format!(
            "cat-file batch unexpected header {header:?} for {spec}"
        )));
    }
    let size = size_str.parse::<u64>().map_err(|_| {
        invalid(format!(
            "cat-file batch invalid size {size_str:?} for {spec}"
        ))
    })?;
    Ok(HeaderInfo::Object {
        oid: oid.to_string(),
        kind: kind.to_string(),
        size,
    })
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// The mode and kind Git reports for a tree entry, whatever permission bits it stored.
fn canonical_mode(raw: u32) -> (&'static str, &'static str) {
    match raw & 0o170000 {
        0o100000 if raw & 0o100 != 0 => ("100755", "blob"),
        0o100000 => ("100644", "blob"),
        0o120000 => ("120000", "blob"),
        0o040000 => ("040000", "tree"),
        _ => ("160000", "commit"),
    }
}

fn parse_raw_tree(bytes: &[u8], oid_hex_len: usize) -> Result<TreeEntries> {
    if !matches!(oid_hex_len, 40 | 64) {
        return Err(invalid(format!(
            "unsupported tree OID length {oid_hex_len}"
        )));
    }
    let oid_bytes = oid_hex_len / 2;
    let mut entries = BTreeMap::new();
    let mut pos = 0;
    while pos < bytes.len() {
        let Some(sp) = bytes[pos..].iter().position(|&b| b == b' ') else {
            return Err(invalid("malformed raw tree entry: missing mode separator"));
        };
        let mode_raw = std::str::from_utf8(&bytes[pos..pos + sp])
            .map_err(|_| invalid("non-UTF-8 mode in raw tree"))?;
        if mode_raw.is_empty()
            || mode_raw.len() > 6
            || !mode_raw.bytes().all(|b| (b'0'..=b'7').contains(&b))
        {
            return Err(invalid(format!("invalid mode {mode_raw:?} in raw tree")));
        }
        pos += sp + 1;
        let Some(nul) = bytes[pos..].iter().position(|&b| b == 0) else {
            return Err(invalid("malformed raw tree entry: missing name terminator"));
        };
        let name = bytes[pos..pos + nul].to_vec();
        if name.is_empty() || name.contains(&b'/') {
            return Err(invalid("invalid entry name in raw tree"));
        }
        pos += nul + 1;
        if pos + oid_bytes > bytes.len() {
            return Err(invalid("truncated OID in raw tree entry"));
        }
        let oid = hex_encode(&bytes[pos..pos + oid_bytes]);
        pos += oid_bytes;

        let raw_mode = u32::from_str_radix(mode_raw, 8)
            .map_err(|_| invalid(format!("invalid mode {mode_raw:?} in raw tree")))?;
        let (mode, kind) = canonical_mode(raw_mode);
        // Git lists both copies of a repeated name, which readers refuse as ambiguous.
        if entries
            .insert(name, TreeEntry { mode, kind, oid })
            .is_some()
        {
            return Err(invalid("duplicate entry name in raw tree"));
        }
    }
    Ok(entries)
}

fn normalized_components(path: &str) -> Option<Vec<&str>> {
    if path.is_empty()
        || path.starts_with('/')
        || path.ends_with('/')
        || path.bytes().any(|b| matches!(b, 0 | b'\n' | b'\r'))
    {
        return None;
    }
    let mut comps = Vec::new();
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        comps.push(part);
    }
    Some(comps)
}

fn parse_batched_dir_log(bytes: &[u8]) -> Result<HashMap<String, Vec<String>>> {
    let mut per_path: HashMap<String, Vec<String>> = HashMap::new();
    let mut current_oid: Option<String> = None;
    let mut strip_first_nl = false;
    for token in bytes.split(|&b| b == 0) {
        if token.is_empty() {
            continue;
        }
        if token.first() == Some(&1)
            && let Ok(oid) = std::str::from_utf8(&token[1..])
            && oid_is_full(oid)
        {
            current_oid = Some(oid.to_string());
            strip_first_nl = true;
            continue;
        }
        let path_bytes = if strip_first_nl {
            strip_first_nl = false;
            token.strip_prefix(b"\n").unwrap_or(token)
        } else {
            token
        };
        if path_bytes.is_empty() {
            continue;
        }
        let Some(oid) = &current_oid else {
            return Err(invalid("batched git log output missing commit header"));
        };
        if let Ok(path) = std::str::from_utf8(path_bytes) {
            let list = per_path.entry(path.to_string()).or_default();
            if list.last() != Some(oid) {
                list.push(oid.clone());
            }
        }
    }
    Ok(per_path)
}

struct RepoBatch {
    root: PathBuf,
    cat_content: Option<BatchChild>,
    cat_info: Option<BatchChild>,
    commit_trees: HashMap<String, String>,
    trees: HashMap<String, Arc<TreeEntries>>,
    tree_bytes: usize,
    first_parent_chains: HashMap<String, HashMap<String, u32>>,
    /// Ancestry questions left to plain Git before the chain of HEAD was loaded.
    plain_ancestry: BTreeSet<(String, String)>,
    dir_logs: HashMap<(String, String), HashMap<String, Vec<String>>>,
}

impl RepoBatch {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            cat_content: None,
            cat_info: None,
            commit_trees: HashMap::new(),
            trees: HashMap::new(),
            tree_bytes: 0,
            first_parent_chains: HashMap::new(),
            plain_ancestry: BTreeSet::new(),
            dir_logs: HashMap::new(),
        }
    }

    fn query_info(&mut self, spec: &str) -> Result<HeaderInfo> {
        if self.cat_info.is_none() {
            self.cat_info = Some(BatchChild::spawn(
                &self.root,
                &["cat-file", "--batch-check"],
            )?);
        }
        let child = self.cat_info.as_mut().expect("spawned cat_info");
        match child
            .query_header(spec)
            .and_then(|h| parse_header(&h, spec))
        {
            Ok(info) => Ok(info),
            Err(err) => {
                if let Some(broken) = self.cat_info.take() {
                    broken.kill_and_reap();
                }
                Err(err)
            }
        }
    }

    fn query_object(
        &mut self,
        spec: &str,
        expected_kind: &str,
    ) -> Result<Option<(String, Vec<u8>)>> {
        if self.cat_content.is_none() {
            self.cat_content = Some(BatchChild::spawn(&self.root, &["cat-file", "--batch"])?);
        }
        let child = self.cat_content.as_mut().expect("spawned cat_content");
        let res = (|| -> Result<Option<(String, Vec<u8>)>> {
            let header = child.query_header(spec)?;
            match parse_header(&header, spec)? {
                HeaderInfo::Missing => Ok(None),
                HeaderInfo::Object { oid, kind, size } => {
                    if kind != expected_kind {
                        child.drain_payload(size, spec)?;
                        return Ok(None);
                    }
                    let bytes = child.read_payload(size, spec)?;
                    Ok(Some((oid, bytes)))
                }
            }
        })();
        if res.is_err()
            && let Some(broken) = self.cat_content.take()
        {
            broken.kill_and_reap();
        }
        res
    }

    fn commit_root_tree(&mut self, commit: &str) -> Result<Option<String>> {
        if let Some(tree_oid) = self.commit_trees.get(commit) {
            return Ok(Some(tree_oid.clone()));
        }
        let spec = format!("{commit}^{{tree}}");
        match self.query_info(&spec)? {
            HeaderInfo::Object { oid, kind, .. } if kind == "tree" => {
                self.commit_trees.insert(commit.to_string(), oid.clone());
                Ok(Some(oid))
            }
            _ => Ok(None),
        }
    }

    fn load_tree(&mut self, tree_oid: &str) -> Result<Option<Arc<TreeEntries>>> {
        if let Some(cached) = self.trees.get(tree_oid) {
            return Ok(Some(cached.clone()));
        }
        let Some((oid, raw)) = self.query_object(tree_oid, "tree")? else {
            return Ok(None);
        };
        let raw_len = raw.len();
        let parsed = Arc::new(parse_raw_tree(&raw, oid.len())?);
        if self.trees.len() < MAX_TREE_CACHE_ENTRIES
            && self.tree_bytes.saturating_add(raw_len) <= MAX_TREE_CACHE_BYTES
        {
            self.tree_bytes += raw_len;
            self.trees.insert(tree_oid.to_string(), parsed.clone());
        }
        Ok(Some(parsed))
    }

    /// Resolves `path` in `commit`'s tree by walking cached Git tree objects.
    /// Returns `Ok(None)` when the commit/tree is invalid so callers can fall back to git,
    /// `Ok(Some(None))` when the path does not exist in `commit`, and `Ok(Some(Some(entry)))`
    /// when found.
    fn resolve_path(&mut self, commit: &str, path: &str) -> Result<Option<Option<TreeEntry>>> {
        let Some(comps) = normalized_components(path) else {
            return Ok(None);
        };
        let Some(mut cur_tree) = self.commit_root_tree(commit)? else {
            return Ok(None);
        };
        for (i, comp) in comps.iter().enumerate() {
            let Some(tree) = self.load_tree(&cur_tree)? else {
                return Ok(None);
            };
            let Some(entry) = tree.get(comp.as_bytes()).cloned() else {
                return Ok(Some(None));
            };
            if i + 1 == comps.len() {
                return Ok(Some(Some(entry)));
            }
            if entry.kind != "tree" {
                return Ok(Some(None));
            }
            cur_tree = entry.oid;
        }
        Ok(None)
    }

    fn ls_tree(&mut self, commit: &str, path: &str) -> Result<Option<ReadOutput>> {
        let Some(resolved) = self.resolve_path(commit, path)? else {
            return Ok(None);
        };
        let stdout = match resolved {
            Some(entry) => format!("{} {} {}\t{path}\0", entry.mode, entry.kind, entry.oid),
            None => String::new(),
        };
        Ok(Some(reply(0, stdout)))
    }

    fn cat_size(&mut self, object: &str) -> Result<Option<ReadOutput>> {
        let spec = if let Some((commit, path)) = object.split_once(':') {
            if !oid_is_full(commit) {
                return Ok(None);
            }
            let Some(resolved) = self.resolve_path(commit, path)? else {
                return Ok(None);
            };
            let Some(entry) = resolved else {
                return Ok(None);
            };
            entry.oid
        } else if oid_is_full(object) {
            object.to_string()
        } else {
            return Ok(None);
        };
        match self.query_info(&spec)? {
            HeaderInfo::Object { size, .. } => Ok(Some(reply(0, format!("{size}\n")))),
            HeaderInfo::Missing => Ok(None),
        }
    }

    fn cat_blob(&mut self, object: &str) -> Result<Option<ReadOutput>> {
        let spec = if let Some((commit, path)) = object.split_once(':') {
            if !oid_is_full(commit) {
                return Ok(None);
            }
            let Some(resolved) = self.resolve_path(commit, path)? else {
                return Ok(None);
            };
            match resolved {
                Some(entry) if entry.kind == "blob" => entry.oid,
                _ => return Ok(None),
            }
        } else if oid_is_full(object) {
            object.to_string()
        } else {
            return Ok(None);
        };
        match self.query_object(&spec, "blob")? {
            Some((_, bytes)) => {
                let bytes_read = bytes.len() as u64;
                let mut out = reply(0, String::new());
                out.output.stdout = bytes;
                out.bytes_read = bytes_read;
                Ok(Some(out))
            }
            None => Ok(None),
        }
    }

    fn ancestor(
        &mut self,
        workload: Workload,
        head: &str,
        older: &str,
        newer: &str,
    ) -> Result<Option<bool>> {
        if !oid_is_full(head) || !oid_is_full(older) || !oid_is_full(newer) {
            return Ok(None);
        }
        if !self.first_parent_chains.contains_key(head) {
            // The snapshot already verified its own HEAD.
            if older == head && newer == head {
                return Ok(Some(true));
            }
            if workload == Workload::Query {
                let question = (older.to_string(), newer.to_string());
                if self.plain_ancestry.contains(&question) {
                    return Ok(None);
                }
                if self.plain_ancestry.len() < MAX_PLAIN_ANCESTRY {
                    self.plain_ancestry.insert(question);
                    return Ok(None);
                }
            }
            let output = super::raw(&self.root, &["rev-list", "--first-parent", head])?;
            if !output.status.success() {
                return Ok(None);
            }
            let text = String::from_utf8(output.stdout).map_err(invalid)?;
            let mut chain = HashMap::new();
            for (depth, line) in text.lines().enumerate() {
                if let Ok(d) = u32::try_from(depth) {
                    chain.insert(line.to_string(), d);
                }
            }
            self.first_parent_chains.insert(head.to_string(), chain);
        }
        let chain = &self.first_parent_chains[head];
        if let (Some(&d_old), Some(&d_new)) = (chain.get(older), chain.get(newer)) {
            // Both commits lie on the same first-parent chain of a valid DAG:
            // `d_old >= d_new` guarantees reachability via first-parent links, while
            // `d_old < d_new` means `newer` is a strict ancestor of `older`, so `older`
            // cannot be an ancestor of `newer`.
            return Ok(Some(d_old >= d_new));
        }
        Ok(None)
    }

    /// Returns first-parent commit history for a file `path` under its parent directory
    /// by running one directory-scoped `--name-only` log per `(tip, parent_dir)`.
    /// Callers must pass a file path (`basis::publication_basis` passes task `.md` paths);
    /// directory paths are not indexed by `--name-only`.
    fn first_parent_log(&mut self, tip: &str, path: &str) -> Result<Option<ReadOutput>> {
        if !oid_is_full(tip) || normalized_components(path).is_none() {
            return Ok(None);
        }
        let Some(dir) = Path::new(path).parent().and_then(Path::to_str) else {
            return Ok(None);
        };
        if dir.is_empty() {
            return Ok(None);
        }
        let key = (tip.to_string(), dir.to_string());
        if !self.dir_logs.contains_key(&key) {
            let output = super::raw(
                &self.root,
                &[
                    "log",
                    "--first-parent",
                    "--diff-merges=first-parent",
                    "--root",
                    "--reverse",
                    "--name-only",
                    "--no-renames",
                    "-z",
                    "--format=%x01%H",
                    tip,
                    "--",
                    dir,
                ],
            )?;
            if !output.status.success() {
                return Ok(None);
            }
            let parsed = parse_batched_dir_log(&output.stdout)?;
            self.dir_logs.insert(key.clone(), parsed);
        }
        let commits = self.dir_logs[&key].get(path);
        let stdout = match commits {
            Some(list) if !list.is_empty() => {
                let mut s = list.join("\n");
                s.push('\n');
                s
            }
            _ => String::new(),
        };
        Ok(Some(reply(0, stdout)))
    }
}

/// A batched object read that failed proves nothing by itself. The caller then runs the
/// plain Git read, which either answers or reports Git's own diagnostic.
fn answered(read: Result<Option<ReadOutput>>) -> Option<ReadOutput> {
    read.unwrap_or(None)
}

/// How much history a session is expected to read, which decides when a read that covers
/// a whole directory or branch beats plain Git reads memoized by the session.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Workload {
    /// One task's history. It names few files, and a busy directory's log costs several
    /// times one file's, so each file has its own log. The chain of HEAD is walked only
    /// after a few ancestry questions.
    Query,
    /// Every task of a project: one log for each directory, and the chain at once.
    Audit,
}

pub(super) struct BatchPool {
    repos: HashMap<RepoKey, RepoBatch>,
    workload: Workload,
}

impl BatchPool {
    pub(super) fn new(workload: Workload) -> Self {
        Self {
            repos: HashMap::new(),
            workload,
        }
    }

    fn repo_mut(&mut self, snapshot: &Snapshot) -> &mut RepoBatch {
        self.repos
            .entry(snapshot.identity.clone())
            .or_insert_with(|| RepoBatch::new(snapshot.root.clone()))
    }

    pub(super) fn remove_repo(&mut self, key: &RepoKey) {
        self.repos.remove(key);
    }

    pub(super) fn ls_tree(
        &mut self,
        snapshot: &Snapshot,
        commit: &str,
        path: &str,
    ) -> Option<ReadOutput> {
        answered(self.repo_mut(snapshot).ls_tree(commit, path))
    }

    pub(super) fn cat_size(&mut self, snapshot: &Snapshot, object: &str) -> Option<ReadOutput> {
        answered(self.repo_mut(snapshot).cat_size(object))
    }

    pub(super) fn cat_blob(&mut self, snapshot: &Snapshot, object: &str) -> Option<ReadOutput> {
        answered(self.repo_mut(snapshot).cat_blob(object))
    }

    pub(super) fn ancestor(
        &mut self,
        snapshot: &Snapshot,
        older: &str,
        newer: &str,
    ) -> Result<Option<bool>> {
        let workload = self.workload;
        self.repo_mut(snapshot)
            .ancestor(workload, &snapshot.head, older, newer)
    }

    pub(super) fn first_parent_log(
        &mut self,
        snapshot: &Snapshot,
        tip: &str,
        path: &str,
    ) -> Result<Option<ReadOutput>> {
        match self.workload {
            Workload::Query => Ok(None),
            Workload::Audit => self.repo_mut(snapshot).first_parent_log(tip, path),
        }
    }
}
