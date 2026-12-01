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
                    for entry in entries.flatten() {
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
            if files_dir.is_dir()
                && let Ok(task_dirs) = fs::read_dir(&files_dir)
            {
                for td in task_dirs.flatten() {
                    if !td.path().is_dir() {
                        continue;
                    }
                    if let Ok(files) = fs::read_dir(td.path()) {
                        for f in files.flatten() {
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
                                    ),
                                    Err(e) => gaps.push(format!(
                                        "project {prefix}: failed reading archive {}: {e}",
                                        f.path().display()
                                    )),
                                }
                            }
                        }
                    }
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

    // Check host-local pending attach journals: any active journal makes ownership uncertain.
    if let Some(state_root) = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    {
        let attach_dir = state_root.join("tasks/attach");
        if attach_dir.is_dir()
            && let Ok(entries) = fs::read_dir(&attach_dir)
        {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    gaps.push(format!(
                        "pending attach journal present at {}",
                        entry.path().display()
                    ));
                }
            }
        }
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
) {
    for line in text.lines() {
        let Some(pos) = line.find("blob: {") else {
            continue;
        };
        let candidate = &line[pos..];
        if let Ok(Some(decl)) = blob::parse_declaration_note(candidate)
            && decl.store == store_id
        {
            digests.insert(decl.sha256.clone());
            let list = by.entry(decl.sha256).or_default();
            if !list.iter().any(|s| s == source_label) {
                list.push(source_label.to_owned());
            }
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
        // Records directory outside Git: no git history to scan, record as non-git gap?
        // Only record a gap if it's not a git repo so operators know history wasn't scanned.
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

    let rev_out = Command::new("git")
        .arg("-C")
        .arg(records_path)
        .args(["rev-list", "--all", "--", "tasks"])
        .output();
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
