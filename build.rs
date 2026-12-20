//! Records the commit the binary is built from, for `--version`: `tasks 0.4.0 (1a2b3c4)`.
//! A build outside a git checkout of this source (a source archive, a manifest nested in
//! someone else's repository) prints the bare version, which consumers read as unknown.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let source = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let version = match build_commit(&source) {
        Some(sha) => format!("{version} ({sha})"),
        None => version,
    };
    println!("cargo:rustc-env=TASKS_VERSION={version}");
}

/// The short commit of `source`'s checkout, or `None` when `source` is not the top of one.
/// Once it is, every git failure is a build error rather than a silently bare version.
fn build_commit(source: &Path) -> Option<String> {
    let top = git(source, &["rev-parse", "--show-toplevel"]).ok()?;
    if Path::new(&top).canonicalize().ok()? != source.canonicalize().unwrap() {
        return None;
    }
    let required = |args: &[&str]| {
        git(source, args).unwrap_or_else(|error| panic!("git {args:?} in {source:?}: {error}"))
    };
    let sha = required(&["rev-parse", "--short", "HEAD"]);
    for path in watched_git_paths(&required) {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    Some(sha)
}

/// Returns existing git paths whose modification or deletion covers every HEAD change.
/// Avoids emitting absent paths in standard `files` and `reftable` checkouts so Cargo
/// does not mark the crate dirty and recompile/relink on unchanged-source repeats.
fn watched_git_paths(required: &impl Fn(&[&str]) -> String) -> BTreeSet<PathBuf> {
    let mut watched = BTreeSet::new();
    let git_path = |name: &str| {
        PathBuf::from(required(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            name,
        ]))
    };
    let git_dir = PathBuf::from(required(&[
        "rev-parse",
        "--path-format=absolute",
        "--absolute-git-dir",
    ]));
    let common_dir = PathBuf::from(required(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-common-dir",
    ]));

    // Always watch HEAD (per-worktree in linked worktrees, top-level in main checkouts).
    let head = git_path("HEAD");
    watched.insert(head.clone());

    // Reftable checkouts record every HEAD and ref change in `reftable/tables.list`
    // (per-worktree and/or common).
    let mut reftable = false;
    for dir in [&git_dir, &common_dir] {
        let tables_list = dir.join("reftable/tables.list");
        if tables_list.exists() {
            watched.insert(tables_list);
            reftable = true;
        }
    }
    if reftable {
        return watched;
    }

    // Standard `files` ref backend: walk any symbolic-ref chain from HEAD one hop at a
    // time (detached HEAD stops immediately with only HEAD watched). Walking hop-by-hop
    // watches every intermediate symbolic ref as well as the final target ref:
    // - When a ref's loose file exists, watch it directly (a loose ref shadows
    //   `packed-refs`, and `git pack-refs --all` deletes it, triggering a rebuild into
    //   the packed branch).
    // - When it is packed (no loose ref), watch `packed-refs` and the nearest existing
    //   ancestor directory of the loose ref path so a commit creating the loose ref
    //   without modifying `packed-refs` or `HEAD` still triggers a rebuild.
    let mut seen_refs = Vec::new();
    let mut next_ref = read_symref_target(&head);
    let packed = git_path("packed-refs");
    for _ in 0..16 {
        let Some(ref_name) = next_ref.take() else {
            break;
        };
        if seen_refs.contains(&ref_name) {
            break;
        }
        seen_refs.push(ref_name.clone());
        let loose = git_path(&ref_name);
        if loose.exists() {
            next_ref = read_symref_target(&loose);
            watched.insert(loose);
        } else if packed.exists() {
            watched.insert(packed.clone());
            match nearest_existing_dir(&loose, &git_dir, &common_dir) {
                Some(dir) => {
                    watched.insert(dir);
                }
                None => {
                    watched.insert(loose);
                }
            }
        } else {
            // Unrecognized ref storage: fall back to the missing path rather than risking a
            // stale `--version`.
            watched.insert(packed.clone());
        }
    }
    watched
}

/// If `path` is a loose git symbolic ref (`ref: <target>`), returns `<target>`.
fn read_symref_target(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let target = text.strip_prefix("ref:")?.trim();
    (!target.is_empty()).then(|| target.to_string())
}

/// The nearest existing ancestor directory of `path` within `git_dir` or `common_dir`.
fn nearest_existing_dir(path: &Path, git_dir: &Path, common_dir: &Path) -> Option<PathBuf> {
    let mut dir = path.parent();
    while let Some(candidate) = dir {
        if !candidate.starts_with(git_dir) && !candidate.starts_with(common_dir) {
            return None;
        }
        if candidate.is_dir() {
            return Some(candidate.to_path_buf());
        }
        if candidate == git_dir || candidate == common_dir {
            break;
        }
        dir = candidate.parent();
    }
    None
}

/// Runs git in `dir` without inherited `GIT_*` selectors, which a hook running the build
/// can export and which would otherwise describe a different repository.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("GIT_") {
            command.env_remove(key);
        }
    }
    let out = command.output().map_err(|error| error.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim_end().to_string());
    }
    String::from_utf8(out.stdout)
        .map(|text| text.trim_end().to_string())
        .map_err(|error| error.to_string())
}
