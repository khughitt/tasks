//! Import and publish one committed main revision from private Git staging.

use super::transport::{FrozenConfig, write_push_guard};
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAIN: &str = "refs/heads/main";
const CANDIDATE: &str = "refs/records-publish/candidate";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PushConfig {
    source: PathBuf,
    state_dir: PathBuf,
    origin: String,
    host: String,
}

#[derive(Serialize)]
pub(crate) struct PushReceipt {
    pub(crate) version: u8,
    pub(crate) status: &'static str,
    #[serde(rename = "ref")]
    pub(crate) reference: &'static str,
    pub(crate) revision: String,
    checked_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) previous_confirmation_age_seconds: Option<i64>,
}

fn git(dir: &Path) -> Command {
    let mut cmd = crate::git::bounded_at(dir);
    for name in [
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_NAMESPACE",
        "GIT_QUARANTINE_PATH",
        "GIT_SHALLOW_FILE",
    ] {
        cmd.env_remove(name);
    }
    cmd.env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-replace-objects",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .stdin(Stdio::null());
    cmd
}

pub(super) fn read(cmd: &mut Command, phase: &str) -> Result<String> {
    let out = cmd.output().map_err(|error| {
        Error::Io(format!(
            "records push {phase}: cannot run bounded Git: {error}"
        ))
    })?;
    if !out.status.success() {
        // Transport helpers can write credentials to stderr. Report the phase and status only.
        return Err(Error::Validation(format!(
            "records push {phase}: Git returned {}; inspect the configured route",
            out.status
        )));
    }
    String::from_utf8(out.stdout)
        .map_err(|_| Error::Validation(format!("records push {phase}: Git returned invalid text")))
}

fn check(cmd: &mut Command, phase: &str) -> Result<()> {
    read(cmd.stdout(Stdio::null()), phase)?;
    Ok(())
}

fn require_origin(mut cmd: Command, expected: &str) -> Result<()> {
    let fetch = read(
        cmd.args(["remote", "get-url", "--all", "origin"]),
        "effective origin",
    )?;
    if fetch.lines().eq([expected]) {
        Ok(())
    } else {
        Err(Error::Validation(
            "records push: effective origin does not match the approved destination".into(),
        ))
    }
}

fn require_push_origin(mut cmd: Command, expected: &str) -> Result<()> {
    let push = read(
        cmd.args(["remote", "get-url", "--push", "--all", "origin"]),
        "effective origin",
    )?;
    if push.lines().eq([expected]) {
        Ok(())
    } else {
        Err(Error::Validation(
            "records push: effective origin push destination does not match approval".into(),
        ))
    }
}

fn object_id(value: &str, phase: &str) -> Result<String> {
    let id = value.trim_end_matches('\n');
    if matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        Ok(id.to_owned())
    } else {
        Err(Error::Validation(format!(
            "records push {phase}: expected a full Git object ID"
        )))
    }
}

impl PushConfig {
    fn load(path: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(&fs::read_to_string(path)?)
            .map_err(|_| Error::Config("records push: invalid publisher configuration".into()))?;
        let host = fs::read_to_string("/proc/sys/kernel/hostname")?;
        if config.host != host.trim() || config.host.is_empty() {
            return Err(Error::Config(
                "records push: host does not match publisher configuration".into(),
            ));
        }
        if !config.source.is_absolute() || !config.state_dir.is_absolute() {
            return Err(Error::Config(
                "records push: source and state_dir must be absolute".into(),
            ));
        }
        super::route::check_path(&config.source)?;
        config.source = config.source.canonicalize()?;
        config.state_dir = config.state_dir.canonicalize()?;
        let state = fs::metadata(&config.state_dir)?;
        if config.source.starts_with(&config.state_dir)
            || config.state_dir.starts_with(&config.source)
            || !state.is_dir()
            || state.permissions().mode() & 0o077 != 0
            || state.uid() != unsafe { libc::geteuid() }
        {
            return Err(Error::Config("records push: state_dir must be a private owned directory separate from the source".into()));
        }
        if config.origin.is_empty()
            || config.origin.starts_with('-')
            || config.origin.chars().any(char::is_whitespace)
            || !(config.origin.starts_with("file:///")
                || config.origin.starts_with("ssh://")
                || config.origin.starts_with("https://")
                || (config.origin.contains(':')
                    && !config.origin.contains("://")
                    && !config.origin.contains("::")))
        {
            return Err(Error::Config(
                "records push: origin must be a fully qualified file, SSH or HTTPS URL".into(),
            ));
        }
        Ok(config)
    }

    fn lock(&self) -> Result<File> {
        let file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .open(self.state_dir.join("publish.lock"))?;
        file.try_lock().map_err(|error| {
            Error::Io(format!(
                "records push: cannot acquire publisher lock: {error}"
            ))
        })?;
        Ok(file)
    }

    fn previous_confirmation_age(&self) -> Result<Option<i64>> {
        #[derive(Deserialize)]
        struct PriorConfirmation {
            checked_at: String,
        }
        let bytes = match fs::read(self.state_dir.join("push.json")) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let receipt: PriorConfirmation = serde_json::from_slice(&bytes)
            .map_err(|_| Error::Validation("records push: invalid previous confirmation".into()))?;
        let time = ::time::OffsetDateTime::parse(
            &receipt.checked_at,
            &::time::format_description::well_known::Rfc3339,
        )
        .map_err(|_| {
            Error::Validation("records push: invalid previous confirmation time".into())
        })?;
        let seconds = (::time::OffsetDateTime::now_utc() - time).whole_seconds();
        Ok(Some(seconds.max(0)))
    }

    fn stage(&self, object_format: &str) -> Result<PathBuf> {
        let stage = self.state_dir.join("stage.git");
        if !stage.exists() {
            check(
                git(&self.state_dir)
                    .args(["init", "--bare", "--quiet", "--template="])
                    .arg(format!("--object-format={object_format}"))
                    .arg(&stage),
                "initialize staging",
            )?;
        }
        require_private_tree(&stage)?;
        if stage.canonicalize()? != stage
            || read(
                git(&stage).args(["rev-parse", "--is-bare-repository"]),
                "verify staging",
            )?
            .trim()
                != "true"
            || Path::new(
                read(
                    git(&stage).args(["rev-parse", "--absolute-git-dir"]),
                    "verify staging",
                )?
                .trim(),
            ) != stage
        {
            return Err(Error::Config(
                "records push: staging must be its own private bare repository".into(),
            ));
        }
        for file in ["objects/info/alternates", "objects/info/http-alternates"] {
            match fs::symlink_metadata(stage.join(file)) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
                Ok(_) => {
                    return Err(Error::Config(
                        "records push: staging must not use alternate object storage".into(),
                    ));
                }
            }
        }
        let local = read(
            git(&stage).args([
                "config",
                "--local",
                "--no-includes",
                "--name-only",
                "--list",
            ]),
            "verify staging config",
        )?;
        if local.lines().any(|name| {
            !matches!(
                name,
                "core.repositoryformatversion"
                    | "core.filemode"
                    | "core.bare"
                    | "extensions.objectformat"
                    | "remote.origin.url"
                    | "remote.origin.pushurl"
            )
        }) {
            return Err(Error::Config(
                "records push: staging contains unexpected Git configuration".into(),
            ));
        }
        check(
            git(&stage).args([
                "config",
                "--local",
                "--replace-all",
                "remote.origin.url",
                &self.origin,
            ]),
            "configure staging origin",
        )?;
        check(
            git(&stage).args([
                "config",
                "--local",
                "--replace-all",
                "remote.origin.pushurl",
                &self.origin,
            ]),
            "configure staging push destination",
        )?;
        Ok(stage)
    }
}

fn require_private_tree(root: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(root)?;
    if metadata.file_type().is_symlink() || (metadata.is_file() && metadata.nlink() != 1) {
        return Err(Error::Config(
            "records push: staging contains a symbolic or hard link".into(),
        ));
    }
    if metadata.is_dir() {
        for child in fs::read_dir(root)? {
            require_private_tree(&child?.path())?;
        }
    } else if !metadata.is_file() {
        return Err(Error::Config(
            "records push: staging contains an unexpected filesystem entry".into(),
        ));
    }
    Ok(())
}

fn bound_stage(config: &PushConfig, stage: &Path, hooks_path: &Path) -> Command {
    let mut cmd = git(&config.source);
    // The pre-push policy sees the registered records checkout. Its object operations
    // use the private Git directory, which also receives all tracking/ref updates.
    cmd.arg("--git-dir")
        .arg(stage)
        .arg("--work-tree")
        .arg(&config.source)
        .args([
            "-c",
            "core.bare=false",
            "-c",
            "remote.origin.mirror=false",
            "-c",
            "http.followRedirects=false",
            "-c",
        ])
        .arg(format!("core.hooksPath={}", hooks_path.display()));
    cmd
}

fn remote_tip(mut cmd: Command) -> Result<String> {
    let output = read(
        cmd.args(["ls-remote", "--exit-code", "--refs", "origin", MAIN]),
        "observe remote main",
    )?;
    let (id, name) = output
        .strip_suffix('\n')
        .unwrap_or(&output)
        .split_once('\t')
        .ok_or_else(|| Error::Validation("records push: remote did not report main".into()))?;
    if name != MAIN {
        return Err(Error::Validation(
            "records push: remote reported an ambiguous main".into(),
        ));
    }
    object_id(id, "observe remote main")
}

pub(crate) fn push(path: &Path) -> Result<PushReceipt> {
    let config = PushConfig::load(path)?;
    let _lock = config.lock()?;
    let age = config.previous_confirmation_age()?;
    publish(&config, age).map_err(|error| match age {
        Some(seconds) => Error::Validation(format!(
            "{error}. Previous confirmation age {seconds} seconds"
        )),
        None => error,
    })
}

fn publish(config: &PushConfig, age: Option<i64>) -> Result<PushReceipt> {
    let source = &config.source;
    let top = read(
        git(source).args(["rev-parse", "--show-toplevel"]),
        "verify source checkout",
    )?;
    if Path::new(top.trim_end_matches('\n')) != source {
        return Err(Error::Config(
            "records push: source must be a Git checkout root".into(),
        ));
    }
    require_origin(git(source), &config.origin)?;
    require_push_origin(git(source), &config.origin)?;
    let pin = read(
        git(source).args(["rev-parse", "--verify", "refs/heads/main^{commit}"]),
        "pin source main",
    )?;
    let revision = object_id(&pin, "pin source main")?;
    let format = if revision.len() == 40 {
        "sha1"
    } else {
        "sha256"
    };
    check(
        git(source).args([
            "rev-list",
            "--objects",
            "--missing=error",
            "--no-object-names",
            &revision,
        ]),
        "verify source connectivity",
    )?;
    let stage = config.stage(format)?;
    let hooks = read(
        git(source).args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"]),
        "resolve source hooks",
    )?;
    let source_hooks = Path::new(hooks.trim_end_matches('\n'));
    let guarded_hooks = write_push_guard(&stage)?;
    let frozen = FrozenConfig::capture(bound_stage(config, &stage, &guarded_hooks))?;
    let stage_command = || {
        let mut cmd = bound_stage(config, &stage, &guarded_hooks);
        frozen.apply(&mut cmd);
        cmd
    };
    require_origin(stage_command(), &config.origin)?;
    require_push_origin(stage_command(), &config.origin)?;
    check(
        git(&stage)
            .args(["fetch", "--no-tags", "--no-write-fetch-head", "--"])
            .arg(source)
            .arg(format!("+{revision}:{CANDIDATE}")),
        "import pinned source",
    )?;
    check(
        git(&stage).args([
            "fsck",
            "--connectivity-only",
            "--no-dangling",
            "--no-reflogs",
            &revision,
        ]),
        "verify source connectivity",
    )?;
    let before = remote_tip(stage_command())?;
    let status = if before == revision {
        "already-current"
    } else {
        let outcome = check(
            stage_command()
                .env("TASKS_RECORDS_EXPECTED_DESTINATION", &config.origin)
                .env("TASKS_RECORDS_EXPECTED_MAIN", &before)
                .env(
                    "TASKS_RECORDS_SOURCE_PRE_PUSH",
                    source_hooks.join("pre-push"),
                )
                .args(["push", "--no-follow-tags", "origin"])
                .arg(format!("{revision}:{MAIN}")),
            "publish via fast-forward and pre-push policy",
        );
        // A timeout can occur after the remote update. Confirm before retrying or
        // replacing the prior receipt. The next invocation starts with a fresh pin.
        if remote_tip(stage_command())? != revision {
            outcome?;
            return Err(Error::Validation(
                "records push: fast-forward could not be confirmed at origin".into(),
            ));
        }
        "published"
    };
    let checked_at = ::time::OffsetDateTime::now_utc()
        .format(&::time::format_description::well_known::Rfc3339)
        .map_err(|error| {
            Error::Io(format!(
                "records push: could not format confirmation time: {error}"
            ))
        })?;
    let receipt = PushReceipt {
        version: 1,
        status,
        reference: MAIN,
        revision,
        checked_at,
        previous_confirmation_age_seconds: age,
    };
    crate::repo::atomic_write(
        &config.state_dir.join("push.json"),
        &serde_json::to_vec(&receipt).expect("publication receipt serializes"),
    )?;
    Ok(receipt)
}
