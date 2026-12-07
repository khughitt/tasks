//! Construct and verify a self-contained bundle without mutating a source repository.

use super::{MAIN, Refs, invalid, require_ref};
use crate::error::{Error, Result};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

fn git(dir: &Path) -> Command {
    let mut command = crate::git::bounded_at(dir);
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
    command
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-replace-objects",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.file.allow=always",
        ])
        .stdin(Stdio::null());
    command
}

fn run(command: &mut Command, phase: &str) -> Result<String> {
    let output = command.output()?;
    if !output.status.success() {
        return Err(invalid(format!("{phase}: Git returned {}", output.status)));
    }
    // Exclude external helper diagnostics, which can carry configuration or credentials.
    String::from_utf8(output.stdout).map_err(|_| invalid(format!("{phase}: invalid Git output")))
}

fn oid_length(id: &str) -> Result<&str> {
    match id.len() {
        40 => Ok("sha1"),
        64 => Ok("sha256"),
        _ => Err(invalid("invalid Git object format")),
    }
}

fn resolve(repo: &Path, name: &str) -> Result<String> {
    let id = run(
        git(repo).args(["show-ref", "--verify", "--hash", name]),
        "pin approved ref",
    )?;
    let id = id.trim_end_matches('\n');
    require_ref(name, id)?;
    Ok(id.to_owned())
}

fn verify_root(repo: &Path) -> Result<()> {
    let root = run(
        git(repo).args(["rev-parse", "--is-bare-repository", "--absolute-git-dir"]),
        "identify source repository",
    )?;
    let mut lines = root.lines();
    match (lines.next(), lines.next(), lines.next()) {
        (Some("true"), Some(gitdir), None) if Path::new(gitdir) == repo => Ok(()),
        (Some("false"), Some(_), None) => {
            let worktree = run(
                git(repo).args(["rev-parse", "--show-toplevel"]),
                "identify source worktree",
            )?;
            if Path::new(worktree.trim_end_matches('\n')) == repo {
                Ok(())
            } else {
                Err(invalid("source is inside another repository"))
            }
        }
        _ => Err(invalid("source is not the root of its own Git repository")),
    }
}

/// Resolve name and object ID before any pack is built. A seed is authoritative for all private refs.
pub(super) fn pin(source: &Path, seed: &Path, pins: &Refs) -> Result<Refs> {
    verify_root(source)?;
    if seed != source {
        verify_root(seed)?;
    }
    let mut refs = Refs::from([(MAIN.to_owned(), resolve(source, MAIN)?)]);
    for (name, id) in pins {
        require_ref(name, id)?;
        if name == MAIN || resolve(seed, name)? != *id {
            return Err(invalid(format!(
                "approved durable ref {name} no longer has its recorded object ID"
            )));
        }
        refs.insert(name.clone(), id.clone());
    }
    Ok(refs)
}

fn init(path: &Path, refs: &Refs, bare: bool) -> Result<()> {
    fs::create_dir(path)?;
    let main = refs
        .get(MAIN)
        .ok_or_else(|| invalid("backup has no main"))?;
    let mut command = git(path);
    command.args(["init", "--quiet", "--template=", "--initial-branch=main"]);
    if bare {
        command.arg("--bare");
    }
    command.arg(format!("--object-format={}", oid_length(main)?));
    run(&mut command, "initialize isolated repository")?;
    Ok(())
}

fn import(
    dir: &Path,
    repo: &Path,
    pointers: impl IntoIterator<Item = String>,
    limit: Option<u64>,
) -> Result<()> {
    let mut command = git(dir);
    command
        .args([
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--",
        ])
        .arg(repo)
        .args(pointers);
    if let Some(bytes) = limit {
        limit_file_size(&mut command, bytes);
    }
    run(&mut command, "import pinned Git objects")?;
    Ok(())
}

fn limit_file_size(command: &mut Command, bytes: u64) {
    // Only the child and its pack subprocesses inherit the file bound.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

fn inventory(text: &str, separator: char) -> Result<Refs> {
    let mut refs = Refs::new();
    for line in text.lines() {
        let (id, name) = line
            .split_once(separator)
            .ok_or_else(|| invalid("malformed Git ref inventory"))?;
        require_ref(name, id)?;
        if refs.insert(name.to_owned(), id.to_owned()).is_some() {
            return Err(invalid("duplicate Git ref in the bundle inventory"));
        }
    }
    Ok(refs)
}

fn verify_repo(dir: &Path, refs: &Refs) -> Result<()> {
    let actual = run(
        git(dir).args(["for-each-ref", "--format=%(objectname) %(refname)"]),
        "verify imported refs",
    )?;
    if inventory(&actual, ' ')? != *refs {
        return Err(invalid(
            "repository ref inventory does not match the pinned inventory",
        ));
    }
    run(
        git(dir).args(["fsck", "--full", "--no-reflogs"]),
        "verify imported objects",
    )?;
    // A branch pin and main must be commits. Git already rejects non-commit updates to heads.
    Ok(())
}

fn verify_bundle(dir: &Path, bundle: &Path, refs: &Refs) -> Result<()> {
    let raw = run(
        git(dir).args(["bundle", "list-heads"]).arg(bundle),
        "list bundle refs",
    )?;
    if inventory(&raw, ' ')? != *refs {
        return Err(invalid("bundle refs do not match the recorded inventory"));
    }
    run(
        git(dir).args(["bundle", "verify", "--quiet"]).arg(bundle),
        "verify the complete bundle in an empty repository",
    )?;
    Ok(())
}

pub(super) fn create(
    workspace: &Path,
    source: &Path,
    seed: &Path,
    refs: &Refs,
    bytes_limit: u64,
) -> Result<()> {
    let staging = workspace.join("staging.git");
    init(&staging, refs, true)?;
    import(
        &staging,
        source,
        [format!("+{}:{MAIN}", refs[MAIN])],
        Some(bytes_limit),
    )?;
    if refs.len() > 1 {
        import(
            &staging,
            seed,
            refs.iter()
                .filter(|(name, _)| name.as_str() != MAIN)
                .map(|(name, id)| format!("+{id}:{name}")),
            Some(bytes_limit),
        )?;
    }
    verify_repo(&staging, refs)?;
    let file = workspace.join("bundle");
    let mut command = git(&staging);
    command
        .args(["bundle", "create"])
        .arg(&file)
        .args(refs.keys())
        .arg("--");
    limit_file_size(&mut command, bytes_limit);
    run(&mut command, "create self-contained bundle")?;
    let empty = workspace.join("empty.git");
    init(&empty, refs, true)?;
    verify_bundle(&empty, &file, refs)?;
    fs::remove_dir_all(staging)?;
    fs::remove_dir_all(empty)?;
    fs::File::open(file)?.sync_all()?;
    Ok(())
}

pub(super) fn restore(path: &Path, bundle: &Path, refs: &Refs, bytes_limit: u64) -> Result<()> {
    init(path, refs, false)?;
    verify_bundle(path, bundle, refs)?;
    // Fetch can't update checked-out main. Point the unborn HEAD away until all refs are verified.
    let unborn = (0..=refs.len())
        .map(|index| format!("refs/heads/records-restore-in-progress-{index}"))
        .find(|name| !refs.contains_key(name))
        .ok_or_else(|| invalid("cannot select an unused restore branch"))?;
    run(
        git(path).args(["symbolic-ref", "HEAD", &unborn]),
        "prepare blank checkout",
    )?;
    import(
        path,
        bundle,
        refs.keys().map(|name| format!("+{name}:{name}")),
        Some(bytes_limit),
    )?;
    verify_repo(path, refs)?;
    run(
        git(path).args(["checkout", "--quiet", "main", "--"]),
        "check out restored main",
    )?;
    Ok(())
}

pub(super) fn install(source: &Path, target: &Path) -> Result<()> {
    let path_c = |path: &Path| {
        std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| Error::Io("invalid restore path".into()))
    };
    let from = path_c(source)?;
    let to = path_c(target)?;
    if unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    if let Some(parent) = target.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}
