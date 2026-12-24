//! Hosts enrolled in a records move refuse access before opening the retired store.

use crate::config::HostConfig;
use crate::error::{Error, Result};
use crate::link::GitTree;
use crate::model::is_valid_prefix;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MARKER: &str = "records-route.enrolled";
const DESCRIPTOR: &str = "records-route.toml";

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
pub(crate) enum Operation {
    Session,
    Test,
    Commit,
    Maintenance,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectRoute {
    checkout: PathBuf,
    common_git_dir: PathBuf,
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Route {
    version: u8,
    host: String,
    authority_host: String,
    retired_roots: Vec<PathBuf>,
    projects: BTreeMap<String, ProjectRoute>,
}

/// A project whose records are on another host: its code checkout here, and that host.
pub(crate) struct Moved<'a> {
    pub(crate) prefix: &'a str,
    pub(crate) checkout: &'a Path,
    pub(crate) records_host: &'a str,
}

#[derive(Serialize)]
pub(crate) struct Receipt {
    version: u8,
    pub(crate) status: &'static str,
}

fn normalize(path: &Path) -> Result<PathBuf> {
    let base = if path.is_absolute() {
        PathBuf::from("/")
    } else {
        std::env::current_dir()?
    };
    crate::locations::normalize(path, &base).map_err(Error::Config)
}

/// `path` normalized, or `None` when it, or a symlink on its way, enters a retired root.
fn fenced(retired_roots: &[PathBuf], path: &Path) -> Result<Option<PathBuf>> {
    let base = if path.is_absolute() {
        PathBuf::from("/")
    } else {
        std::env::current_dir()?
    };
    crate::locations::normalize_guarded(path, &base, |candidate| {
        !retired_roots.iter().any(|root| candidate.starts_with(root))
    })
    .map_err(Error::Config)
}

fn normalize_config_path(path: &mut PathBuf) -> Result<()> {
    if !path.is_absolute() || path == Path::new("/") {
        return Err(Error::Config(format!(
            "records route needs an absolute path below the filesystem root: {}",
            path.display()
        )));
    }
    *path = normalize(path)?;
    if path == Path::new("/") {
        return Err(Error::Config(
            "records route path resolves to the filesystem root".into(),
        ));
    }
    Ok(())
}

fn config_file(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(format!("{}: {error}", path.display()))),
        Ok(_) => fs::read_to_string(path)
            .map(Some)
            .map_err(|error| Error::Io(format!("{}: {error}", path.display()))),
    }
}

fn installed() -> Result<Option<&'static Route>> {
    // Only a successful read is cached: `Error` is not `Clone`, and re-wrapping a
    // cached message would turn an I/O failure into a config error.
    static ROUTE: OnceLock<Option<Route>> = OnceLock::new();
    if let Some(route) = ROUTE.get() {
        return Ok(route.as_ref());
    }
    let home = HostConfig::path()?;
    let marker = home.with_file_name(MARKER);
    let descriptor = home.with_file_name(DESCRIPTOR);
    let route = match (config_file(&marker)?, config_file(&descriptor)?) {
        (None, None) => None,
        (Some(version), Some(file)) if version.trim() == "1" => {
            Some(Route::parse(&descriptor, &file)?)
        }
        _ => {
            return Err(Error::Config(format!(
                "records route enrollment needs a valid {} and {}",
                marker.display(),
                descriptor.display(),
            )));
        }
    };
    Ok(ROUTE.get_or_init(|| route).as_ref())
}

impl Route {
    fn load(path: &Path) -> Result<Self> {
        let file = config_file(path)?.ok_or_else(|| {
            Error::Config(format!(
                "records route configuration missing: {}",
                path.display()
            ))
        })?;
        Self::parse(path, &file)
    }

    fn parse(path: &Path, file: &str) -> Result<Self> {
        let mut route: Self = toml::from_str(file)
            .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?;
        let actual_host = fs::read_to_string("/proc/sys/kernel/hostname")?;
        let valid_host = |host: &str| {
            !host.is_empty()
                && host
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || b"-_.".contains(&ch))
        };
        if route.version != 1
            || route.host != actual_host.trim()
            || !valid_host(&route.authority_host)
        {
            return Err(Error::Config(format!(
                "{}: records route version or host binding is invalid",
                path.display()
            )));
        }
        if route.retired_roots.is_empty() {
            return Err(Error::Config(
                "records route needs at least one retired root".into(),
            ));
        }
        let mut roots = BTreeSet::new();
        for root in &mut route.retired_roots {
            let (Some(parent), Some(leaf)) = (root.parent(), root.file_name()) else {
                return Err(Error::Config(
                    "records route retired root needs a directory name".into(),
                ));
            };
            if !root.is_absolute() {
                return Err(Error::Config(
                    "records route retired root must be absolute".into(),
                ));
            }
            // A former pathname stays fenced even if something later puts a symlink there.
            *root = crate::locations::normalize_without_dangling_links(parent, Path::new("/"))
                .map_err(Error::Config)?
                .join(leaf);
            if !roots.insert(root.clone()) {
                return Err(Error::Config(format!(
                    "duplicate retired records root {}",
                    root.display()
                )));
            }
        }
        let mut names = BTreeSet::new();
        let mut checkouts = BTreeSet::new();
        let mut git_dirs = BTreeSet::new();
        for (prefix, entry) in &mut route.projects {
            for name in std::iter::once(prefix).chain(entry.aliases.iter()) {
                if !is_valid_prefix(name) || !names.insert(name.clone()) {
                    return Err(Error::Config(format!(
                        "invalid or duplicate records route prefix {name:?}"
                    )));
                }
            }
            if entry.checkout.is_absolute()
                && fenced(&route.retired_roots, &entry.checkout)?.is_none()
            {
                return Err(Error::Config(format!(
                    "records route project {prefix:?} has its checkout {} in a retired root",
                    entry.checkout.display()
                )));
            }
            normalize_config_path(&mut entry.checkout)?;
            normalize_config_path(&mut entry.common_git_dir)?;
            if !checkouts.insert(entry.checkout.clone())
                || !git_dirs.insert(entry.common_git_dir.clone())
            {
                return Err(Error::Config(format!(
                    "records route project {prefix:?} repeats a checkout identity"
                )));
            }
        }
        Ok(route)
    }

    fn remote_authority(&self) -> bool {
        self.host != self.authority_host
    }

    fn require_path(&self, path: &Path) -> Result<PathBuf> {
        fenced(&self.retired_roots, path)?.ok_or(Error::RecordsOnTitan)
    }

    /// The project `name` is a prefix or an alias of, when its records are on another host.
    fn moved(&self, name: &str) -> Option<Moved<'_>> {
        if !self.remote_authority() {
            return None;
        }
        self.projects
            .iter()
            .find(|(prefix, entry)| {
                *prefix == name || entry.aliases.iter().any(|alias| alias == name)
            })
            .map(|(prefix, entry)| Moved {
                prefix,
                checkout: &entry.checkout,
                records_host: &self.authority_host,
            })
    }

    fn require_prefix(&self, prefix: &str) -> Result<()> {
        match self.moved(prefix) {
            Some(_) => Err(Error::RecordsOnTitan),
            None => Ok(()),
        }
    }

    fn require_checkout(&self, path: &Path) -> Result<()> {
        let path = self.require_path(path)?;
        if !self.remote_authority() {
            return Ok(());
        }
        let tree = match path.ancestors().find(|dir| dir.is_dir()) {
            Some(location) => GitTree::of(location)?,
            None => None,
        };
        let blocked = self.projects.values().any(|entry| match &tree {
            Some(tree) => tree.common == entry.common_git_dir || tree.top == entry.checkout,
            None => path.starts_with(&entry.checkout),
        });
        if blocked {
            return Err(Error::RecordsOnTitan);
        }
        Ok(())
    }

    pub(crate) fn require_local(
        &self,
        checkout: &Path,
        operation: Operation,
        destination: Option<&Path>,
    ) -> Result<()> {
        match (operation, destination) {
            (Operation::Maintenance, Some(path)) => {
                self.require_path(path)?;
            }
            (Operation::Maintenance, None) => {
                return Err(Error::Validation(
                    "records route maintenance requires --destination".into(),
                ));
            }
            (_, Some(_)) => {
                return Err(Error::Validation(
                    "--destination is only valid for records route maintenance".into(),
                ));
            }
            (_, None) => {}
        }
        self.require_checkout(checkout)
    }
}

pub(crate) fn probe(
    config: &Path,
    checkout: &Path,
    operation: Operation,
    destination: Option<&Path>,
) -> Result<Receipt> {
    Route::load(config)?.require_local(checkout, operation, destination)?;
    Ok(Receipt {
        version: 1,
        status: "local",
    })
}

pub(crate) fn check_enrollment() -> Result<()> {
    installed().map(|_| ())
}

pub(crate) fn check_checkout(path: &Path) -> Result<()> {
    if let Some(route) = installed()? {
        route.require_checkout(path)?;
    }
    Ok(())
}

pub(crate) fn check_path(path: &Path) -> Result<()> {
    if let Some(route) = installed()? {
        route.require_path(path)?;
    }
    Ok(())
}

/// Refuses a checkout in, or through, a retired root, naming the path as declared.
pub(crate) fn check_checkout_storage(checkout: &Path) -> Result<()> {
    match check_path(checkout) {
        Err(Error::RecordsOnTitan) => Err(Error::Config(format!(
            "checkout {} is in a retired records root",
            checkout.display()
        ))),
        other => other,
    }
}

/// Where the project named `name` went, when this host's route sends it to another host.
pub(crate) fn moved(name: &str) -> Result<Option<Moved<'static>>> {
    Ok(installed()?.and_then(|route| route.moved(name)))
}

pub(crate) fn check_prefix(prefix: &str) -> Result<()> {
    if let Some(route) = installed()? {
        route.require_prefix(prefix)?;
    }
    Ok(())
}
