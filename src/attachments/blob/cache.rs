//! Local content-addressed blob cache: bounded-chunk staging, atomic no-overwrite install,
//! per-digest exclusion locks, and in-place verified cache retries.

#![allow(dead_code)]

use crate::attachments::blob::valid_sha256;
use crate::error::Error;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::CString;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub const CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug)]
pub enum CacheError {
    IncompleteInput(String),
    Cancelled,
    DiskFull(String),
    CorruptExisting {
        sha256: String,
        path: PathBuf,
        detail: String,
    },
    UnsafePath(String),
    NotFound(PathBuf),
    Busy(String),
    Io(std::io::Error),
}

impl std::fmt::Display for CacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IncompleteInput(d) => write!(f, "incomplete input before EOF: {d}"),
            Self::Cancelled => write!(f, "blob staging cancelled"),
            Self::DiskFull(d) => write!(f, "no space left on cache filesystem: {d}"),
            Self::CorruptExisting {
                sha256,
                path,
                detail,
            } => write!(
                f,
                "corrupt cached blob {sha256} at {}: {detail}",
                path.display()
            ),
            Self::UnsafePath(d) => write!(f, "unsafe blob cache path: {d}"),
            Self::NotFound(p) => write!(f, "cached blob not found: {}", p.display()),
            Self::Busy(d) => write!(f, "blob digest is currently in use: {d}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<CacheError> for Error {
    fn from(value: CacheError) -> Self {
        match value {
            CacheError::UnsafePath(d) => Error::AttachmentUnsafe(d),
            other => Error::Io(other.to_string()),
        }
    }
}

pub type CacheResult<T> = std::result::Result<T, CacheError>;

fn map_write_io(err: io::Error) -> CacheError {
    if err.kind() == io::ErrorKind::StorageFull || err.raw_os_error() == Some(libc::ENOSPC) {
        CacheError::DiskFull(err.to_string())
    } else {
        CacheError::Io(err)
    }
}

/// Per-digest exclusion guard backed by an advisory flock on `<cache_dir>/locks/<sha256>.lock`.
pub struct DigestGuard {
    _file: File,
    pub sha256: String,
}

/// Owned, verified local cache object holding an open file handle rewound to offset 0
/// and a shared per-digest guard preventing concurrent prune/repair/abandon.
pub struct VerifiedCacheObject {
    pub file: File,
    pub sha256: String,
    pub bytes: u64,
    pub path: PathBuf,
    _guard: DigestGuard,
}

pub enum StagedInput {
    Ordinary(Vec<u8>),
    Blob(VerifiedCacheObject),
}

/// An unlocked staged blob ready to be installed/opened in canonical digest lock order.
/// Dropping a `TempFile` variant automatically removes the private staging file unless consumed.
pub enum StagedBlobPending {
    TempFile {
        staging_path: Option<PathBuf>,
        sha256: String,
    },
    CacheRetry {
        input_path: PathBuf,
        sha256: String,
    },
}

impl StagedBlobPending {
    pub fn sha256(&self) -> &str {
        match self {
            Self::TempFile { sha256, .. } | Self::CacheRetry { sha256, .. } => sha256,
        }
    }
}

impl Drop for StagedBlobPending {
    fn drop(&mut self) {
        if let Self::TempFile { staging_path, .. } = self
            && let Some(path) = staging_path.take()
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub enum UnlockedStagedInput {
    Ordinary(Vec<u8>),
    Blob(StagedBlobPending),
}

/// Canonical deterministic lock acquisition order for a multi-blob batch (sorted, deduplicated).
pub fn batch_lock_order(digests: &[&str]) -> Vec<String> {
    digests
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(String::from)
        .collect()
}

pub fn object_path(cache_dir: &Path, sha256: &str) -> PathBuf {
    cache_dir.join("sha256").join(&sha256[..2]).join(sha256)
}

fn ensure_private_dir(path: &Path) -> CacheResult<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_dir() => Ok(()),
        Ok(meta) => Err(CacheError::UnsafePath(format!(
            "{} is not a real directory (symlink={})",
            path.display(),
            meta.file_type().is_symlink()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
                && !parent.exists()
            {
                fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(parent)
                    .map_err(map_write_io)?;
            }
            match fs::DirBuilder::new().mode(0o700).create(path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    let meta = fs::symlink_metadata(path).map_err(CacheError::Io)?;
                    if meta.file_type().is_dir() {
                        Ok(())
                    } else {
                        Err(CacheError::UnsafePath(format!(
                            "{} is not a real directory",
                            path.display()
                        )))
                    }
                }
                Err(e) => Err(map_write_io(e)),
            }
        }
        Err(e) => Err(CacheError::Io(e)),
    }
}

fn ensure_cache_root(cache_dir: &Path) -> CacheResult<()> {
    ensure_private_dir(cache_dir)
}

fn open_dir_nofollow(path: &Path) -> CacheResult<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| CacheError::UnsafePath("NUL byte in cache path".into()))?;
    let fd = unsafe {
        libc::open(
            c_path.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let err = io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::ENOENT) => CacheError::NotFound(path.to_path_buf()),
            Some(libc::ENOTDIR) | Some(libc::ELOOP) => {
                CacheError::UnsafePath(format!("{} is not a safe directory", path.display()))
            }
            _ => CacheError::Io(err),
        });
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn openat_dir_nofollow(parent: &OwnedFd, component: &str, full: &Path) -> CacheResult<OwnedFd> {
    let c_name = CString::new(component.as_bytes())
        .map_err(|_| CacheError::UnsafePath("NUL byte in path component".into()))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let err = io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::ENOENT) => CacheError::NotFound(full.to_path_buf()),
            Some(libc::ENOTDIR) | Some(libc::ELOOP) => {
                CacheError::UnsafePath(format!("{} is a symlink or non-directory", full.display()))
            }
            _ => CacheError::Io(err),
        });
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn openat_regular_nofollow(parent: &OwnedFd, component: &str, full: &Path) -> CacheResult<File> {
    let c_name = CString::new(component.as_bytes())
        .map_err(|_| CacheError::UnsafePath("NUL byte in path component".into()))?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            c_name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        let err = io::Error::last_os_error();
        return Err(match err.raw_os_error() {
            Some(libc::ENOENT) => CacheError::NotFound(full.to_path_buf()),
            Some(libc::ELOOP) => CacheError::UnsafePath(format!("{} is a symlink", full.display())),
            _ => CacheError::Io(err),
        });
    }
    let file = unsafe { File::from_raw_fd(fd) };
    let meta = file.metadata().map_err(CacheError::Io)?;
    if !meta.file_type().is_file() {
        return Err(CacheError::UnsafePath(format!(
            "{} is not a regular file",
            full.display()
        )));
    }
    Ok(file)
}

fn open_object_safe(cache_dir: &Path, sha256: &str) -> CacheResult<File> {
    if !valid_sha256(sha256) {
        return Err(CacheError::UnsafePath(format!(
            "invalid blob digest {sha256:?}"
        )));
    }
    let root_fd = open_dir_nofollow(cache_dir)?;
    let sha_dir = cache_dir.join("sha256");
    let sha_fd = openat_dir_nofollow(&root_fd, "sha256", &sha_dir)?;
    let shard = &sha256[..2];
    let shard_dir = sha_dir.join(shard);
    let shard_fd = openat_dir_nofollow(&sha_fd, shard, &shard_dir)?;
    let full = shard_dir.join(sha256);
    openat_regular_nofollow(&shard_fd, sha256, &full)
}

fn verify_open_handle(file: &mut File, expected_sha256: &str, path: &Path) -> CacheResult<u64> {
    file.seek(SeekFrom::Start(0)).map_err(CacheError::Io)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK_BYTES];
    let mut total: u64 = 0;
    loop {
        let n = file.read(&mut buf).map_err(CacheError::Io)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total = total
            .checked_add(n as u64)
            .ok_or_else(|| CacheError::Io(io::Error::other("blob byte count overflow")))?;
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != expected_sha256 {
        return Err(CacheError::CorruptExisting {
            sha256: expected_sha256.to_owned(),
            path: path.to_path_buf(),
            detail: format!("digest mismatch: expected {expected_sha256}, got {actual}"),
        });
    }
    file.seek(SeekFrom::Start(0)).map_err(CacheError::Io)?;
    Ok(total)
}

fn open_lock_file(cache_dir: &Path, sha256: &str) -> CacheResult<File> {
    if !valid_sha256(sha256) {
        return Err(CacheError::UnsafePath(format!(
            "invalid blob digest {sha256:?}"
        )));
    }
    ensure_cache_root(cache_dir)?;
    let locks_dir = cache_dir.join("locks");
    ensure_private_dir(&locks_dir)?;
    let lock_path = locks_dir.join(format!("{sha256}.lock"));
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .mode(0o600)
        .open(&lock_path)
        .map_err(map_write_io)
}

pub fn acquire_shared_guard(cache_dir: &Path, sha256: &str) -> CacheResult<DigestGuard> {
    let file = open_lock_file(cache_dir, sha256)?;
    file.lock_shared().map_err(CacheError::Io)?;
    Ok(DigestGuard {
        _file: file,
        sha256: sha256.to_owned(),
    })
}

pub fn acquire_exclusive_guard(cache_dir: &Path, sha256: &str) -> CacheResult<DigestGuard> {
    let file = open_lock_file(cache_dir, sha256)?;
    file.lock().map_err(CacheError::Io)?;
    Ok(DigestGuard {
        _file: file,
        sha256: sha256.to_owned(),
    })
}

pub fn try_acquire_exclusive_guard(cache_dir: &Path, sha256: &str) -> CacheResult<DigestGuard> {
    let file = open_lock_file(cache_dir, sha256)?;
    match file.try_lock() {
        Ok(()) => Ok(DigestGuard {
            _file: file,
            sha256: sha256.to_owned(),
        }),
        Err(TryLockError::WouldBlock) => Err(CacheError::Busy(sha256.to_owned())),
        Err(TryLockError::Error(e)) => Err(CacheError::Io(e)),
    }
}

pub fn create_private_staging_file(cache_dir: &Path) -> CacheResult<(File, PathBuf)> {
    ensure_cache_root(cache_dir)?;
    let staging = cache_dir.join("staging");
    ensure_private_dir(&staging)?;
    let pid = std::process::id();
    for _ in 0..32 {
        let nonce: u64 = fastrand::u64(..);
        let path = staging.join(format!(".tmp-{pid}-{nonce:016x}"));
        match OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((file, path)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(map_write_io(e)),
        }
    }
    Err(CacheError::Io(io::Error::other(
        "could not allocate unique staging filename",
    )))
}

pub fn open_verified_cached(cache_dir: &Path, sha256: &str) -> CacheResult<VerifiedCacheObject> {
    let guard = acquire_shared_guard(cache_dir, sha256)?;
    let path = object_path(cache_dir, sha256);
    let mut file = open_object_safe(cache_dir, sha256)?;
    let bytes = verify_open_handle(&mut file, sha256, &path)?;
    Ok(VerifiedCacheObject {
        file,
        sha256: sha256.to_owned(),
        bytes,
        path,
        _guard: guard,
    })
}

pub(crate) fn install_staged_file(
    cache_dir: &Path,
    staging_path: &Path,
    sha256: &str,
) -> CacheResult<VerifiedCacheObject> {
    install_staged_file_in_batch(cache_dir, staging_path, sha256, &BTreeSet::new())
}

fn install_staged_file_in_batch(
    cache_dir: &Path,
    staging_path: &Path,
    sha256: &str,
    held_digests: &BTreeSet<String>,
) -> CacheResult<VerifiedCacheObject> {
    if held_digests.contains(sha256) {
        // This process already holds a shared lock on `sha256` from an earlier item in the same
        // batch; acquiring an exclusive lock would self-deadlock. Open and verify under LOCK_SH.
        let _ = fs::remove_file(staging_path);
        return open_verified_cached(cache_dir, sha256);
    }
    let excl = acquire_exclusive_guard(cache_dir, sha256)?;
    let sha_dir = cache_dir.join("sha256");
    let shard_dir = sha_dir.join(&sha256[..2]);
    let dest = shard_dir.join(sha256);

    if let Err(e) = ensure_private_dir(&sha_dir).and_then(|()| ensure_private_dir(&shard_dir)) {
        let _ = fs::remove_file(staging_path);
        return Err(e);
    }

    let (file, bytes) = match open_object_safe(cache_dir, sha256) {
        Ok(mut existing) => {
            let _ = fs::remove_file(staging_path);
            let bytes = verify_open_handle(&mut existing, sha256, &dest)?;
            (existing, bytes)
        }
        Err(CacheError::NotFound(_)) => {
            let link_res = fs::hard_link(staging_path, &dest);
            let _ = fs::remove_file(staging_path);
            match link_res {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(map_write_io(e)),
            }
            if let Ok(dir_file) = File::open(&shard_dir) {
                let _ = dir_file.sync_all();
            }
            let mut installed = open_object_safe(cache_dir, sha256)?;
            let bytes = verify_open_handle(&mut installed, sha256, &dest)?;
            (installed, bytes)
        }
        Err(other) => {
            let _ = fs::remove_file(staging_path);
            return Err(other);
        }
    };
    // Downgrade LOCK_EX -> LOCK_SH in place on the same lock fd with zero unlock window.
    excl._file.lock_shared().map_err(CacheError::Io)?;
    Ok(VerifiedCacheObject {
        file,
        sha256: sha256.to_owned(),
        bytes,
        path: dest,
        _guard: excl,
    })
}

pub fn stage_reader_with<R, F>(
    cache_dir: &Path,
    reader: R,
    threshold: u64,
    cancel: &AtomicBool,
    create_staging: F,
) -> CacheResult<StagedInput>
where
    R: Read,
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    stage_reader_in_batch_with(
        cache_dir,
        reader,
        threshold,
        cancel,
        &BTreeSet::new(),
        create_staging,
    )
}

/// Stage a reader into an unlocked `UnlockedStagedInput` without acquiring any per-digest lock.
/// Callers staging a multi-blob batch call this for every item first, then pass the unique
/// pending blobs to `install_pending_blob` in canonical ascending digest order (`BTreeMap`).
pub fn stage_reader_unlocked<R, F>(
    cache_dir: &Path,
    mut reader: R,
    threshold: u64,
    cancel: &AtomicBool,
    mut create_staging: F,
) -> CacheResult<UnlockedStagedInput>
where
    R: Read,
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    let mut small_buf: Vec<u8> = Vec::new();
    let mut staging: Option<(File, PathBuf)> = None;
    let mut hasher = Sha256::new();
    let mut total: u64 = 0;
    let mut chunk = vec![0u8; CHUNK_BYTES];

    let cleanup = |staging: &mut Option<(File, PathBuf)>| {
        if let Some((file, path)) = staging.take() {
            drop(file);
            let _ = fs::remove_file(path);
        }
    };

    loop {
        if cancel.load(Ordering::Relaxed) {
            cleanup(&mut staging);
            return Err(CacheError::Cancelled);
        }
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                cleanup(&mut staging);
                return Err(CacheError::IncompleteInput(e.to_string()));
            }
        };
        if cancel.load(Ordering::Relaxed) {
            cleanup(&mut staging);
            return Err(CacheError::Cancelled);
        }
        let slice = &chunk[..n];
        hasher.update(slice);
        total = total.checked_add(n as u64).ok_or_else(|| {
            cleanup(&mut staging);
            CacheError::Io(io::Error::other("input byte count overflow"))
        })?;

        if let Some((ref mut file, _)) = staging {
            if let Err(e) = file.write_all(slice) {
                cleanup(&mut staging);
                return Err(map_write_io(e));
            }
        } else if total <= threshold {
            small_buf.extend_from_slice(slice);
        } else {
            let (mut file, path) = create_staging(cache_dir)?;
            if let Err(e) = file
                .write_all(&small_buf)
                .and_then(|()| file.write_all(slice))
            {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(map_write_io(e));
            }
            small_buf.clear();
            small_buf.shrink_to_fit();
            staging = Some((file, path));
        }
    }

    match staging {
        None => Ok(UnlockedStagedInput::Ordinary(small_buf)),
        Some((file, path)) => {
            if let Err(e) = file.sync_all() {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(map_write_io(e));
            }
            drop(file);
            let sha256 = format!("{:x}", hasher.finalize());
            Ok(UnlockedStagedInput::Blob(StagedBlobPending::TempFile {
                staging_path: Some(path),
                sha256,
            }))
        }
    }
}

/// Unconditionally stage a reader as a blob in the local cache, including 0-byte inputs.
pub fn stage_reader_as_blob_with<R, F>(
    cache_dir: &Path,
    mut reader: R,
    cancel: &AtomicBool,
    mut create_staging: F,
) -> CacheResult<VerifiedCacheObject>
where
    R: Read,
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    let (mut file, path) = create_staging(cache_dir)?;
    let mut hasher = Sha256::new();
    let mut chunk = vec![0u8; CHUNK_BYTES];

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(CacheError::Cancelled);
        }
        let n = match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) => {
                drop(file);
                let _ = fs::remove_file(&path);
                return Err(CacheError::IncompleteInput(e.to_string()));
            }
        };
        let slice = &chunk[..n];
        hasher.update(slice);
        if let Err(e) = file.write_all(slice) {
            drop(file);
            let _ = fs::remove_file(&path);
            return Err(map_write_io(e));
        }
    }
    if let Err(e) = file.sync_all() {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(map_write_io(e));
    }
    drop(file);
    let sha256 = format!("{:x}", hasher.finalize());
    install_staged_file(cache_dir, &path, &sha256)
}

/// Stage a filesystem path without acquiring any per-digest lock.
pub fn stage_path_unlocked<F>(
    cache_dir: &Path,
    input_path: &Path,
    threshold: u64,
    cancel: &AtomicBool,
    create_staging: F,
) -> CacheResult<UnlockedStagedInput>
where
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    if cancel.load(Ordering::Relaxed) {
        return Err(CacheError::Cancelled);
    }
    if let Some(sha256) = match_cache_retry_key(cache_dir, input_path) {
        return Ok(UnlockedStagedInput::Blob(StagedBlobPending::CacheRetry {
            input_path: input_path.to_path_buf(),
            sha256,
        }));
    }
    let file = File::open(input_path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            CacheError::NotFound(input_path.to_path_buf())
        } else {
            CacheError::Io(e)
        }
    })?;
    let meta = file.metadata().map_err(CacheError::Io)?;
    if !meta.file_type().is_file() {
        return Err(CacheError::UnsafePath(format!(
            "{} is not a regular file",
            input_path.display()
        )));
    }
    stage_reader_unlocked(cache_dir, file, threshold, cancel, create_staging)
}

/// Install or open a pending blob in canonical lock order. When a `TempFile` digest is already
/// present and verified in cache, opens it under `LOCK_SH` directly without contending for `LOCK_EX`.
pub fn install_pending_blob(
    cache_dir: &Path,
    mut pending: StagedBlobPending,
) -> CacheResult<VerifiedCacheObject> {
    match pending {
        StagedBlobPending::CacheRetry {
            ref input_path,
            ref sha256,
        } => {
            let guard = acquire_shared_guard(cache_dir, sha256)?;
            let expected_path = object_path(cache_dir, sha256);
            let mut file = open_object_safe(cache_dir, sha256)?;
            let handle_meta = file.metadata().map_err(CacheError::Io)?;
            let input_meta = fs::symlink_metadata(input_path).map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    CacheError::NotFound(input_path.to_path_buf())
                } else {
                    CacheError::Io(e)
                }
            })?;
            if !input_meta.file_type().is_file()
                || handle_meta.dev() != input_meta.dev()
                || handle_meta.ino() != input_meta.ino()
            {
                return Err(CacheError::UnsafePath(format!(
                    "cache retry path {} does not match canonical cache handle {}",
                    input_path.display(),
                    expected_path.display()
                )));
            }
            let bytes = verify_open_handle(&mut file, sha256, &expected_path)?;
            Ok(VerifiedCacheObject {
                file,
                sha256: sha256.clone(),
                bytes,
                path: expected_path,
                _guard: guard,
            })
        }
        StagedBlobPending::TempFile {
            ref mut staging_path,
            ref sha256,
        } => {
            let path = staging_path
                .take()
                .expect("StagedBlobPending::TempFile consumed once");
            match open_verified_cached(cache_dir, sha256) {
                Ok(verified) => {
                    let _ = fs::remove_file(&path);
                    Ok(verified)
                }
                Err(CacheError::NotFound(_)) => install_staged_file(cache_dir, &path, sha256),
                Err(other) => {
                    let _ = fs::remove_file(&path);
                    Err(other)
                }
            }
        }
    }
}

pub fn stage_reader_in_batch_with<R, F>(
    cache_dir: &Path,
    reader: R,
    threshold: u64,
    cancel: &AtomicBool,
    held_digests: &BTreeSet<String>,
    create_staging: F,
) -> CacheResult<StagedInput>
where
    R: Read,
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    match stage_reader_unlocked(cache_dir, reader, threshold, cancel, create_staging)? {
        UnlockedStagedInput::Ordinary(bytes) => Ok(StagedInput::Ordinary(bytes)),
        UnlockedStagedInput::Blob(mut pending) => match pending {
            StagedBlobPending::TempFile {
                ref mut staging_path,
                ref sha256,
            } => {
                let path = staging_path.take().expect("staging path present");
                let verified =
                    install_staged_file_in_batch(cache_dir, &path, sha256, held_digests)?;
                Ok(StagedInput::Blob(verified))
            }
            StagedBlobPending::CacheRetry { .. } => {
                unreachable!("stage_reader_unlocked never returns CacheRetry")
            }
        },
    }
}

/// If `input_path` lexically or canonically lies at `<cache_dir>/sha256/<shard>/<sha256>`,
/// returns `Some(sha256)`. External paths with identical directory shapes return `None`.
fn match_cache_retry_key(cache_dir: &Path, input_path: &Path) -> Option<String> {
    let mut roots = vec![cache_dir.to_path_buf()];
    if let Ok(canon) = fs::canonicalize(cache_dir)
        && canon != cache_dir
    {
        roots.push(canon);
    }
    for root in roots {
        if let Ok(rel) = input_path.strip_prefix(&root) {
            let comps: Vec<_> = rel.components().collect();
            if comps.len() == 3
                && let (Component::Normal(top), Component::Normal(shard), Component::Normal(key)) =
                    (comps[0], comps[1], comps[2])
                && top == "sha256"
                && let (Some(shard_str), Some(key_str)) = (shard.to_str(), key.to_str())
                && valid_sha256(key_str)
                && shard_str == &key_str[..2]
            {
                return Some(key_str.to_owned());
            }
        }
    }
    None
}

pub fn stage_path_with<F>(
    cache_dir: &Path,
    input_path: &Path,
    threshold: u64,
    cancel: &AtomicBool,
    create_staging: F,
) -> CacheResult<StagedInput>
where
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    stage_path_in_batch_with(
        cache_dir,
        input_path,
        threshold,
        cancel,
        &BTreeSet::new(),
        create_staging,
    )
}

pub fn stage_path_in_batch_with<F>(
    cache_dir: &Path,
    input_path: &Path,
    threshold: u64,
    cancel: &AtomicBool,
    held_digests: &BTreeSet<String>,
    create_staging: F,
) -> CacheResult<StagedInput>
where
    F: FnMut(&Path) -> CacheResult<(File, PathBuf)>,
{
    if cancel.load(Ordering::Relaxed) {
        return Err(CacheError::Cancelled);
    }
    if let Some(sha256) = match_cache_retry_key(cache_dir, input_path) {
        // Verify in place via symlink-safe component traversal from cache_dir.
        // Zero staging files created; handle is verified, rewound, and passed directly.
        let guard = acquire_shared_guard(cache_dir, &sha256)?;
        let expected_path = object_path(cache_dir, &sha256);
        let mut file = open_object_safe(cache_dir, &sha256)?;
        let handle_meta = file.metadata().map_err(CacheError::Io)?;
        let input_meta = fs::symlink_metadata(input_path).map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                CacheError::NotFound(input_path.to_path_buf())
            } else {
                CacheError::Io(e)
            }
        })?;
        if !input_meta.file_type().is_file()
            || handle_meta.dev() != input_meta.dev()
            || handle_meta.ino() != input_meta.ino()
        {
            return Err(CacheError::UnsafePath(format!(
                "cache retry path {} does not match canonical cache handle {}",
                input_path.display(),
                expected_path.display()
            )));
        }
        let bytes = verify_open_handle(&mut file, &sha256, &expected_path)?;
        return Ok(StagedInput::Blob(VerifiedCacheObject {
            file,
            sha256,
            bytes,
            path: expected_path,
            _guard: guard,
        }));
    }

    let file = File::open(input_path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            CacheError::NotFound(input_path.to_path_buf())
        } else {
            CacheError::Io(e)
        }
    })?;
    let meta = file.metadata().map_err(CacheError::Io)?;
    if !meta.file_type().is_file() {
        return Err(CacheError::UnsafePath(format!(
            "{} is not a regular file",
            input_path.display()
        )));
    }
    stage_reader_in_batch_with(
        cache_dir,
        file,
        threshold,
        cancel,
        held_digests,
        create_staging,
    )
}

pub fn remove_object_safe_locked(
    cache_dir: &Path,
    sha256: &str,
    _excl: &DigestGuard,
) -> CacheResult<bool> {
    let path = object_path(cache_dir, sha256);
    match open_object_safe(cache_dir, sha256) {
        Ok(file) => {
            drop(file);
            fs::remove_file(&path).map_err(CacheError::Io)?;
            Ok(true)
        }
        Err(CacheError::NotFound(_)) => Ok(false),
        Err(other) => Err(other),
    }
}

pub fn quarantine_object_safe(cache_dir: &Path, sha256: &str) -> CacheResult<Option<PathBuf>> {
    let _excl = try_acquire_exclusive_guard(cache_dir, sha256)?;
    let path = object_path(cache_dir, sha256);
    match open_object_safe(cache_dir, sha256) {
        Ok(file) => {
            drop(file);
            let quarantine_dir = cache_dir.join("quarantine");
            ensure_private_dir(&quarantine_dir)?;
            let suspect = quarantine_dir.join(format!(
                "{sha256}.suspect-{}-{:016x}",
                std::process::id(),
                fastrand::u64(..)
            ));
            fs::rename(&path, &suspect).map_err(CacheError::Io)?;
            Ok(Some(suspect))
        }
        Err(CacheError::NotFound(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

pub fn prune_local_cached(cache_dir: &Path, sha256: &str) -> CacheResult<bool> {
    let excl = try_acquire_exclusive_guard(cache_dir, sha256)?;
    remove_object_safe_locked(cache_dir, sha256, &excl)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{self, Read};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn sha256_hex(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    struct ShortReader<'a> {
        data: &'a [u8],
        pos: usize,
        step: usize,
        fail_at: Option<(usize, io::ErrorKind)>,
    }

    impl<'a> Read for ShortReader<'a> {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if let Some((at, kind)) = self.fail_at
                && self.pos >= at
            {
                return Err(io::Error::new(kind, "injected read interruption"));
            }
            if self.pos >= self.data.len() {
                return Ok(0);
            }
            let n = (self.data.len() - self.pos).min(self.step).min(buf.len());
            buf[..n].copy_from_slice(&self.data[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn blob_cache_threshold_inclusive_and_plus_one() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let cancel = AtomicBool::new(false);

        let exact = vec![0x41u8; 16];
        let res = stage_reader_with(&cache, &exact[..], 16, &cancel, create_private_staging_file)
            .unwrap();
        match res {
            StagedInput::Ordinary(bytes) => assert_eq!(bytes, exact),
            StagedInput::Blob(_) => panic!("threshold bytes must stay ordinary"),
        }

        let over = vec![0x42u8; 17];
        let want_sha = sha256_hex(&over);
        let res =
            stage_reader_with(&cache, &over[..], 16, &cancel, create_private_staging_file).unwrap();
        match res {
            StagedInput::Blob(mut obj) => {
                assert_eq!(obj.sha256, want_sha);
                assert_eq!(obj.bytes, 17);
                assert_eq!(obj.path, object_path(&cache, &want_sha));
                let mode = std::fs::metadata(&obj.path).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o600);
                let mut got = Vec::new();
                obj.file.read_to_end(&mut got).unwrap();
                assert_eq!(got, over);
            }
            StagedInput::Ordinary(_) => panic!("threshold+1 must stage as blob"),
        }
    }

    #[test]
    fn blob_cache_short_reads_interrupted_stdin_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let cancel = AtomicBool::new(false);
        let data: Vec<u8> = (0..1024).map(|i| (i % 251) as u8).collect();
        let want_sha = sha256_hex(&data);

        // Short reads succeed cleanly.
        let reader = ShortReader {
            data: &data,
            pos: 0,
            step: 7,
            fail_at: None,
        };
        let staged =
            stage_reader_with(&cache, reader, 16, &cancel, create_private_staging_file).unwrap();
        match staged {
            StagedInput::Blob(obj) => {
                assert_eq!(obj.sha256, want_sha);
                assert_eq!(obj.bytes, 1024);
            }
            StagedInput::Ordinary(_) => panic!("expected blob"),
        }

        // Interrupted stdin fails with IncompleteInput and leaves no cache hit or temp file.
        let other: Vec<u8> = vec![0x99; 512];
        let other_sha = sha256_hex(&other);
        let bad_reader = ShortReader {
            data: &other,
            pos: 0,
            step: 13,
            fail_at: Some((100, io::ErrorKind::UnexpectedEof)),
        };
        let err = stage_reader_with(&cache, bad_reader, 16, &cancel, create_private_staging_file)
            .err()
            .unwrap();
        assert!(matches!(err, CacheError::IncompleteInput(_)), "{err:?}");
        assert!(!object_path(&cache, &other_sha).exists());

        // Cancellation fails with Cancelled and leaves no partial file.
        cancel.store(true, Ordering::Relaxed);
        let err = stage_reader_with(&cache, &other[..], 16, &cancel, create_private_staging_file)
            .err()
            .unwrap();
        assert!(matches!(err, CacheError::Cancelled), "{err:?}");
    }

    #[test]
    fn blob_cache_corrupt_existing_symlink_shard_and_duplicate_sources() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let cancel = AtomicBool::new(false);
        let payload = vec![0x55u8; 64];
        let sha = sha256_hex(&payload);

        // Duplicate source reuses verified existing key without error.
        let first = stage_reader_with(
            &cache,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .unwrap();
        let first_ino = match first {
            StagedInput::Blob(obj) => obj.file.metadata().unwrap().ino(),
            _ => panic!("expected blob"),
        };
        let second = stage_reader_with(
            &cache,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .unwrap();
        let second_ino = match second {
            StagedInput::Blob(obj) => obj.file.metadata().unwrap().ino(),
            _ => panic!("expected blob"),
        };
        assert_eq!(first_ino, second_ino);

        // Corrupt existing key is rejected explicitly and preserved (no overwrite).
        let obj_path = object_path(&cache, &sha);
        std::fs::write(&obj_path, vec![0x00u8; 64]).unwrap();
        let err = stage_reader_with(
            &cache,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .err()
        .unwrap();
        assert!(matches!(err, CacheError::CorruptExisting { .. }), "{err:?}");
        assert_eq!(std::fs::read(&obj_path).unwrap(), vec![0x00u8; 64]);

        // Symlink in shard is rejected as UnsafePath.
        let cache2 = dir.path().join("cache2");
        let target = dir.path().join("evil-dir");
        std::fs::create_dir_all(&target).unwrap();
        let sha_dir = cache2.join("sha256");
        std::fs::create_dir_all(&sha_dir).unwrap();
        std::os::unix::fs::symlink(&target, sha_dir.join(&sha[..2])).unwrap();
        let err = stage_reader_with(
            &cache2,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .err()
        .unwrap();
        assert!(matches!(err, CacheError::UnsafePath(_)), "{err:?}");
    }

    #[test]
    fn blob_cache_retry_in_place_without_staging_and_external_impostor() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let cancel = AtomicBool::new(false);
        let payload = vec![0x7au8; 128];
        let sha = sha256_hex(&payload);

        // Prepopulate cache.
        let initial = stage_reader_with(
            &cache,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .unwrap();
        let (cached_path, cached_ino) = match initial {
            StagedInput::Blob(obj) => (obj.path.clone(), obj.file.metadata().unwrap().ino()),
            _ => panic!("expected blob"),
        };

        // Retry from reported cache path with a staging creator that always fails ENOSPC.
        let staging_calls = AtomicUsize::new(0);
        let enospc = |_cache: &Path| -> CacheResult<(File, PathBuf)> {
            staging_calls.fetch_add(1, Ordering::SeqCst);
            Err(CacheError::DiskFull("injected ENOSPC".into()))
        };
        let retried = stage_path_with(&cache, &cached_path, 16, &cancel, enospc).unwrap();
        assert_eq!(staging_calls.load(Ordering::SeqCst), 0);
        match retried {
            StagedInput::Blob(mut obj) => {
                assert_eq!(obj.sha256, sha);
                assert_eq!(obj.bytes, 128);
                assert_eq!(obj.file.metadata().unwrap().ino(), cached_ino);
                let mut got = Vec::new();
                obj.file.read_to_end(&mut got).unwrap();
                assert_eq!(got, payload);
            }
            StagedInput::Ordinary(_) => panic!("expected blob"),
        }

        // External digest-shaped impostor path outside this store MUST go through normal staging
        // (so ENOSPC triggers!).
        let impostor = dir
            .path()
            .join("other-store/sha256")
            .join(&sha[..2])
            .join(&sha);
        std::fs::create_dir_all(impostor.parent().unwrap()).unwrap();
        std::fs::write(&impostor, &payload).unwrap();
        let err = stage_path_with(&cache, &impostor, 16, &cancel, enospc)
            .err()
            .unwrap();
        assert!(matches!(err, CacheError::DiskFull(_)), "{err:?}");
        assert_eq!(staging_calls.load(Ordering::SeqCst), 1);

        // Corrupt retry under that same ENOSPC limit fails integrity without calling staging.
        std::fs::write(&cached_path, vec![0x11u8; 128]).unwrap();
        let err = stage_path_with(&cache, &cached_path, 16, &cancel, enospc)
            .err()
            .unwrap();
        assert!(matches!(err, CacheError::CorruptExisting { .. }), "{err:?}");
        assert_eq!(staging_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn blob_cache_prune_races_open_verified_handle_and_lock_order() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");
        let cancel = AtomicBool::new(false);
        let payload = vec![0x33u8; 64];
        let sha = sha256_hex(&payload);

        let staged = stage_reader_with(
            &cache,
            &payload[..],
            16,
            &cancel,
            create_private_staging_file,
        )
        .unwrap();
        let obj = match staged {
            StagedInput::Blob(obj) => obj,
            _ => panic!("expected blob"),
        };

        // While VerifiedCacheObject is open, prune fails with Busy and object stays intact.
        let err = prune_local_cached(&cache, &sha).err().unwrap();
        assert!(matches!(err, CacheError::Busy(_)), "{err:?}");
        assert!(obj.path.exists());

        // Dropping the verified handle releases the guard so prune succeeds.
        drop(obj);
        assert!(prune_local_cached(&cache, &sha).unwrap());
        assert!(!object_path(&cache, &sha).exists());

        // Deterministic deduplicated lock ordering for multi-blob batches.
        let b = "b".repeat(64);
        let a = "a".repeat(64);
        assert_eq!(batch_lock_order(&[&b, &a, &b]), vec![a.clone(), b.clone()]);
    }
}
