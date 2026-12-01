use super::Ctx;
use crate::attachments::blob::{
    self,
    cache::{self, CHUNK_BYTES, CacheError, VerifiedCacheObject},
    remote::RcloneClient,
};
use crate::error::{Error, Result};
use crate::multipart::publication::Integrity;
use crate::multipart::{
    audit, content::sha256_hex, git_objects::Revision, publication, validate::Validation,
};
use crate::output::{ExportOut, Output, RawOut, RawStreamOut};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

pub enum ExportTarget {
    Path(PathBuf),
    Stdout,
    Verify,
}

pub fn run(
    ctx: Ctx,
    id: String,
    name: String,
    at: Option<String>,
    target: ExportTarget,
) -> Result<Output> {
    let id = super::parse_id(&ctx.registry, &ctx.shorthand, &id)?;
    let revision = at
        .as_deref()
        .map(|at| Revision::resolve(&ctx.project.records, at))
        .transpose()?;
    let task = match &revision {
        Some(revision) => revision
            .task_at(&ctx.project, &id)?
            .ok_or_else(|| Error::TaskNotFound(id.to_string()))?,
        None => {
            let _guard =
                crate::attachments::transaction::read_guard(&ctx.project, |owner| owner == &id)?;
            ctx.project.read_task(&id)?
        }
    };

    if let Some(decl) = blob::effective_declaration(&task, &name)? {
        return export_blob(ctx, &id, decl, revision, target);
    }

    let bytes = match &revision {
        Some(revision) => audit::rebuild(&ctx.project, &task, &name, Some(revision))?,
        None => {
            let _guard =
                crate::attachments::transaction::read_guard(&ctx.project, |owner| owner == &id)?;
            audit::rebuild(&ctx.project, &task, &name, None)?
        }
    };
    let validation: Option<Validation> = if matches!(target, ExportTarget::Verify) {
        Some(publication::validate(&ctx.project, &name, &bytes)?)
    } else {
        None
    };
    let path = match target {
        ExportTarget::Stdout => {
            return Ok(Output::Raw(RawOut {
                bytes,
                warnings: ctx.warnings,
            }));
        }
        ExportTarget::Path(path) => {
            if path.file_name().is_none() {
                return Err(Error::Validation("export output must name a file".into()));
            }
            write_atomic(&path, &bytes)?;
            Some(path.display().to_string())
        }
        ExportTarget::Verify => None,
    };
    Ok(Output::Export(ExportOut {
        id: id.to_string(),
        name,
        bytes: bytes.len() as u64,
        sha256: sha256_hex(&bytes),
        commit: revision.map(|revision| revision.commit().to_string()),
        integrity: Integrity {
            passed: true,
            problems: Vec::new(),
        },
        validation,
        path,
        warnings: ctx.warnings,
    }))
}

pub(crate) fn open_or_fetch_verified_blob(
    ctx: &Ctx,
    decl: &blob::BlobDeclaration,
    allow_fetch: bool,
) -> Result<VerifiedCacheObject> {
    let store = ctx.host.blob_store(&decl.store)?;
    store.validate_cache_outside(&ctx.project)?;
    let obj = match cache::open_verified_cached(&store.cache_dir, &decl.sha256) {
        Ok(obj) => obj,
        Err(CacheError::NotFound(_)) => {
            if !allow_fetch {
                return Err(Error::DocNotFound(format!(
                    "blob attachment {} (sha256 {}) is not cached locally and --no-fetch was requested",
                    decl.name, decl.sha256
                )));
            }
            let cancel = AtomicBool::new(false);
            RcloneClient::default()
                .fetch_verified_to_cache(store, &decl.sha256, Some(decl.bytes), &cancel)
                .map_err(Error::from)?
        }
        Err(other) => return Err(other.into()),
    };
    if obj.bytes != decl.bytes {
        return Err(Error::Io(format!(
            "verified blob {} byte count {} does not match ledger declaration {}",
            decl.name, obj.bytes, decl.bytes
        )));
    }
    Ok(obj)
}

fn export_blob(
    ctx: Ctx,
    id: &crate::model::TaskId,
    decl: blob::BlobDeclaration,
    revision: Option<Revision>,
    target: ExportTarget,
) -> Result<Output> {
    let mut obj = open_or_fetch_verified_blob(&ctx, &decl, true)?;
    match target {
        ExportTarget::Stdout => Ok(Output::RawStream(RawStreamOut {
            obj,
            warnings: ctx.warnings,
        })),
        ExportTarget::Path(path) => {
            if path.file_name().is_none() {
                return Err(Error::Validation("export output must name a file".into()));
            }
            write_atomic_stream(&path, &mut obj.file)?;
            Ok(Output::Export(ExportOut {
                id: id.to_string(),
                name: decl.name,
                bytes: obj.bytes,
                sha256: obj.sha256,
                commit: revision.map(|rev| rev.commit().to_string()),
                integrity: Integrity {
                    passed: true,
                    problems: Vec::new(),
                },
                validation: None,
                path: Some(path.display().to_string()),
                warnings: ctx.warnings,
            }))
        }
        ExportTarget::Verify => {
            let validation =
                publication::validate_file_optional(&ctx.project, &decl.name, &mut obj.file)?;
            Ok(Output::Export(ExportOut {
                id: id.to_string(),
                name: decl.name,
                bytes: obj.bytes,
                sha256: obj.sha256,
                commit: revision.map(|rev| rev.commit().to_string()),
                integrity: Integrity {
                    passed: true,
                    problems: Vec::new(),
                },
                validation,
                path: None,
                warnings: ctx.warnings,
            }))
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_file_name(format!(
        ".tasks-export-{}-{:016x}",
        std::process::id(),
        fastrand::u64(..)
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = result.and_then(|()| std::fs::rename(&temp, path)) {
        let _ = std::fs::remove_file(temp);
        return Err(error.into());
    }
    Ok(())
}

fn write_atomic_stream(path: &Path, src: &mut std::fs::File) -> Result<()> {
    src.seek(SeekFrom::Start(0))?;
    let temp = path.with_file_name(format!(
        ".tasks-export-{}-{:016x}",
        std::process::id(),
        fastrand::u64(..)
    ));
    let mut dest = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let mut buf = vec![0u8; CHUNK_BYTES];
    let result = (|| -> std::io::Result<()> {
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            dest.write_all(&buf[..n])?;
        }
        dest.sync_all()
    })();
    drop(dest);
    if let Err(error) = result.and_then(|()| std::fs::rename(&temp, path)) {
        let _ = std::fs::remove_file(temp);
        return Err(error.into());
    }
    Ok(())
}
