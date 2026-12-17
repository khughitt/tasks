//! Narrow rclone operations for the dedicated encrypted records namespace.

use super::{MAX_MANIFEST, Workspace, bundle_name, encrypted, invalid, manifest_name, require_id};
use crate::attachments::blob::remote::{RcloneClient, check_encrypted_quota_admission};
use crate::error::{Error, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

const BUNDLE_TRANSFER_TIMEOUT: &str = "1800s";

pub(super) struct Remote<'a> {
    client: RcloneClient,
    namespace: &'a str,
    quota_remote: &'a str,
    reserve: u64,
    _config: Workspace,
}

pub(super) type Inventory = BTreeMap<String, u64>;

pub(super) fn digest(path: &Path) -> Result<(u64, String)> {
    let file = File::open(path)?;
    let mut sha = Sha256::new();
    let bytes = std::io::copy(&mut std::io::BufReader::new(file), &mut sha)?;
    Ok((bytes, format!("{:x}", sha.finalize())))
}

impl<'a> Remote<'a> {
    pub(super) fn open(
        namespace: &'a str,
        quota_remote: &'a str,
        reserve: u64,
        rclone_config: &Path,
    ) -> Result<Self> {
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            if name.to_ascii_uppercase().starts_with("RCLONE_")
                && !matches!(name.as_ref(), "RCLONE_CONFIG" | "RCLONE_CONFIG_PASS")
            {
                return Err(Error::Config(format!(
                    "records backup: remove rclone override {name}"
                )));
            }
        }
        let config = Workspace::new(Path::new("/dev/shm"))?;
        let snapshot = config.0.join("rclone.conf");
        let mut original = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(rclone_config)?;
        if !original.metadata()?.is_file() {
            return Err(invalid("rclone_config must name a regular file"));
        }
        let mut copy = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&snapshot)?;
        std::io::copy(&mut original, &mut copy)?;
        drop(copy);
        let client = RcloneClient::bounded_with_config(&snapshot);
        client
            .verify_crypt_binding(namespace, quota_remote, true)
            .map_err(|_| invalid("cannot verify the crypt-to-Drive account binding"))?;
        Ok(Self {
            client,
            namespace,
            quota_remote,
            reserve,
            _config: config,
        })
    }

    fn object(&self, name: &str) -> String {
        format!("{}/{name}", self.namespace)
    }

    fn transfer_command(&self, name: &str) -> Command {
        if name.ends_with(".bundle") {
            self.client
                .command_with_timeout(Some(BUNDLE_TRANSFER_TIMEOUT))
        } else {
            self.client.command()
        }
    }

    fn output(&self, command: &mut Command, phase: &str) -> Result<Vec<u8>> {
        let output = command.stdin(Stdio::null()).output()?;
        if !output.status.success() {
            return Err(invalid(format!(
                "{phase}: rclone returned {}",
                output.status
            )));
        }
        Ok(output.stdout)
    }

    pub(super) fn list(&self) -> Result<Inventory> {
        self.list_matching(None)
    }

    pub(super) fn list_capture(&self, capture: &str) -> Result<Inventory> {
        self.list_matching(Some([manifest_name(capture), bundle_name(capture)]))
    }

    /// Names of the namespace's objects that Drive still holds in trash.
    pub(super) fn list_trash(&self) -> Result<BTreeSet<String>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Entry {
            name: String,
        }
        let bytes = self.output(
            self.client.command().args([
                "lsjson",
                "--no-modtime",
                "--no-mimetype",
                "--drive-trashed-only=true",
                self.namespace,
            ]),
            "list trashed backup objects",
        )?;
        let entries: Vec<Entry> = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("malformed trashed backup listing"))?;
        Ok(entries.into_iter().map(|entry| entry.name).collect())
    }

    fn list_matching(&self, names: Option<[String; 2]>) -> Result<Inventory> {
        #[derive(Deserialize)]
        #[serde(rename_all = "PascalCase")]
        struct Entry {
            name: String,
            size: u64,
            path: Option<String>,
            is_dir: Option<bool>,
        }
        let mut command = self.client.command();
        command.args(["lsjson", "--no-modtime", "--no-mimetype"]);
        if let Some(names) = &names {
            for name in names {
                command.arg("--include").arg(format!("/{name}"));
            }
        }
        let bytes = self.output(command.arg(self.namespace), "list backup namespace")?;
        let entries: Vec<serde_json::Value> = serde_json::from_slice(&bytes)
            .map_err(|_| invalid("malformed remote backup listing"))?;
        let mut result = Inventory::new();
        for entry in entries {
            if let Some(names) = &names
                && !entry
                    .get("Name")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|name| names.iter().any(|selected| selected == name))
            {
                continue;
            }
            let entry: Entry = serde_json::from_value(entry)
                .map_err(|_| invalid("malformed remote backup object"))?;
            let (id, extension) = entry
                .name
                .split_once('.')
                .ok_or_else(|| invalid("unknown name in the backup namespace"))?;
            require_id(id)?;
            if entry.is_dir == Some(true)
                || entry.path.as_ref().is_some_and(|path| path != &entry.name)
                || !matches!(extension, "bundle" | "json")
                || entry.size == 0
                || (extension == "json" && entry.size > MAX_MANIFEST)
            {
                return Err(invalid("unknown entry or size in the backup namespace"));
            }
            if result.insert(entry.name.clone(), entry.size).is_some() {
                return Err(invalid(format!("duplicate backup object {}", entry.name)));
            }
        }
        Ok(result)
    }

    pub(super) fn receive(&self, name: &str, size: u64, path: &Path) -> Result<(u64, String)> {
        if let Ok(entry) = fs::symlink_metadata(path) {
            if !entry.is_file() {
                return Err(invalid("invalid local verification file"));
            }
            fs::remove_file(path)?;
        }
        let limit = size
            .checked_add(1)
            .ok_or_else(|| invalid("remote object size overflow"))?;
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        self.output(
            self.transfer_command(name)
                .args(["cat", &self.object(name), "--count", &limit.to_string()])
                .stdout(file),
            &format!("read back {name}"),
        )?;
        let (actual, hash) = digest(path)?;
        if actual != size {
            return Err(invalid(format!(
                "wrong byte count for {name}: expected {size}, read {actual}"
            )));
        }
        Ok((actual, hash))
    }

    /// Reserve the encrypted bytes of every object still to be written in this capture.
    pub(super) fn upload(&self, path: &Path, name: &str, remaining: u64) -> Result<()> {
        let bytes = encrypted(fs::metadata(path)?.len())?
            .checked_add(remaining)
            .ok_or_else(|| invalid("encrypted upload size overflow"))?;
        let free = self
            .client
            .query_free_bytes(self.quota_remote)
            .map_err(|_| invalid("Drive did not report a valid free-byte count"))?;
        check_encrypted_quota_admission(bytes, self.reserve, Some(free), "")?;
        self.output(
            self.transfer_command(name)
                .arg("copyto")
                .arg(path)
                .arg(self.object(name))
                .args(["--immutable", "--retries", "1", "--low-level-retries", "1"]),
            &format!("upload {name}; reconcile the same candidate before retrying"),
        )?;
        Ok(())
    }

    pub(super) fn delete(&self, name: &str) -> Result<()> {
        self.output(
            self.client.command().args([
                "deletefile",
                &self.object(name),
                "--drive-use-trash=true",
                "--retries",
                "1",
                "--low-level-retries",
                "1",
            ]),
            &format!("trash named backup object {name}"),
        )?;
        Ok(())
    }
}
