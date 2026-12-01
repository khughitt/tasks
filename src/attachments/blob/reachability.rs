//! Read-only reachability scanner across registered projects' working records, note archives,
//! reachable Git history (branches/tags), and active attach journals.

use crate::attachments::blob;
use crate::registry::Registry;
use crate::repo::Project;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Serialize)]
pub struct ScanBasis {
    pub project: String,
    pub records: String,
    pub refs_scanned: usize,
    pub working_tasks_scanned: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReachabilityReport {
    pub store: String,
    pub complete: bool,
    pub bases: Vec<ScanBasis>,
    pub gaps: Vec<String>,
    pub referenced_digests: BTreeSet<String>,
    pub referenced_by: BTreeMap<String, Vec<String>>,
}

/// Scans the current project plus every reachable registered project for references to `store_id`
/// in working task records, note archives, reachable Git commits (`--all`), and pending attach
/// journals. Never deletes any bytes; reports any unreachable project or scan gap explicitly.
pub fn scan(registry: &Registry, current: &Project, store_id: &str) -> ReachabilityReport {
    let mut bases = Vec::new();
    let mut gaps = Vec::new();
    let mut referenced_digests = BTreeSet::new();
    let mut referenced_by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut seen_records: BTreeSet<PathBuf> = BTreeSet::new();

    let mut targets: Vec<(String, PathBuf)> = Vec::new();
    let cur_canon = fs::canonicalize(&current.records).unwrap_or_else(|_| current.records.clone());
    seen_records.insert(cur_canon);
    targets.push((current.prefix.clone(), current.records.clone()));

    for (prefix, root) in &registry.projects {
        let records_path = registry.records.get(prefix).unwrap_or(root);
        let canon = fs::canonicalize(records_path).unwrap_or_else(|_| records_path.clone());
        if seen_records.insert(canon) {
            targets.push((prefix.clone(), records_path.clone()));
        }
    }

    for (prefix, records_path) in targets {
        if !records_path.is_dir() {
            gaps.push(format!(
                "project {prefix}: records directory {} is unreachable on this host",
                records_path.display()
            ));
            continue;
        }
        let mut working_tasks_scanned = 0usize;
        let tasks_dir = records_path.join("tasks");
        if tasks_dir.is_dir() {
            match fs::read_dir(&tasks_dir) {
                Ok(entries) => {
                    for entry in entries {
                        let entry = match entry {
                            Ok(e) => e,
                            Err(e) => {
                                gaps.push(format!(
                                    "project {prefix}: failed iterating {}: {e}",
                                    tasks_dir.display()
                                ));
                                continue;
                            }
                        };
                        let path = entry.path();
                        if path.extension().and_then(|e| e.to_str()) == Some("md") && path.is_file()
                        {
                            working_tasks_scanned += 1;
                            match fs::read_to_string(&path) {
                                Ok(raw) => {
                                    collect_from_text(
                                        &raw,
                                        store_id,
                                        &format!(
                                            "{prefix}:working:{}",
                                            path.file_name().unwrap_or_default().to_string_lossy()
                                        ),
                                        &mut referenced_digests,
                                        &mut referenced_by,
                                        &mut gaps,
                                    );
                                }
                                Err(e) => gaps.push(format!(
                                    "project {prefix}: failed reading {}: {e}",
                                    path.display()
                                )),
                            }
                        }
                    }
                }
                Err(e) => gaps.push(format!(
                    "project {prefix}: failed listing {}: {e}",
                    tasks_dir.display()
                )),
            }

            // Scan working note archives under tasks/files/<id>/notes-*.notes
            let files_dir = tasks_dir.join("files");
            if files_dir.exists() {
                match fs::read_dir(&files_dir) {
                    Ok(task_dirs) => {
                        for td in task_dirs {
                            let td = match td {
                                Ok(d) => d,
                                Err(e) => {
                                    gaps.push(format!(
                                        "project {prefix}: failed iterating {}: {e}",
                                        files_dir.display()
                                    ));
                                    continue;
                                }
                            };
                            if !td.path().is_dir() {
                                continue;
                            }
                            match fs::read_dir(td.path()) {
                                Ok(files) => {
                                    for f in files {
                                        let f = match f {
                                            Ok(file) => file,
                                            Err(e) => {
                                                gaps.push(format!(
                                                    "project {prefix}: failed iterating {}: {e}",
                                                    td.path().display()
                                                ));
                                                continue;
                                            }
                                        };
                                        let fname = f.file_name();
                                        let s = fname.to_string_lossy();
                                        if s.starts_with("notes-")
                                            && s.ends_with(".notes")
                                            && f.path().is_file()
                                        {
                                            match fs::read_to_string(f.path()) {
                                                Ok(raw) => collect_from_text(
                                                    &raw,
                                                    store_id,
                                                    &format!("{prefix}:archive:{s}"),
                                                    &mut referenced_digests,
                                                    &mut referenced_by,
                                                    &mut gaps,
                                                ),
                                                Err(e) => gaps.push(format!(
                                                    "project {prefix}: failed reading archive {}: {e}",
                                                    f.path().display()
                                                )),
                                            }
                                        }
                                    }
                                }
                                Err(e) => gaps.push(format!(
                                    "project {prefix}: failed listing {}: {e}",
                                    td.path().display()
                                )),
                            }
                        }
                    }
                    Err(e) => gaps.push(format!(
                        "project {prefix}: failed listing {}: {e}",
                        files_dir.display()
                    )),
                }
            }
        } else {
            gaps.push(format!(
                "project {prefix}: missing tasks/ under {}",
                records_path.display()
            ));
        }

        // Scan reachable Git history (all refs: branches, tags, HEAD) for blob declarations.
        let refs_scanned = scan_git_history(
            &records_path,
            &prefix,
            store_id,
            &mut referenced_digests,
            &mut referenced_by,
            &mut gaps,
        );

        bases.push(ScanBasis {
            project: prefix,
            records: records_path.display().to_string(),
            refs_scanned,
            working_tasks_scanned,
        });
    }

    // Check host-local pending attach journals: any active journal or unreadable state dir
    // makes ownership uncertain.
    match std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    {
        Some(state_root) => {
            let attach_dir = state_root.join("tasks/attach");
            if attach_dir.exists() {
                match fs::read_dir(&attach_dir) {
                    Ok(entries) => {
                        for entry in entries {
                            match entry {
                                Ok(entry) if entry.path().is_file() => {
                                    gaps.push(format!(
                                        "pending attach journal present at {}",
                                        entry.path().display()
                                    ));
                                }
                                Ok(_) => {}
                                Err(e) => gaps.push(format!(
                                    "failed iterating attach journal directory {}: {e}",
                                    attach_dir.display()
                                )),
                            }
                        }
                    }
                    Err(e) => gaps.push(format!(
                        "failed listing attach journal directory {}: {e}",
                        attach_dir.display()
                    )),
                }
            }
        }
        None => gaps.push(
            "neither XDG_STATE_HOME nor HOME is set; cannot inspect pending attach journals".into(),
        ),
    }

    ReachabilityReport {
        store: store_id.to_owned(),
        complete: gaps.is_empty(),
        bases,
        gaps,
        referenced_digests,
        referenced_by,
    }
}

fn collect_from_text(
    text: &str,
    store_id: &str,
    source_label: &str,
    digests: &mut BTreeSet<String>,
    by: &mut BTreeMap<String, Vec<String>>,
    gaps: &mut Vec<String>,
) {
    for line in text.lines() {
        let Some(pos) = line.find("blob: {") else {
            continue;
        };
        let candidate = &line[pos..];
        match blob::parse_declaration_note(candidate) {
            Ok(Some(decl)) if decl.store == store_id => {
                digests.insert(decl.sha256.clone());
                let list = by.entry(decl.sha256).or_default();
                if !list.iter().any(|s| s == source_label) {
                    list.push(source_label.to_owned());
                }
            }
            Ok(_) => {}
            Err(e) => gaps.push(format!("{source_label}: malformed blob declaration: {e}")),
        }
    }
}

fn scan_git_history(
    records_path: &Path,
    prefix: &str,
    store_id: &str,
    digests: &mut BTreeSet<String>,
    by: &mut BTreeMap<String, Vec<String>>,
    gaps: &mut Vec<String>,
) -> usize {
    let top_out = Command::new("git")
        .arg("-C")
        .arg(records_path)
        .args(["rev-parse", "--show-toplevel"])
        .output();
    let Ok(top_out) = top_out else {
        gaps.push(format!("project {prefix}: failed to invoke git"));
        return 0;
    };
    if !top_out.status.success() {
        gaps.push(format!(
            "project {prefix}: records directory {} is not a Git repository; history not scanned",
            records_path.display()
        ));
        return 0;
    }

    let refs_out = Command::new("git")
        .arg("-C")
        .arg(records_path)
        .args(["for-each-ref", "--format=%(refname)"])
        .output();
    let refs_count = refs_out
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.trim().is_empty())
                .count()
        })
        .unwrap_or(0);

    // Check whether HEAD resolves (detached HEAD must be scanned alongside --all; unborn repos have no HEAD).
    let head_ok = Command::new("git")
        .arg("-C")
        .arg(records_path)
        .args(["rev-parse", "--verify", "HEAD"])
        .output()
        .is_ok_and(|o| o.status.success());

    // Traverse full reachable history without pathspec simplification so commits on merged side
    // branches (including `-s ours` or conflict-resolved merges that keep main's `tasks/` tree)
    // are never pruned.
    let mut rev_cmd = Command::new("git");
    rev_cmd
        .arg("-C")
        .arg(records_path)
        .args(["rev-list", "--all"]);
    if head_ok {
        rev_cmd.arg("HEAD");
    }
    let rev_out = rev_cmd.output();
    let Ok(rev_out) = rev_out else {
        gaps.push(format!("project {prefix}: failed running git rev-list"));
        return refs_count;
    };
    if !rev_out.status.success() {
        gaps.push(format!(
            "project {prefix}: git rev-list failed: {}",
            String::from_utf8_lossy(&rev_out.stderr).trim()
        ));
        return refs_count;
    }
    let commits: Vec<String> = String::from_utf8_lossy(&rev_out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(String::from)
        .collect();

    for commit in commits {
        let grep_out = Command::new("git")
            .arg("-C")
            .arg(records_path)
            .args(["grep", "-F", "blob: {", &commit, "--", "tasks"])
            .output();
        match grep_out {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout);
                collect_from_text(
                    &text,
                    store_id,
                    &format!("{prefix}:commit:{commit}"),
                    digests,
                    by,
                    gaps,
                );
            }
            Ok(out) if out.status.code() == Some(1) => {
                // Exit code 1 from `git grep` means no matches in this commit.
            }
            Ok(out) => {
                gaps.push(format!(
                    "project {prefix}: git grep failed at {commit}: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                ));
            }
            Err(e) => {
                gaps.push(format!("project {prefix}: git grep error at {commit}: {e}"));
            }
        }
    }

    refs_count
}
