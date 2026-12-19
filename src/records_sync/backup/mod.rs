//! Durable capture, quota admission, retention and cold restore for encrypted records backups.

mod bundle;
mod remote;

use self::remote::{Inventory, Remote, digest};
use crate::attachments::blob::remote::encrypted_size;
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339};

const MAIN: &str = "refs/heads/main";
const MAX_MANIFEST: u64 = 128 * 1024;
const RETAIN: usize = 7;
type Refs = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    remote: String,
    quota_remote: String,
    rclone_config: PathBuf,
    capacity_bytes: u64,
    host: Option<String>,
    reserve_bytes: Option<u64>,
    source: Option<PathBuf>,
    seed_repo: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    /// Let backups move captures beyond the `RETAIN` newest to Drive trash.
    #[serde(default)]
    rolling_retention: bool,
    #[serde(default)]
    refs: Refs,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    version: u8,
    capture: String,
    captured_at: String,
    object: String,
    bytes: u64,
    sha256: String,
    refs: Refs,
}

#[derive(Serialize)]
pub(crate) struct BackupReceipt {
    version: u8,
    pub(crate) status: &'static str,
    pub(crate) capture: String,
    pub(crate) captured_at: String,
    pub(crate) verified_at: String,
    bytes: u64,
    sha256: String,
    refs: Refs,
    uploaded_objects: u8,
    verified_objects: u8,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pruned: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    destination: Option<PathBuf>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Custody {
    remote: String,
    quota_remote: String,
    verified: BTreeMap<String, String>,
    trashed: BTreeMap<String, u64>,
    deleting: Option<String>,
}

fn invalid(detail: impl std::fmt::Display) -> Error {
    Error::Validation(format!("records backup: {detail}"))
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn require_id(value: &str) -> Result<()> {
    if !hex(value, 32) {
        return Err(invalid("invalid capture identifier"));
    }
    Ok(())
}

fn require_ref(name: &str, oid: &str) -> Result<()> {
    if !(name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
        || name
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name
            .bytes()
            .any(|b| b <= b' ' || b == 127 || b"~^:?*[\\".contains(&b))
        || !(hex(oid, 40) || hex(oid, 64))
    {
        return Err(invalid("invalid durable ref name or object ID"));
    }
    Ok(())
}

fn encrypted(bytes: u64) -> Result<u64> {
    encrypted_size(bytes).ok_or_else(|| invalid("encrypted size overflow"))
}

fn sum(sizes: impl IntoIterator<Item = u64>) -> Result<u64> {
    sizes.into_iter().try_fold(0u64, |total, n| {
        total
            .checked_add(n)
            .ok_or_else(|| invalid("backup usage overflow"))
    })
}

fn manifest_name(id: &str) -> String {
    format!("{id}.json")
}

fn bundle_name(id: &str) -> String {
    format!("{id}.bundle")
}

fn private_dir(path: &Path) -> Result<()> {
    DirBuilder::new().mode(0o700).create(path)?;
    Ok(())
}

struct Workspace(PathBuf);

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Workspace {
    fn new(parent: &Path) -> Result<Self> {
        for _ in 0..16 {
            let path = parent.join(format!(".records-backup-{:016x}", fastrand::u64(..)));
            match private_dir(&path) {
                Err(Error::Io(_)) if path.exists() => continue,
                result => result?,
            }
            return Ok(Self(path));
        }
        Err(invalid("could not create a private restore workspace"))
    }
}

fn durable_json(path: &Path, content: &impl Serialize) -> Result<()> {
    let bytes =
        serde_json::to_vec(content).map_err(|_| invalid("failed to serialize backup state"))?;
    let parent = path
        .parent()
        .ok_or_else(|| invalid("backup state has no parent"))?;
    let scratch = Workspace::new(parent)?;
    let temporary = scratch.0.join("state");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

fn canonical_directory(path: Option<&Path>, label: &str) -> Result<PathBuf> {
    let input = path
        .filter(|path| path.is_absolute())
        .ok_or_else(|| invalid(format!("{label} must be an absolute path")))?;
    let dir = input.canonicalize()?;
    if !dir.is_dir() {
        return Err(invalid(format!("{label} must be a directory")));
    }
    Ok(dir)
}

impl Config {
    fn load(path: &Path) -> Result<Self> {
        let config: Self = toml::from_str(&fs::read_to_string(path)?)
            .map_err(|_| Error::Config("records backup: invalid configuration".into()))?;
        let name = |value: &str| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        };
        if config.capacity_bytes == 0
            || !config.rclone_config.is_absolute()
            || !name(&config.quota_remote)
            || !config.remote.split_once(':').is_some_and(|(remote, path)| {
                name(remote)
                    && path.split('/').all(name)
                    && path.rsplit('/').next() == Some("records-backup")
            })
        {
            return Err(Error::Config("records backup: configure a dedicated crypt records-backup directory, matching quota remote, absolute rclone_config path and positive capacity_bytes".into()));
        }
        Ok(config)
    }

    fn remote(&self, reserve: u64) -> Result<Remote<'_>> {
        Remote::open(
            &self.remote,
            &self.quota_remote,
            reserve,
            &self.rclone_config,
        )
    }
}

impl Manifest {
    fn validate(&self, id: &str, capacity: u64) -> Result<()> {
        require_id(id)?;
        let time = self.time()?;
        if self.version != 1
            || self.capture != id
            || self.object != bundle_name(id)
            || self.bytes == 0
            || encrypted(self.bytes)? > capacity
            || !hex(&self.sha256, 64)
            || time.offset() != UtcOffset::UTC
            || !self.refs.contains_key(MAIN)
        {
            return Err(invalid(format!("invalid manifest for capture {id}")));
        }
        let len = self.refs[MAIN].len();
        for (name, oid) in &self.refs {
            require_ref(name, oid)?;
            if oid.len() != len {
                return Err(invalid("bundle refs mix Git object formats"));
            }
        }
        Ok(())
    }

    fn time(&self) -> Result<OffsetDateTime> {
        OffsetDateTime::parse(&self.captured_at, &Rfc3339)
            .map_err(|_| invalid("invalid capture timestamp"))
    }

    fn read(path: &Path, id: &str, capacity: u64) -> Result<Self> {
        if fs::metadata(path)?.len() > MAX_MANIFEST {
            return Err(invalid("backup manifest exceeds its size limit"));
        }
        let manifest: Self = serde_json::from_slice(&fs::read(path)?)
            .map_err(|_| invalid(format!("malformed manifest for capture {id}")))?;
        manifest.validate(id, capacity)?;
        Ok(manifest)
    }

    fn from_remote(
        remote: &Remote<'_>,
        entries: &Inventory,
        id: &str,
        file: &Path,
        capacity: u64,
    ) -> Result<Self> {
        let manifest = manifest_name(id);
        let bytes = entries
            .get(&manifest)
            .ok_or_else(|| invalid(format!("missing manifest for {id}")))?;
        remote.receive(&manifest, *bytes, file)?;
        let result = Self::read(file, id, capacity)?;
        if entries.get(&result.object) != Some(&result.bytes) {
            return Err(invalid(format!("missing or wrong-sized payload for {id}")));
        }
        Ok(result)
    }

    fn verify_payload(&self, remote: &Remote<'_>, file: &Path) -> Result<()> {
        let (_, hash) = remote.receive(&self.object, self.bytes, file)?;
        if hash != self.sha256 {
            return Err(invalid(format!(
                "payload digest mismatch for {}",
                self.capture
            )));
        }
        Ok(())
    }

    fn receipt(
        self,
        status: &'static str,
        uploaded_objects: u8,
        pruned: Vec<String>,
        destination: Option<PathBuf>,
    ) -> BackupReceipt {
        BackupReceipt {
            version: self.version,
            status,
            capture: self.capture,
            captured_at: self.captured_at,
            verified_at: crate::time::now(),
            bytes: self.bytes,
            sha256: self.sha256,
            refs: self.refs,
            uploaded_objects,
            verified_objects: 2,
            pruned,
            destination,
        }
    }
}

impl Custody {
    fn load(path: &Path, config: &Config, entries: &Inventory) -> Result<Self> {
        let ledger: Self = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|_| invalid("invalid local backup custody record"))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound && entries.is_empty() => {
                let ledger = Self {
                    remote: config.remote.clone(),
                    quota_remote: config.quota_remote.clone(),
                    verified: BTreeMap::new(),
                    trashed: BTreeMap::new(),
                    deleting: None,
                };
                durable_json(path, &ledger)?;
                ledger
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(invalid(
                    "the nonempty backup namespace has no local custody record",
                ));
            }
            Err(error) => return Err(error.into()),
        };
        if ledger.remote != config.remote || ledger.quota_remote != config.quota_remote {
            return Err(invalid("backup custody record belongs to another remote"));
        }
        if let Some(id) = &ledger.deleting {
            return Err(invalid(format!(
                "retention stopped during deletion of {id}; reconcile it before writing"
            )));
        }
        Ok(ledger)
    }

    fn audit(&self, entries: &Inventory, pending: Option<&Manifest>) -> Result<()> {
        for (name, size) in entries {
            let id = &name[..32];
            if !self.verified.contains_key(id) && pending.is_none_or(|p| p.capture != id) {
                return Err(invalid(format!(
                    "unresolved remote backup object {name} ({size} bytes)"
                )));
            }
        }
        for id in self.verified.keys() {
            if !entries.contains_key(&manifest_name(id)) || !entries.contains_key(&bundle_name(id))
            {
                return Err(invalid(format!(
                    "a verified backup pair is missing an object: {id}"
                )));
            }
        }
        Ok(())
    }

    /// Drop the charge for each trashed capture once Drive's trash holds neither object.
    /// A trash listing that names a live object may have ignored its filter, so it drops none.
    fn release_trashed(
        &mut self,
        path: &Path,
        entries: &Inventory,
        remote: &Remote<'_>,
    ) -> Result<()> {
        if self.trashed.is_empty() {
            return Ok(());
        }
        let trash = remote.list_trash()?;
        if let Some(name) = entries.keys().find(|name| trash.contains(*name)) {
            eprintln!(
                "tasks: records backup: Drive's trash listing also names live object {name}; keeping every trash charge for this run"
            );
            return Ok(());
        }
        let held = self.trashed.len();
        self.trashed.retain(|id, _| {
            [manifest_name(id), bundle_name(id)]
                .iter()
                .any(|name| trash.contains(name))
        });
        if self.trashed.len() != held {
            durable_json(path, self)?;
        }
        Ok(())
    }

    /// Move captures beyond the `RETAIN` newest to Drive trash, oldest first.
    /// The caller has just read back and verified the payload of the newest one.
    fn roll(
        &mut self,
        path: &Path,
        captures: &[(OffsetDateTime, String)],
        entries: &Inventory,
        remote: &Remote<'_>,
    ) -> Result<Vec<String>> {
        let mut pruned = Vec::new();
        for (_, id) in &captures[..captures.len().saturating_sub(RETAIN)] {
            self.trash(path, id, entries, remote)?;
            pruned.push(id.clone());
        }
        Ok(pruned)
    }

    fn trash(
        &mut self,
        path: &Path,
        id: &str,
        entries: &Inventory,
        remote: &Remote<'_>,
    ) -> Result<()> {
        let names = [manifest_name(id), bundle_name(id)];
        let charged = sum(names
            .iter()
            .map(|name| encrypted(entries[name]))
            .collect::<Result<Vec<_>>>()?)?;
        self.deleting = Some(id.to_owned());
        self.trashed.insert(id.to_owned(), charged);
        durable_json(path, self)?;
        for name in &names {
            remote.delete(name)?;
        }
        let remaining = remote.list()?;
        if names.iter().any(|name| remaining.contains_key(name)) {
            return Err(invalid(format!(
                "retention could not confirm removal of {id}"
            )));
        }
        self.verified.remove(id);
        self.deleting = None;
        self.audit(&remaining, None)?;
        durable_json(path, self)
    }
}

fn pending_manifest(pending: &Path, capacity: u64) -> Result<Option<Manifest>> {
    match fs::symlink_metadata(pending) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
        Ok(entry) if entry.is_dir() => {}
        Ok(_) => return Err(invalid("invalid local pending directory")),
    }
    let file = pending.join("manifest.json");
    if fs::metadata(&file)?.len() > MAX_MANIFEST {
        return Err(invalid("pending manifest exceeds its size limit"));
    }
    let pending_manifest: Manifest = serde_json::from_slice(&fs::read(file)?)
        .map_err(|_| invalid("invalid pending backup manifest"))?;
    pending_manifest.validate(&pending_manifest.capture, capacity)?;
    let (bytes, sha256) = digest(&pending.join("bundle"))?;
    if (bytes, sha256) != (pending_manifest.bytes, pending_manifest.sha256.clone()) {
        return Err(invalid("pending bundle and manifest do not match"));
    }
    Ok(Some(pending_manifest))
}

fn build_pending(
    work: &Path,
    pending: &Path,
    source: &Path,
    seed: &Path,
    refs: Refs,
    instant: OffsetDateTime,
    limit: u64,
) -> Result<Manifest> {
    let stage = work.join("candidate");
    private_dir(&stage)?;
    bundle::create(&stage, source, seed, &refs, limit)?;
    let (bytes, sha256) = digest(&stage.join("bundle"))?;
    let id = format!(
        "{:016x}{:016x}",
        instant.unix_timestamp(),
        fastrand::u64(..)
    );
    let manifest = Manifest {
        version: 1,
        captured_at: instant
            .format(&Rfc3339)
            .map_err(|_| invalid("cannot format capture time"))?,
        object: bundle_name(&id),
        capture: id,
        bytes,
        sha256,
        refs,
    };
    durable_json(&stage.join("manifest.json"), &manifest)?;
    if fs::metadata(stage.join("manifest.json"))?.len() > MAX_MANIFEST {
        return Err(invalid("pending manifest exceeds its size limit"));
    }
    bundle::install(&stage, pending)?;
    Ok(manifest)
}

fn verified_captures(
    custody: &Custody,
    remote: &Remote<'_>,
    entries: &Inventory,
    file: &Path,
    limit: u64,
) -> Result<Vec<(OffsetDateTime, String)>> {
    let mut captures = Vec::new();
    for id in custody.verified.keys() {
        let manifest = Manifest::from_remote(remote, entries, id, file, limit)?;
        let (_, read_back) = digest(file)?;
        if custody.verified[id] != read_back {
            return Err(invalid(format!("verified manifest changed for {id}")));
        }
        captures.push((manifest.time()?, id.clone()));
    }
    captures.sort();
    Ok(captures)
}

fn transfer(
    remote: &Remote<'_>,
    custody: &Custody,
    mut entries: Inventory,
    manifest: &Manifest,
    pending: &Path,
    file: &Path,
    limit: u64,
) -> Result<(Inventory, u8)> {
    let name = manifest_name(&manifest.capture);
    let local_manifest = pending.join("manifest.json");
    let local_bundle = pending.join("bundle");
    let (manifest_bytes, manifest_digest) = digest(&local_manifest)?;
    let mut uploaded = 0;

    let expected = [(&manifest.object, manifest.bytes), (&name, manifest_bytes)];
    let mut remaining = 0;
    for (key, bytes) in expected {
        match entries.get(key) {
            None => remaining = sum([remaining, encrypted(bytes)?])?,
            Some(size) if *size == bytes => {}
            Some(_) => return Err(invalid(format!("unexpected size for pending object {key}"))),
        }
    }
    if entries.contains_key(&name) && !entries.contains_key(&manifest.object) {
        return Err(invalid(format!(
            "manifest exists without its payload for {}",
            manifest.capture
        )));
    }
    let occupied = sum(entries
        .values()
        .copied()
        .map(encrypted)
        .collect::<Result<Vec<_>>>()?)?;
    let trash = sum(custody.trashed.values().copied())?;
    if remaining != 0 && sum([occupied, trash, remaining])? > limit {
        return Err(invalid(format!(
            "namespace capacity ceiling of {limit} encrypted bytes includes {trash} bytes still charged to trash"
        )));
    }
    if !entries.contains_key(&manifest.object) {
        remote.upload(&local_bundle, &manifest.object, encrypted(manifest_bytes)?)?;
        uploaded += 1;
        entries = remote.list()?;
        custody.audit(&entries, Some(manifest))?;
        if entries.get(&manifest.object) != Some(&manifest.bytes) || entries.contains_key(&name) {
            return Err(invalid(format!(
                "unexpected namespace change while uploading {}",
                manifest.object
            )));
        }
    }
    manifest.verify_payload(remote, file)?;
    if !entries.contains_key(&name) {
        remote.upload(&local_manifest, &name, 0)?;
        uploaded += 1;
        entries = remote.list()?;
        custody.audit(&entries, Some(manifest))?;
    }
    if entries.get(&manifest.object) != Some(&manifest.bytes)
        || entries.get(&name) != Some(&manifest_bytes)
        || remote.receive(&name, manifest_bytes, file)?.1 != manifest_digest
    {
        return Err(invalid(format!(
            "could not verify completed capture {}",
            manifest.capture
        )));
    }
    Ok((entries, uploaded))
}

pub(crate) fn backup(path: &Path) -> Result<BackupReceipt> {
    let config = Config::load(path)?;
    let host = fs::read_to_string("/proc/sys/kernel/hostname")?;
    if config.host.as_deref() != Some(host.trim()) {
        return Err(Error::Config(
            "records backup: configured publisher host does not match this host".into(),
        ));
    }
    let reserve = config
        .reserve_bytes
        .filter(|bytes| *bytes != 0)
        .ok_or_else(|| invalid("backup requires a positive reserve_bytes"))?;
    if let Some(source) = &config.source {
        super::route::check_path(source)?;
    }
    let source = canonical_directory(config.source.as_deref(), "source")?;
    let seed = if let Some(seed) = &config.seed_repo {
        super::route::check_path(seed)?;
        canonical_directory(Some(seed), "seed_repo")?
    } else {
        source.clone()
    };
    let state = canonical_directory(config.state_dir.as_deref(), "state_dir")?;
    let metadata = fs::metadata(&state)?;
    if metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o077 != 0
        || [&source, &seed]
            .iter()
            .any(|root| state.starts_with(root) || root.starts_with(&state))
    {
        return Err(invalid(
            "state_dir must be a private owned directory separate from the source and seed",
        ));
    }

    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(state.join("backup.lock"))?;
    lock.try_lock()
        .map_err(|error| invalid(format!("cannot acquire backup writer lock: {error}")))?;

    let scratch = state.join("backup-work");
    match fs::remove_dir_all(&scratch) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    private_dir(&scratch)?;
    let work = Workspace(scratch);
    let verification = work.0.join("readback");
    let pending = state.join("pending");
    let ledger = state.join("custody.json");

    let remote = config.remote(reserve)?;
    let entries = remote.list()?;
    let mut custody = Custody::load(&ledger, &config, &entries)?;
    let pending_capture = pending_manifest(&pending, config.capacity_bytes)?;
    custody.audit(&entries, pending_capture.as_ref())?;
    custody.release_trashed(&ledger, &entries, &remote)?;
    let mut captures = verified_captures(
        &custody,
        &remote,
        &entries,
        &verification,
        config.capacity_bytes,
    )?;

    let refs = bundle::pin(&source, &seed, &config.refs)?;
    // Retention keeps the newest by capture time, so this run's capture must be the newest.
    let instant = match &pending_capture {
        Some(pending) => pending.time()?,
        None => OffsetDateTime::now_utc(),
    };
    if let Some((time, id)) = captures.last()
        && *time > instant
    {
        return Err(invalid(format!(
            "verified capture {id} is dated {time}, after this run's capture time {instant}; check the host clock and reconcile that capture before the next upload"
        )));
    }
    let manifest = if let Some(pending) = pending_capture {
        if pending
            .refs
            .iter()
            .filter(|(name, _)| name.as_str() != MAIN)
            .ne(refs.iter().filter(|(name, _)| name.as_str() != MAIN))
        {
            return Err(invalid(format!(
                "approved durable refs changed while candidate {} was pending; reconcile it before uploading",
                pending.capture
            )));
        }
        pending
    } else {
        if let Some((_, latest)) = captures.last() {
            let current = Manifest::from_remote(
                &remote,
                &entries,
                latest,
                &verification,
                config.capacity_bytes,
            )?;
            if current.refs == refs {
                current.verify_payload(&remote, &verification)?;
                let pruned = if config.rolling_retention {
                    custody.roll(&ledger, &captures, &entries, &remote)?
                } else {
                    Vec::new()
                };
                return Ok(current.receipt("already-verified", 0, pruned, None));
            }
            if captures.len() > RETAIN && !config.rolling_retention {
                return Err(invalid(format!(
                    "{} verified captures remain; set rolling_retention = true to let backups trash the oldest beyond {RETAIN}",
                    captures.len()
                )));
            }
        }
        let used = sum(entries
            .values()
            .copied()
            .map(encrypted)
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .chain(custody.trashed.values().copied()))?;
        let limit = config
            .capacity_bytes
            .checked_sub(used)
            .filter(|value| *value > 0)
            .ok_or_else(|| {
                invalid("namespace capacity ceiling reached, including charged trash")
            })?;
        build_pending(&work.0, &pending, &source, &seed, refs, instant, limit)?
    };

    let (entries, uploaded) = transfer(
        &remote,
        &custody,
        entries,
        &manifest,
        &pending,
        &verification,
        config.capacity_bytes,
    )
    .map_err(|error| {
        invalid(format_args!(
            "candidate {} is staged for reconciliation ({error})",
            manifest.capture
        ))
    })?;
    let capture = manifest.capture.clone();
    let (_, manifest_hash) = digest(&pending.join("manifest.json"))?;
    if custody
        .verified
        .insert(capture.clone(), manifest_hash)
        .is_none()
    {
        captures.push((manifest.time()?, capture));
        captures.sort();
    }
    custody.audit(&entries, None)?;
    durable_json(&ledger, &custody)?;
    bundle::install(&pending, &work.0.join("complete"))?;
    File::open(&state)?.sync_all()?;
    let pruned = if config.rolling_retention {
        custody.roll(&ledger, &captures, &entries, &remote)?
    } else {
        Vec::new()
    };
    Ok(manifest.receipt("captured", uploaded, pruned, None))
}

pub(crate) fn restore(path: &Path, capture: &str, destination: &Path) -> Result<BackupReceipt> {
    super::route::check_path(destination)?;
    require_id(capture)?;
    let config = Config::load(path)?;
    let name = destination
        .file_name()
        .ok_or_else(|| invalid("restore requires a new checkout path"))?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    let destination = parent.join(name);
    match fs::symlink_metadata(&destination) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
        Ok(_) => return Err(invalid("restore destination already exists")),
    }
    let work = Workspace::new(&parent)?;
    let remote = config.remote(0)?;
    let entries = remote.list_capture(capture)?;
    let local_bundle = work.0.join("bundle");
    let manifest = Manifest::from_remote(
        &remote,
        &entries,
        capture,
        &work.0.join("manifest"),
        config.capacity_bytes,
    )?;
    manifest.verify_payload(&remote, &local_bundle)?;
    let checkout = work.0.join("checkout");
    bundle::restore(
        &checkout,
        &local_bundle,
        &manifest.refs,
        config.capacity_bytes,
    )?;
    bundle::install(&checkout, &destination)?;
    Ok(manifest.receipt("restored", 0, Vec::new(), Some(destination)))
}
