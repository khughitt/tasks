//! Encrypted rclone remote operations: candidate listing, quota binding & admission,
//! streaming upload from a verified open handle, and verified streaming read-back/fetch.

use crate::attachments::blob::cache::{
    self, CHUNK_BYTES, CacheError, VerifiedCacheObject, create_private_staging_file,
};
use crate::attachments::blob::valid_sha256;
use crate::config::BlobStoreConfig;
use crate::error::Error;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct RcloneClient {
    pub bin: PathBuf,
    pub extra_env: Vec<(OsString, OsString)>,
    clear_env: bool,
    timeout: Option<&'static str>,
}

impl Default for RcloneClient {
    fn default() -> Self {
        let bin = std::env::var_os("TASKS_RCLONE_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("rclone"));
        Self {
            bin,
            extra_env: Vec::new(),
            clear_env: false,
            timeout: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    Capacity {
        required_upload_bytes: u64,
        reserve_bytes: u64,
        free_bytes: Option<u64>,
        detail: String,
    },
    BindingMismatch(String),
    Auth(String),
    Availability(String),
    Integrity(String),
    NotFound(String),
    /// The configured remote's own directory does not exist; holds that remote.
    StoreDirectoryNotFound(String),
    Cancelled,
    Cache(String),
    Local(String),
}

impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Capacity {
                required_upload_bytes,
                reserve_bytes,
                free_bytes,
                detail,
            } => match free_bytes {
                Some(free) => write!(
                    f,
                    "insufficient remote capacity: required upload {required_upload_bytes} bytes + reserve {reserve_bytes} bytes, reported free {free} bytes ({detail})"
                ),
                None => write!(
                    f,
                    "remote free capacity unavailable: required upload {required_upload_bytes} bytes + reserve {reserve_bytes} bytes ({detail})"
                ),
            },
            Self::BindingMismatch(d) => write!(f, "quota remote binding mismatch: {d}"),
            Self::Auth(d) => write!(f, "remote authentication failure: {d}"),
            Self::Availability(d) => write!(f, "remote unavailable: {d}"),
            Self::Integrity(d) => write!(f, "remote integrity failure: {d}"),
            Self::NotFound(d) => write!(f, "remote object not found: {d}"),
            Self::StoreDirectoryNotFound(remote) => write!(
                f,
                "remote store directory not found: {remote}; check the configured remote, then create it once with `rclone mkdir {}`",
                crate::stale::quote(remote)
            ),
            Self::Cancelled => write!(f, "remote operation cancelled"),
            Self::Cache(d) => write!(f, "local cache error: {d}"),
            Self::Local(d) => write!(f, "local error: {d}"),
        }
    }
}

impl From<CacheError> for RemoteError {
    fn from(value: CacheError) -> Self {
        match value {
            CacheError::Cancelled => RemoteError::Cancelled,
            other => RemoteError::Cache(other.to_string()),
        }
    }
}

impl From<RemoteError> for Error {
    fn from(value: RemoteError) -> Self {
        match value {
            RemoteError::BindingMismatch(d) => Error::Config(d),
            other => Error::Io(other.to_string()),
        }
    }
}

pub type RemoteResult<T> = std::result::Result<T, RemoteError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateListing {
    /// Distinct non-ambiguous candidate filenames `<sha256>.<uuid>`.
    pub unique_candidates: Vec<String>,
    /// Physical filenames that appeared more than once in the remote directory listing.
    pub ambiguous_names: Vec<String>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadOutcome {
    Reused {
        candidate: String,
        ambiguous_names: Vec<String>,
    },
    Uploaded {
        candidate: String,
        ambiguous_names: Vec<String>,
    },
}

/// Exact rclone crypt encrypted size: `N + 32 + 16 * ceil(N / 65_536)` with checked arithmetic.
pub fn encrypted_size(plaintext_bytes: u64) -> Option<u64> {
    const HEADER: u64 = 32;
    const BLOCK_DATA: u64 = 65_536;
    const BLOCK_MAC: u64 = 16;
    let blocks = plaintext_bytes.div_ceil(BLOCK_DATA);
    let overhead = blocks.checked_mul(BLOCK_MAC)?.checked_add(HEADER)?;
    plaintext_bytes.checked_add(overhead)
}

pub fn check_quota_admission(
    plaintext_bytes: u64,
    reserve_bytes: u64,
    free_bytes: Option<u64>,
    reason_if_unknown: &str,
) -> RemoteResult<u64> {
    let Some(enc_bytes) = encrypted_size(plaintext_bytes) else {
        return Err(RemoteError::Capacity {
            required_upload_bytes: plaintext_bytes,
            reserve_bytes,
            free_bytes,
            detail: "encrypted size calculation overflowed u64".into(),
        });
    };
    check_encrypted_quota_admission(enc_bytes, reserve_bytes, free_bytes, reason_if_unknown)
}

pub(crate) fn check_encrypted_quota_admission(
    enc_bytes: u64,
    reserve_bytes: u64,
    free_bytes: Option<u64>,
    reason_if_unknown: &str,
) -> RemoteResult<u64> {
    let Some(needed) = enc_bytes.checked_add(reserve_bytes) else {
        return Err(RemoteError::Capacity {
            required_upload_bytes: enc_bytes,
            reserve_bytes,
            free_bytes,
            detail: "required upload bytes plus reserve overflowed u64".into(),
        });
    };
    let Some(free) = free_bytes else {
        return Err(RemoteError::Capacity {
            required_upload_bytes: enc_bytes,
            reserve_bytes,
            free_bytes: None,
            detail: reason_if_unknown.to_owned(),
        });
    };
    if free < needed {
        return Err(RemoteError::Capacity {
            required_upload_bytes: enc_bytes,
            reserve_bytes,
            free_bytes: Some(free),
            detail: format!("short by {} bytes", needed - free),
        });
    }
    Ok(enc_bytes)
}

/// rclone's exit status for "directory not found".
const RCLONE_DIRECTORY_NOT_FOUND: i32 = 3;

const AUTH_MARKERS: [&str; 7] = [
    "401",
    "403",
    "unauthorized",
    "invalid_grant",
    "token expired",
    "authentication",
    "oauth",
];

fn is_auth_stderr(stderr: &str) -> bool {
    let lower = stderr.to_ascii_lowercase();
    AUTH_MARKERS.iter().any(|marker| lower.contains(marker))
}

fn set_nonblocking(reader: &impl AsRawFd, description: &str) -> RemoteResult<()> {
    let fd = reader.as_raw_fd();
    // A wrapper's subprocess can keep a pipe open after the direct child exits.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(RemoteError::Availability(format!(
            "failed to set {description} nonblocking: {}",
            io::Error::last_os_error()
        )));
    }
    Ok(())
}

fn collect_child(
    child: &mut Child,
    cancel: &AtomicBool,
    context: &str,
    mut on_stdout: impl FnMut(&[u8]) -> RemoteResult<()>,
) -> RemoteResult<(ExitStatus, Vec<u8>, bool)> {
    const DIAGNOSTIC_BYTES: usize = 16 * 1024;
    let overlap = AUTH_MARKERS
        .iter()
        .map(|marker| marker.len())
        .max()
        .unwrap()
        - 1;
    let mut stderr = child.stderr.take().expect("stderr piped");
    set_nonblocking(&stderr, &format!("{context} stderr"))?;
    let mut stdout = child.stdout.take();
    if let Some(reader) = stdout.as_ref() {
        set_nonblocking(reader, &format!("{context} stdout"))?;
    }
    let mut stdout_open = stdout.is_some();
    let mut stdout_buf = vec![0u8; CHUNK_BYTES];
    let mut buf = [0u8; 8192];
    let mut retained = Vec::new();
    let mut seen_auth = false;
    let mut carry = 0;
    let mut status = None;
    loop {
        let mut made_progress = false;
        if cancel.load(Ordering::Relaxed) {
            return Err(RemoteError::Cancelled);
        }
        if status.is_none() {
            status = child.try_wait().map_err(|e| {
                RemoteError::Availability(format!("failed waiting on {context}: {e}"))
            })?;
        }
        if stdout_open {
            match stdout.as_mut().unwrap().read(&mut stdout_buf) {
                Ok(0) => stdout_open = false,
                Ok(n) => {
                    on_stdout(&stdout_buf[..n])?;
                    made_progress = true;
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() != io::ErrorKind::WouldBlock => {
                    return Err(RemoteError::Availability(format!(
                        "failed to read {context} stdout: {e}"
                    )));
                }
                Err(_) => {}
            }
        }
        let n = match stderr.read(&mut buf[carry..]) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
            Err(e) => {
                return Err(RemoteError::Availability(format!(
                    "failed to read {context} stderr: {e}"
                )));
            }
        };
        if n == 0 {
            if let Some(status) = status
                && !stdout_open
            {
                return Ok((status, retained, seen_auth));
            }
            if !made_progress {
                std::thread::sleep(Duration::from_millis(5));
            }
            continue;
        }
        let total = carry + n;
        let keep = n.min(DIAGNOSTIC_BYTES - retained.len());
        retained.extend_from_slice(&buf[carry..carry + keep]);
        // Detect auth errors in discarded output and across read boundaries.
        seen_auth = seen_auth || is_auth_stderr(&String::from_utf8_lossy(&buf[..total]));
        carry = total.min(overlap);
        buf.copy_within(total - carry..total, 0);
    }
}

fn classify_rclone_failure(
    context: &str,
    status: std::process::ExitStatus,
    stderr: &str,
) -> RemoteError {
    rclone_failure(context, status, stderr, is_auth_stderr(stderr))
}

fn rclone_failure(
    context: &str,
    status: std::process::ExitStatus,
    stderr: &str,
    is_auth: bool,
) -> RemoteError {
    let trimmed = stderr.trim();
    let msg = if trimmed.is_empty() {
        format!("{context}: rclone exited with {status}")
    } else {
        format!("{context}: rclone exited with {status}: {trimmed}")
    };
    if is_auth {
        RemoteError::Auth(msg)
    } else {
        RemoteError::Availability(msg)
    }
}

fn wait_for_upload(
    mut child: Child,
    cancel: &AtomicBool,
) -> RemoteResult<(ExitStatus, Vec<u8>, bool)> {
    let result = collect_child(&mut child, cancel, "rclone rcat", |_| Ok(()));
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn wait_for_cat(
    mut child: Child,
    cancel: &AtomicBool,
    candidate: &str,
    on_stdout: impl FnMut(&[u8]) -> RemoteResult<()>,
) -> RemoteResult<(ExitStatus, Vec<u8>, bool)> {
    let context = format!("rclone cat {candidate}");
    let result = collect_child(&mut child, cancel, &context, on_stdout);
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn remote_prefix_name(remote: &str) -> Option<&str> {
    let (name, _) = remote.split_once(':')?;
    (!name.is_empty()).then_some(name)
}

fn join_remote(remote: &str, name: &str) -> String {
    if remote.ends_with('/') || remote.ends_with(':') {
        format!("{remote}{name}")
    } else {
        format!("{remote}/{name}")
    }
}

fn matches_digest_candidate(name: &str, sha256: &str) -> bool {
    let Some(rest) = name.strip_prefix(sha256) else {
        return false;
    };
    let Some(suffix) = rest.strip_prefix('.') else {
        return false;
    };
    !suffix.is_empty() && !suffix.contains('/') && !suffix.contains('\0')
}

impl RcloneClient {
    pub(crate) fn bounded_with_config(config: &Path) -> Self {
        Self {
            bin: PathBuf::from("rclone"),
            extra_env: vec![
                ("RCLONE_CONFIG".into(), config.as_os_str().to_owned()),
                ("RCLONE_ASK_PASSWORD".into(), "false".into()),
            ],
            clear_env: false,
            timeout: Some("300s"),
        }
    }

    pub(crate) fn command(&self) -> Command {
        self.command_with_timeout(self.timeout)
    }

    pub(crate) fn command_with_timeout(&self, timeout: Option<&str>) -> Command {
        let mut cmd = if let Some(timeout) = timeout {
            let mut cmd = Command::new("timeout");
            cmd.args(["--kill-after=5s", timeout]).arg(&self.bin);
            cmd
        } else {
            Command::new(&self.bin)
        };
        if self.clear_env {
            cmd.env_clear();
        }
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }
        cmd
    }

    /// Verifies that the configured crypt remote's underlying target matches `store.quota_remote`,
    /// and rejects rclone connection-string or environment overrides that could redirect the crypt
    /// remote or quota remote away from the validated config-file binding.
    pub fn verify_quota_binding(&self, store: &BlobStoreConfig) -> RemoteResult<()> {
        self.verify_crypt_binding(&store.remote, &store.quota_remote, false)
    }

    pub(crate) fn verify_crypt_binding(
        &self,
        remote: &str,
        quota_remote: &str,
        require_drive: bool,
    ) -> RemoteResult<()> {
        let crypt_name = remote_prefix_name(remote).ok_or_else(|| {
            RemoteError::BindingMismatch(format!(
                "configured remote {:?} must name an rclone remote with ':'",
                remote
            ))
        })?;
        if crypt_name.contains(',') {
            return Err(RemoteError::BindingMismatch(format!(
                "configured remote {:?} must not use rclone connection-string overrides",
                remote
            )));
        }
        let quota_name = quota_remote.trim_end_matches(':');
        if quota_name.is_empty() {
            return Err(RemoteError::BindingMismatch(
                "configured quota_remote is empty".into(),
            ));
        }
        if quota_name.contains(',') {
            return Err(RemoteError::BindingMismatch(format!(
                "configured quota_remote {:?} must not use rclone connection-string overrides",
                quota_remote
            )));
        }

        let norm = |name: &str| name.to_ascii_uppercase().replace('-', "_");
        let crypt_prefix = format!("RCLONE_CONFIG_{}_", norm(crypt_name));
        let quota_prefix = format!("RCLONE_CONFIG_{}_", norm(quota_name));
        let mut effective_env: Vec<String> = std::env::vars_os()
            .map(|(k, _)| k.to_string_lossy().into_owned())
            .collect();
        for (k, _) in &self.extra_env {
            effective_env.push(k.to_string_lossy().into_owned());
        }
        for key in effective_env {
            let upper = key.to_ascii_uppercase();
            if upper == "RCLONE_CRYPT_REMOTE"
                || upper.starts_with(&crypt_prefix)
                || upper.starts_with(&quota_prefix)
            {
                return Err(RemoteError::BindingMismatch(format!(
                    "rclone environment override {key} can redirect {crypt_name:?} or {quota_name:?} away from rclone config; unset it before uploading"
                )));
            }
        }

        let output = self
            .command()
            .args(["config", "dump"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| {
                RemoteError::Availability(format!("failed to run rclone config dump: {e}"))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(classify_rclone_failure(
                "config dump",
                output.status,
                &stderr,
            ));
        }
        let parsed: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
            RemoteError::BindingMismatch(format!("invalid rclone config dump JSON: {e}"))
        })?;
        let Some(section) = parsed.get(crypt_name).and_then(Value::as_object) else {
            return Err(RemoteError::BindingMismatch(format!(
                "rclone remote {crypt_name:?} not found in rclone config"
            )));
        };
        let remote_type = section
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if remote_type != "crypt" {
            return Err(RemoteError::BindingMismatch(format!(
                "rclone remote {crypt_name:?} has type {remote_type:?}, expected \"crypt\""
            )));
        }
        let underlying = section
            .get("remote")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let Some(underlying_name) = remote_prefix_name(underlying) else {
            return Err(RemoteError::BindingMismatch(format!(
                "crypt remote {crypt_name:?} points to {underlying:?}, which does not name an underlying remote"
            )));
        };
        if underlying_name != quota_name {
            return Err(RemoteError::BindingMismatch(format!(
                "crypt remote {crypt_name:?} targets underlying remote {underlying_name:?}, which does not match configured quota_remote {quota_name:?}"
            )));
        }
        if require_drive {
            let drive = &parsed[quota_name];
            let enabled = |value: &Value| {
                !matches!(value.as_str(), Some("false" | "")) && value.as_bool() != Some(false)
            };
            if drive["type"].as_str() != Some("drive")
                || section.get("no_data_encryption").is_some_and(enabled)
                || drive.get("env_auth").is_some_and(enabled)
                || drive
                    .get("service_account_file")
                    .is_some_and(|value| value.as_str() != Some(""))
            {
                return Err(RemoteError::BindingMismatch(
                    "records backups require data encryption and a Drive credential bound by the pinned configuration".into(),
                ));
            }
        }
        Ok(())
    }

    /// Queries fresh free bytes via `rclone about <quota_remote>: --json`.
    pub fn query_free_bytes(&self, quota_remote: &str) -> RemoteResult<u64> {
        let target = if quota_remote.ends_with(':') {
            quota_remote.to_owned()
        } else {
            format!("{quota_remote}:")
        };
        let output = self
            .command()
            .args(["about", &target, "--json"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| RemoteError::Availability(format!("failed to run rclone about: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(classify_rclone_failure("about", output.status, &stderr));
        }
        let parsed: Value = serde_json::from_slice(&output.stdout)
            .map_err(|e| RemoteError::Availability(format!("invalid rclone about JSON: {e}")))?;
        let Some(obj) = parsed.as_object() else {
            return Err(RemoteError::Availability(
                "rclone about JSON is not an object".into(),
            ));
        };
        match obj.get("free") {
            Some(Value::Number(n)) => n.as_u64().ok_or_else(|| {
                RemoteError::Availability(format!(
                    "rclone about \"free\" is not a nonnegative integer: {n}"
                ))
            }),
            Some(other) => Err(RemoteError::Availability(format!(
                "rclone about \"free\" is not an integer: {other}"
            ))),
            None => Err(RemoteError::Availability(
                "rclone about JSON is missing integer \"free\" field".into(),
            )),
        }
    }

    /// Lists all file entries in the provisioned flat remote directory.
    pub fn list_all_entries(&self, remote: &str) -> RemoteResult<Vec<String>> {
        let output = self
            .command()
            .args([
                "lsjson",
                "--files-only",
                "--no-modtime",
                "--no-mimetype",
                remote,
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| RemoteError::Availability(format!("failed to run rclone lsjson: {e}")))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(
                match classify_rclone_failure("lsjson", output.status, &stderr) {
                    RemoteError::Availability(_)
                        if output.status.code() == Some(RCLONE_DIRECTORY_NOT_FOUND) =>
                    {
                        RemoteError::StoreDirectoryNotFound(remote.to_owned())
                    }
                    other => other,
                },
            );
        }
        let parsed: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
            RemoteError::Availability(format!("incomplete or invalid rclone lsjson output: {e}"))
        })?;
        let Some(arr) = parsed.as_array() else {
            return Err(RemoteError::Availability(
                "rclone lsjson output is not a JSON array".into(),
            ));
        };
        let mut names = Vec::with_capacity(arr.len());
        for entry in arr {
            let Some(name) = entry.get("Name").and_then(Value::as_str) else {
                return Err(RemoteError::Availability(
                    "rclone lsjson entry missing string Name".into(),
                ));
            };
            names.push(name.to_owned());
        }
        Ok(names)
    }

    pub fn list_candidates(&self, remote: &str, sha256: &str) -> RemoteResult<CandidateListing> {
        if !valid_sha256(sha256) {
            return Err(RemoteError::Integrity(format!(
                "invalid blob digest {sha256:?}"
            )));
        }
        let entries = self.list_all_entries(remote)?;
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for name in entries {
            if matches_digest_candidate(&name, sha256) {
                *counts.entry(name).or_insert(0) += 1;
            }
        }
        let mut unique_candidates = Vec::new();
        let mut ambiguous_names = Vec::new();
        for (name, count) in counts {
            if count > 1 {
                ambiguous_names.push(name);
            } else {
                unique_candidates.push(name);
            }
        }
        Ok(CandidateListing {
            unique_candidates,
            ambiguous_names,
        })
    }

    /// Streams a remote candidate through crypt to a hash sink (zero local files) and verifies
    /// its SHA-256 and optional expected byte count.
    pub fn verify_candidate_stream(
        &self,
        remote: &str,
        candidate: &str,
        expected_sha256: &str,
        expected_bytes: Option<u64>,
        cancel: &AtomicBool,
    ) -> RemoteResult<u64> {
        let target = join_remote(remote, candidate);
        let child = self
            .command()
            .args(["cat", &target])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| RemoteError::Availability(format!("failed to spawn rclone cat: {e}")))?;

        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let (status, stderr_buf, is_auth) = wait_for_cat(child, cancel, candidate, |chunk| {
            hasher.update(chunk);
            total = total.checked_add(chunk.len() as u64).ok_or_else(|| {
                RemoteError::Integrity("remote stream byte count overflow".into())
            })?;
            Ok(())
        })?;
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr_buf);
            return Err(rclone_failure(
                &format!("cat {candidate}"),
                status,
                &stderr,
                is_auth,
            ));
        }

        let actual_sha = format!("{:x}", hasher.finalize());
        if actual_sha != expected_sha256 {
            return Err(RemoteError::Integrity(format!(
                "remote candidate {candidate} digest mismatch: expected {expected_sha256}, got {actual_sha}"
            )));
        }
        if let Some(want_bytes) = expected_bytes
            && total != want_bytes
        {
            return Err(RemoteError::Integrity(format!(
                "remote candidate {candidate} length mismatch: expected {want_bytes} bytes, got {total}"
            )));
        }
        Ok(total)
    }

    /// Ensures `obj` is verified on the encrypted remote: reuses an existing verified candidate
    /// (zero quota or upload calls) or enforces binding + fresh quota admission, uploads from
    /// a duplicated descriptor of `obj.file` with `--size <bytes> --retries 1`, and verifies
    /// the uploaded candidate by full decrypted read-back.
    pub fn ensure_remote_verified(
        &self,
        store_id: &str,
        store: &BlobStoreConfig,
        obj: &mut VerifiedCacheObject,
        cancel: &AtomicBool,
    ) -> RemoteResult<UploadOutcome> {
        self.ensure_remote_verified_with_uuid(
            store_id,
            store,
            obj,
            cancel,
            crate::entries::new_uuidv4,
        )
    }

    fn ensure_remote_verified_with_uuid(
        &self,
        store_id: &str,
        store: &BlobStoreConfig,
        obj: &mut VerifiedCacheObject,
        cancel: &AtomicBool,
        new_uuid: impl FnOnce() -> crate::error::Result<String>,
    ) -> RemoteResult<UploadOutcome> {
        if cancel.load(Ordering::Relaxed) {
            return Err(RemoteError::Cancelled);
        }
        // Validate crypt/quota binding and reject env/connection-string overrides BEFORE listing
        // or reusing any candidate so an overridden backend can never satisfy verification.
        self.verify_quota_binding(store)?;
        let listing = self.list_candidates(&store.remote, &obj.sha256)?;
        for candidate in &listing.unique_candidates {
            if cancel.load(Ordering::Relaxed) {
                return Err(RemoteError::Cancelled);
            }
            match self.verify_candidate_stream(
                &store.remote,
                candidate,
                &obj.sha256,
                Some(obj.bytes),
                cancel,
            ) {
                Ok(_) => {
                    return Ok(UploadOutcome::Reused {
                        candidate: candidate.clone(),
                        ambiguous_names: listing.ambiguous_names,
                    });
                }
                Err(RemoteError::Cancelled) => return Err(RemoteError::Cancelled),
                Err(RemoteError::Auth(e)) => return Err(RemoteError::Auth(e)),
                Err(_) => continue,
            }
        }

        // No existing verified candidate: enforce reserve config and fresh quota.
        let reserve_bytes = store
            .require_upload_reserve(store_id)
            .map_err(|e| RemoteError::BindingMismatch(e.to_string()))?;
        let free_bytes = match self.query_free_bytes(&store.quota_remote) {
            Ok(free) => Some(free),
            Err(RemoteError::Auth(e)) => return Err(RemoteError::Auth(e)),
            Err(e) => {
                check_quota_admission(obj.bytes, reserve_bytes, None, &e.to_string())?;
                unreachable!("None free_bytes always errors");
            }
        };
        check_quota_admission(obj.bytes, reserve_bytes, free_bytes, "quota unavailable")?;

        if cancel.load(Ordering::Relaxed) {
            return Err(RemoteError::Cancelled);
        }

        let upload_uuid = new_uuid()
            .map_err(|e| RemoteError::Local(format!("failed to generate upload UUID: {e}")))?;

        // Rewind verified open handle and pass duplicated fd as stdin to rclone rcat.
        obj.file
            .seek(SeekFrom::Start(0))
            .map_err(|e| RemoteError::Cache(format!("failed to rewind verified handle: {e}")))?;
        let stdin_fd = obj.file.try_clone().map_err(|e| {
            RemoteError::Cache(format!("failed to duplicate verified file handle: {e}"))
        })?;

        let candidate = format!("{}.{}", obj.sha256, upload_uuid);
        let dest = join_remote(&store.remote, &candidate);
        let size_arg = obj.bytes.to_string();

        // Round-3 plan correction: keep --retries 1, omit --low-level-retries so transient
        // chunk retries stay at rclone's default while whole-transfer retries return to tasks.
        let child = self
            .command()
            .args(["rcat", &dest, "--size", &size_arg, "--retries", "1"])
            .stdin(Stdio::from(stdin_fd))
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| RemoteError::Availability(format!("failed to spawn rclone rcat: {e}")))?;

        let (status, stderr_buf, is_auth) = wait_for_upload(child, cancel)?;
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr_buf);
            return Err(rclone_failure("rcat", status, &stderr, is_auth));
        }

        // Verify uploaded bytes by full decrypted read-back through crypt.
        self.verify_candidate_stream(
            &store.remote,
            &candidate,
            &obj.sha256,
            Some(obj.bytes),
            cancel,
        )?;

        Ok(UploadOutcome::Uploaded {
            candidate,
            ambiguous_names: listing.ambiguous_names,
        })
    }

    /// Fetches a verified object from the remote into private cache staging and atomically
    /// installs it under `store.cache_dir`. Unusable candidates cannot mask a good one.
    pub fn fetch_verified_to_cache(
        &self,
        store: &BlobStoreConfig,
        sha256: &str,
        expected_bytes: Option<u64>,
        cancel: &AtomicBool,
    ) -> RemoteResult<VerifiedCacheObject> {
        self.with_verified_download(store, sha256, expected_bytes, cancel, |path| {
            Ok(cache::install_staged_file(&store.cache_dir, path, sha256)?)
        })
    }

    pub(crate) fn repair_cached(
        &self,
        store: &BlobStoreConfig,
        sha256: &str,
        expected_bytes: u64,
        cancel: &AtomicBool,
    ) -> crate::error::Result<Option<PathBuf>> {
        self.with_verified_download(store, sha256, Some(expected_bytes), cancel, |path| {
            Ok(cache::replace_staged_file(&store.cache_dir, path, sha256)?)
        })
    }

    fn with_verified_download<T, E: From<RemoteError>>(
        &self,
        store: &BlobStoreConfig,
        sha256: &str,
        expected_bytes: Option<u64>,
        cancel: &AtomicBool,
        install: impl Fn(&Path) -> Result<T, E>,
    ) -> Result<T, E> {
        if cancel.load(Ordering::Relaxed) {
            return Err(RemoteError::Cancelled.into());
        }
        let listing = self.list_candidates(&store.remote, sha256)?;
        if listing.unique_candidates.is_empty() {
            if !listing.ambiguous_names.is_empty() {
                return Err(RemoteError::Availability(format!(
                    "only ambiguous remote candidate filename(s) found for {sha256}: {}",
                    listing.ambiguous_names.join(", ")
                ))
                .into());
            }
            return Err(RemoteError::NotFound(format!(
                "no remote candidates found for {sha256} in {}",
                store.remote
            ))
            .into());
        }

        let mut last_err: Option<RemoteError> = None;
        for candidate in &listing.unique_candidates {
            if cancel.load(Ordering::Relaxed) {
                return Err(RemoteError::Cancelled.into());
            }
            match self.download_one_candidate(store, candidate, sha256, expected_bytes, cancel) {
                Ok(path) => {
                    let result = install(&path);
                    let _ = fs::remove_file(&path);
                    return result;
                }
                Err(e @ (RemoteError::Cancelled | RemoteError::Auth(_))) => return Err(e.into()),
                Err(e) => last_err = Some(e),
            }
        }
        Err(last_err
            .unwrap_or_else(|| {
                RemoteError::Integrity(format!("no remote candidate verified for {sha256}"))
            })
            .into())
    }

    fn download_one_candidate(
        &self,
        store: &BlobStoreConfig,
        candidate: &str,
        expected_sha256: &str,
        expected_bytes: Option<u64>,
        cancel: &AtomicBool,
    ) -> RemoteResult<PathBuf> {
        let (mut tmp_file, tmp_path) = create_private_staging_file(&store.cache_dir)?;
        let target = join_remote(&store.remote, candidate);
        let child = match self
            .command()
            .args(["cat", &target])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                drop(tmp_file);
                let _ = fs::remove_file(&tmp_path);
                return Err(RemoteError::Availability(format!(
                    "failed to spawn rclone cat: {e}"
                )));
            }
        };

        let mut hasher = Sha256::new();
        let mut total: u64 = 0;
        let (status, stderr_buf, is_auth) = match wait_for_cat(child, cancel, candidate, |chunk| {
            tmp_file
                .write_all(chunk)
                .map_err(|e| RemoteError::Cache(format!("failed writing staged download: {e}")))?;
            hasher.update(chunk);
            total = total.saturating_add(chunk.len() as u64);
            Ok(())
        }) {
            Ok(output) => output,
            Err(e) => {
                drop(tmp_file);
                let _ = fs::remove_file(&tmp_path);
                return Err(e);
            }
        };
        if !status.success() {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            let stderr = String::from_utf8_lossy(&stderr_buf);
            return Err(rclone_failure(
                &format!("cat {candidate}"),
                status,
                &stderr,
                is_auth,
            ));
        }

        let actual_sha = format!("{:x}", hasher.finalize());
        if actual_sha != expected_sha256 || expected_bytes.is_some_and(|want| total != want) {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            return Err(RemoteError::Integrity(format!(
                "downloaded candidate {candidate} failed verification (sha256 {actual_sha}, {total} bytes)"
            )));
        }

        if let Err(e) = tmp_file.sync_all() {
            drop(tmp_file);
            let _ = fs::remove_file(&tmp_path);
            return Err(RemoteError::Cache(format!(
                "sync staged download failed: {e}"
            )));
        }
        drop(tmp_file);

        Ok(tmp_path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attachments::blob::cache::{StagedInput, stage_reader_with};
    use std::path::Path;

    fn fake_rclone_client(dir: &Path) -> RcloneClient {
        let script =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-rclone.py");
        RcloneClient {
            bin: script,
            extra_env: vec![
                (
                    OsString::from("PATH"),
                    std::env::var_os("PATH").expect("PATH is set"),
                ),
                (OsString::from("HOME"), dir.as_os_str().to_os_string()),
                (OsString::from("LC_CTYPE"), OsString::from("C.UTF-8")),
                (
                    OsString::from("FAKE_RCLONE_DIR"),
                    dir.as_os_str().to_os_string(),
                ),
            ],
            clear_env: true,
            timeout: None,
        }
    }

    fn write_state(dir: &Path, state: Value) {
        fs::create_dir_all(dir).unwrap();
        fs::write(
            dir.join("state.json"),
            serde_json::to_string(&state).unwrap(),
        )
        .unwrap();
    }

    fn read_calls(dir: &Path) -> Vec<Value> {
        let path = dir.join("calls.jsonl");
        if !path.exists() {
            return Vec::new();
        }
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn blob_remote_fake_client_isolates_environment() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let client = fake_rclone_client(&fake_dir);
        client
            .list_candidates("tasks-crypt:blobs", &"a".repeat(64))
            .unwrap();

        let calls = read_calls(&fake_dir);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["test_env_isolated"], true);
    }

    fn default_store(cache_dir: PathBuf, reserve_bytes: u64) -> BlobStoreConfig {
        BlobStoreConfig {
            cache_dir,
            remote: "tasks-crypt:blobs".into(),
            quota_remote: "gdrive".into(),
            reserve_bytes: Some(reserve_bytes),
        }
    }

    fn stage_blob(cache_dir: &Path, bytes: &[u8]) -> VerifiedCacheObject {
        let cancel = AtomicBool::new(false);
        match stage_reader_with(cache_dir, bytes, 0, &cancel, create_private_staging_file).unwrap()
        {
            StagedInput::Blob(obj) => obj,
            StagedInput::Ordinary(_) => panic!("expected blob"),
        }
    }

    #[test]
    fn blob_remote_cancel_reaps_child_while_descendant_holds_stderr() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let child = Command::new("sh")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
            .env("HOME", dir.path())
            .current_dir(dir.path())
            .args([
                "-c",
                r#"
                (
                    : > started
                    for i in $(seq 250); do
                        [ ! -f release ] || break
                        sleep 0.02
                    done
                    : > finished
                ) &
                wait
            "#,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as libc::pid_t;
        let cancel = AtomicBool::new(false);
        let (send, recv) = mpsc::channel();
        let cancelled = std::thread::scope(|scope| {
            let cancel = &cancel;
            scope.spawn(move || send.send(wait_for_upload(child, cancel)).unwrap());
            let deadline = Instant::now() + Duration::from_secs(3);
            while !dir.path().join("started").is_file() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            cancel.store(true, Ordering::Relaxed);
            let result = recv.recv_timeout(Duration::from_secs(1));
            fs::write(dir.path().join("release"), b"").unwrap();
            result
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while !dir.path().join("finished").is_file() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(dir.path().join("finished").is_file());
        assert!(
            matches!(cancelled, Ok(Err(RemoteError::Cancelled))),
            "{cancelled:?}"
        );
        let mut status = 0;
        assert_eq!(
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    #[test]
    fn blob_remote_encrypted_size_exact_fit_short_multichunk_and_overflow() {
        assert_eq!(encrypted_size(0), Some(32));
        assert_eq!(encrypted_size(1), Some(49));
        assert_eq!(encrypted_size(65_536), Some(65_536 + 32 + 16));
        assert_eq!(encrypted_size(65_537), Some(65_537 + 32 + 32));
        assert_eq!(encrypted_size(131_072), Some(131_072 + 32 + 32));
        assert_eq!(encrypted_size(131_073), Some(131_073 + 32 + 48));
        assert_eq!(encrypted_size(u64::MAX), None);

        let enc = encrypted_size(65_537).unwrap();
        let reserve = 1000;
        // Exact fit admitted.
        assert_eq!(
            check_quota_admission(65_537, reserve, Some(enc + reserve), "").unwrap(),
            enc
        );
        // One byte short refused.
        let err = check_quota_admission(65_537, reserve, Some(enc + reserve - 1), "")
            .err()
            .unwrap();
        assert!(matches!(
            err,
            RemoteError::Capacity {
                free_bytes: Some(_),
                ..
            }
        ));
        // Overflow in reserve addition refused.
        let err = check_quota_admission(65_537, u64::MAX, Some(u64::MAX), "")
            .err()
            .unwrap();
        assert!(matches!(err, RemoteError::Capacity { .. }));
        // Unknown free bytes refused.
        let err = check_quota_admission(65_537, reserve, None, "missing")
            .err()
            .unwrap();
        assert!(matches!(
            err,
            RemoteError::Capacity {
                free_bytes: None,
                ..
            }
        ));
    }

    #[test]
    fn blob_remote_quiet_cat_stream_does_not_sleep_per_chunk() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let client = fake_rclone_client(&fake_dir);
        let payload = vec![0xabu8; 32 * 1024 * 1024];
        let expected_sha = format!("{:x}", Sha256::digest(&payload));
        let candidate = format!("{expected_sha}.quiet");
        fs::create_dir_all(fake_dir.join("objects")).unwrap();
        fs::write(fake_dir.join("objects").join(&candidate), &payload).unwrap();
        let cancel = AtomicBool::new(false);

        let started = std::time::Instant::now();
        let bytes = client
            .verify_candidate_stream(
                "tasks-crypt:blobs",
                &candidate,
                &expected_sha,
                Some(payload.len() as u64),
                &cancel,
            )
            .unwrap();
        let elapsed = started.elapsed();

        assert_eq!(bytes, payload.len() as u64);
        // 512 maximum-size chunks incur at least 2.56 seconds when every chunk sleeps.
        assert!(
            elapsed < std::time::Duration::from_secs(2),
            "quiet 32 MiB cat stream was throttled by per-chunk sleeps: {elapsed:?}"
        );
    }

    #[test]
    fn blob_remote_binding_mismatch_and_bad_quota_json_refuse_zero_transfers() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let cache_dir = tmp.path().join("cache");
        let client = fake_rclone_client(&fake_dir);
        let store = default_store(cache_dir.clone(), 1000);
        let cancel = AtomicBool::new(false);
        let mut obj = stage_blob(&cache_dir, b"hello-blob-payload");

        // Mismatched underlying remote.
        write_state(
            &fake_dir,
            serde_json::json!({
                "config": {
                    "tasks-crypt": { "type": "crypt", "remote": "otherdrive:blobs" }
                },
                "about_queue": [{ "free": 999999999 }]
            }),
        );
        let err = client
            .ensure_remote_verified("tasks-private", &store, &mut obj, &cancel)
            .err()
            .unwrap();
        assert!(matches!(err, RemoteError::BindingMismatch(_)), "{err:?}");
        assert!(
            read_calls(&fake_dir).iter().all(|c| c["argv"][0] != "rcat"),
            "zero transfer starts on binding mismatch"
        );

        // Absent free and free-as-string both refuse with zero rcat calls.
        for bad_about in [
            serde_json::json!({"total": 1000}),
            serde_json::json!({"free": "999999999"}),
            serde_json::json!({"free": -1}),
        ] {
            let _ = fs::remove_file(fake_dir.join("calls.jsonl"));
            write_state(
                &fake_dir,
                serde_json::json!({
                    "config": {
                        "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
                    },
                    "about_queue": [bad_about]
                }),
            );
            let err = client
                .ensure_remote_verified("tasks-private", &store, &mut obj, &cancel)
                .err()
                .unwrap();
            assert!(
                matches!(
                    err,
                    RemoteError::Capacity {
                        free_bytes: None,
                        ..
                    }
                ),
                "{err:?}"
            );
            assert!(
                read_calls(&fake_dir).iter().all(|c| c["argv"][0] != "rcat"),
                "zero transfer starts on bad quota"
            );
        }
    }

    #[test]
    fn blob_remote_upload_argv_verified_reuse_and_fresh_quota_on_second_item() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let cache_dir = tmp.path().join("cache");
        let client = fake_rclone_client(&fake_dir);
        let payload1 = vec![0xab; 70_000];
        let payload2 = vec![0xcd; 70_000];
        let enc1 = encrypted_size(payload1.len() as u64).unwrap();
        let reserve = 10_000;
        let store = default_store(cache_dir.clone(), reserve);
        let cancel = AtomicBool::new(false);

        let mut obj1 = stage_blob(&cache_dir, &payload1);
        let mut obj2 = stage_blob(&cache_dir, &payload2);

        // First quota response fits exact size + reserve; second is 1 byte short.
        write_state(
            &fake_dir,
            serde_json::json!({
                "config": {
                    "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
                },
                "about_queue": [
                    { "free": enc1 + reserve },
                    { "free": enc1 + reserve - 1 }
                ]
            }),
        );

        let out1 = client
            .ensure_remote_verified("tasks-private", &store, &mut obj1, &cancel)
            .unwrap();
        let candidate1 = match out1 {
            UploadOutcome::Uploaded {
                candidate,
                ambiguous_names,
            } => {
                assert!(ambiguous_names.is_empty());
                candidate
            }
            other => panic!("expected Uploaded, got {other:?}"),
        };
        let suffix = candidate1
            .strip_prefix(&format!("{}.", obj1.sha256))
            .expect("candidate starts with sha256.");
        assert!(
            crate::entries::is_valid_uuidv4(suffix),
            "expected RFC 4122 UUIDv4 suffix, got {suffix:?}"
        );

        // Inspect exact rcat argv and stdin bytes observed by child.
        let calls = read_calls(&fake_dir);
        let rcat_calls: Vec<_> = calls.iter().filter(|c| c["argv"][0] == "rcat").collect();
        assert_eq!(rcat_calls.len(), 1);
        let argv: Vec<&str> = rcat_calls[0]["argv"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(
            argv,
            vec![
                "rcat",
                &format!("tasks-crypt:blobs/{candidate1}"),
                "--size",
                "70000",
                "--retries",
                "1"
            ]
        );
        assert!(
            !argv.iter().any(|a| a.contains("low-level-retries")),
            "round 3 correction: omit --low-level-retries"
        );
        assert_eq!(rcat_calls[0]["stdin_bytes"], 70_000);
        assert_eq!(rcat_calls[0]["stdin_sha256"], obj1.sha256);

        // Verified reuse of obj1 makes ZERO about and ZERO rcat calls.
        let _ = fs::remove_file(fake_dir.join("calls.jsonl"));
        let out_reuse = client
            .ensure_remote_verified("tasks-private", &store, &mut obj1, &cancel)
            .unwrap();
        assert!(matches!(out_reuse, UploadOutcome::Reused { .. }));
        let reuse_calls = read_calls(&fake_dir);
        assert!(reuse_calls.iter().all(|c| c["argv"][0] != "about"));
        assert!(reuse_calls.iter().all(|c| c["argv"][0] != "rcat"));

        // Second item gets fresh quota reading (1 byte short) and refuses with zero rcat starts.
        let _ = fs::remove_file(fake_dir.join("calls.jsonl"));
        let err2 = client
            .ensure_remote_verified("tasks-private", &store, &mut obj2, &cancel)
            .err()
            .unwrap();
        assert!(
            matches!(
                err2,
                RemoteError::Capacity {
                    free_bytes: Some(_),
                    ..
                }
            ),
            "{err2:?}"
        );
        let item2_calls = read_calls(&fake_dir);
        assert_eq!(
            item2_calls
                .iter()
                .filter(|c| c["argv"][0] == "about")
                .count(),
            1
        );
        assert_eq!(
            item2_calls
                .iter()
                .filter(|c| c["argv"][0] == "rcat")
                .count(),
            0
        );
    }

    #[test]
    fn blob_remote_ambiguous_incomplete_bad_readback_auth_and_interleaved() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let cache_dir = tmp.path().join("cache");
        let client = fake_rclone_client(&fake_dir);
        let store = default_store(cache_dir.clone(), 1000);
        let cancel = AtomicBool::new(false);
        let payload = b"interleaved-and-fault-injected-payload";
        let mut obj = stage_blob(&cache_dir, payload);

        // Incomplete/truncated listing fails with Availability.
        write_state(
            &fake_dir,
            serde_json::json!({
                "list_override": { "raw": "[{\"Name\": \"truncated", "code": 0 }
            }),
        );
        let err = client
            .list_candidates(&store.remote, &obj.sha256)
            .err()
            .unwrap();
        assert!(matches!(err, RemoteError::Availability(_)), "{err:?}");

        // Bad read-back on upload fails with Integrity and never deletes remote object.
        write_state(
            &fake_dir,
            serde_json::json!({
                "config": {
                    "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
                },
                "about_queue": [{ "free": 99999999 }],
                "rcat_corrupt": true
            }),
        );
        let err = client
            .ensure_remote_verified("tasks-private", &store, &mut obj, &cancel)
            .err()
            .unwrap();
        assert!(matches!(err, RemoteError::Integrity(_)), "{err:?}");
        assert!(
            fs::read_dir(fake_dir.join("objects")).unwrap().count() == 1,
            "failed upload must never delete candidate"
        );

        // Ambiguous physical name + corrupt candidate cannot hide a distinct valid candidate.
        let ambig_name = format!("{}.ambig-uuid", obj.sha256);
        let good_name = format!("{}.good-uuid", obj.sha256);
        fs::write(fake_dir.join("objects").join(&ambig_name), payload).unwrap();
        fs::write(fake_dir.join("objects").join(&good_name), payload).unwrap();
        write_state(
            &fake_dir,
            serde_json::json!({
                "config": {
                    "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
                },
                "extra_list_entries": [
                    { "Path": ambig_name, "Name": ambig_name, "Size": payload.len(), "IsDir": false }
                ]
            }),
        );
        let listing = client.list_candidates(&store.remote, &obj.sha256).unwrap();
        assert_eq!(listing.ambiguous_names, vec![ambig_name.clone()]);
        assert!(listing.unique_candidates.contains(&good_name));
        let reused = client
            .ensure_remote_verified("tasks-private", &store, &mut obj, &cancel)
            .unwrap();
        match reused {
            UploadOutcome::Reused {
                candidate,
                ambiguous_names,
            } => {
                assert_eq!(candidate, good_name);
                assert_eq!(ambiguous_names, vec![ambig_name]);
            }
            other => panic!("expected Reused of good candidate, got {other:?}"),
        }

        // Auth failure produces RemoteError::Auth distinct from missing.
        write_state(
            &fake_dir,
            serde_json::json!({
                "list_override": { "code": 1, "stderr": "401 Unauthorized: invalid_grant" }
            }),
        );
        let err = client
            .list_candidates(&store.remote, &obj.sha256)
            .err()
            .unwrap();
        assert!(matches!(err, RemoteError::Auth(_)), "{err:?}");

        // Two distinct verified candidates coexist; cold fetch recovers exact bytes.
        let cache2 = tmp.path().join("cache2");
        let store2 = default_store(cache2, 1000);
        let good_name_2 = format!("{}.second-writer-uuid", obj.sha256);
        fs::write(fake_dir.join("objects").join(&good_name_2), payload).unwrap();
        write_state(&fake_dir, serde_json::json!({}));
        let mut fetched = client
            .fetch_verified_to_cache(&store2, &obj.sha256, Some(payload.len() as u64), &cancel)
            .unwrap();
        assert_eq!(fetched.sha256, obj.sha256);
        assert_eq!(fetched.bytes, payload.len() as u64);
        let mut got = Vec::new();
        fetched.file.read_to_end(&mut got).unwrap();
        assert_eq!(got, payload);
    }

    #[test]
    fn blob_remote_upload_uuid_failure_reports_local_error_before_upload() {
        let tmp = tempfile::tempdir().unwrap();
        let fake_dir = tmp.path().join("fake");
        let cache_dir = tmp.path().join("cache");
        let client = fake_rclone_client(&fake_dir);
        let payload = b"uuid-failure-payload";
        let store = default_store(cache_dir.clone(), 1000);
        let cancel = AtomicBool::new(false);
        let mut obj = stage_blob(&cache_dir, payload);

        write_state(
            &fake_dir,
            serde_json::json!({
                "config": {
                    "tasks-crypt": { "type": "crypt", "remote": "gdrive:prefix/blobs" }
                },
                "about_queue": [{ "free": 999_999 }]
            }),
        );

        let err = client
            .ensure_remote_verified_with_uuid("tasks-private", &store, &mut obj, &cancel, || {
                Err(Error::Io("getrandom unavailable".into()))
            })
            .err()
            .unwrap();
        assert!(
            matches!(err, RemoteError::Local(ref detail) if detail.contains("failed to generate upload UUID") && detail.contains("getrandom unavailable")),
            "expected RemoteError::Local for UUID generation failure, got {err:?}"
        );
        assert!(
            !matches!(err, RemoteError::Availability(_)),
            "local UUID generation failure must not be misclassified as RemoteError::Availability"
        );
        assert!(
            err.to_string()
                .starts_with("local error: failed to generate upload UUID:"),
            "unexpected display: {err}"
        );
        assert!(
            read_calls(&fake_dir).iter().all(|c| c["argv"][0] != "rcat"),
            "zero rcat calls may start after local UUID generation failure"
        );
    }
}
