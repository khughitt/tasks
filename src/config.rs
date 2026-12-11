use crate::error::{Error, Result};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Host-local binding for a named blob attachment store (`[blob_stores.<id>]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobStoreConfig {
    pub cache_dir: PathBuf,
    pub remote: String,
    pub quota_remote: String,
    pub reserve_bytes: Option<u64>,
}

impl BlobStoreConfig {
    /// Upload admission requires a positive `reserve_bytes` configured for the shared account.
    #[allow(dead_code)]
    pub fn require_upload_reserve(&self, store_id: &str) -> Result<u64> {
        match self.reserve_bytes {
            Some(bytes) if bytes > 0 => Ok(bytes),
            _ => Err(Error::Config(format!(
                "blob store {store_id:?} requires a positive reserve_bytes in host config for uploads"
            ))),
        }
    }

    /// Ensures the cache directory does not sit inside the project's synced records or checkout.
    #[allow(dead_code)]
    pub fn validate_cache_outside(&self, project: &crate::repo::Project) -> Result<()> {
        for (label, root) in [
            ("project records", &project.records),
            ("project checkout", &project.checkout),
        ] {
            if !root.as_os_str().is_empty() && self.cache_dir.starts_with(root) {
                return Err(Error::Config(format!(
                    "blob store cache_dir {} must lie outside {label} {}",
                    self.cache_dir.display(),
                    root.display()
                )));
            }
        }
        Ok(())
    }
}

/// The host-local configuration, `$XDG_CONFIG_HOME/tasks/config.toml` or
/// `$HOME/.config/tasks/config.toml`. Relay identity and document commands belong to a
/// machine, while the per-project `tasks/.config.toml` is committed and syncs
/// between hosts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct HostConfig {
    pub headers: bool,
    pub text_sizing: Option<crate::style::TextSizing>,
    pub relay_identity: bool,
    pub docs_schemes: BTreeMap<String, String>,
    pub blob_stores: BTreeMap<String, BlobStoreConfig>,
    /// The `[decay]` table: a lifetime per class over the built-in ones.
    pub decay: DecayLifetimes,
}

/// The host file's `[decay]` lifetimes; an unset class keeps its built-in lifetime.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DecayLifetimes {
    pub feedback: Option<crate::periodic::Interval>,
    pub default: Option<crate::periodic::Interval>,
    pub user: Option<crate::periodic::Interval>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FileBlobStore {
    cache_dir: String,
    remote: String,
    quota_remote: String,
    #[serde(default)]
    reserve_bytes: Option<u64>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileIdentity {
    #[serde(default)]
    relay: bool,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileDocs {
    #[serde(default)]
    schemes: BTreeMap<String, String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileOutput {
    #[serde(default)]
    headers: bool,
    #[serde(default)]
    text_sizing: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileDecay {
    #[serde(default)]
    feedback: Option<String>,
    #[serde(default)]
    default: Option<String>,
    #[serde(default)]
    user: Option<String>,
}

#[derive(serde::Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct FileShape {
    #[serde(default)]
    output: FileOutput,
    #[serde(default)]
    identity: FileIdentity,
    #[serde(default)]
    docs: FileDocs,
    #[serde(default)]
    blob_stores: BTreeMap<String, FileBlobStore>,
    #[serde(default)]
    decay: FileDecay,
}

impl HostConfig {
    pub fn resolve_headers(&self, on: bool, off: bool, env: Option<&OsStr>) -> Result<bool> {
        let supplied = match env {
            None => None,
            Some(value) => Some(match value.to_str() {
                Some("true") => true,
                Some("false") => false,
                _ => return Err(Error::Config("TASKS_HEADERS must be true or false".into())),
            }),
        };
        Ok(if on {
            true
        } else if off {
            false
        } else {
            supplied.unwrap_or(self.headers)
        })
    }

    /// `TASKS_TEXT_SIZING` beats config `[output] text_sizing`; the default is `auto`.
    pub fn resolve_text_sizing(&self, env: Option<&OsStr>) -> Result<crate::style::TextSizing> {
        match env {
            Some(value) => value
                .to_str()
                .and_then(|value| crate::style::TextSizing::parse(value).ok())
                .ok_or_else(|| {
                    Error::Config(format!(
                        "TASKS_TEXT_SIZING must be auto, always, or never, got {value:?}"
                    ))
                }),
            None => Ok(self.text_sizing.unwrap_or(crate::style::TextSizing::Auto)),
        }
    }

    pub fn path() -> Result<PathBuf> {
        Self::path_from(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    pub fn path_from(config_home: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf> {
        if let Some(base) = config_home.filter(|base| Path::new(base).is_absolute()) {
            return Ok(Path::new(base).join("tasks/config.toml"));
        }
        if let Some(base) = home.filter(|base| Path::new(base).is_absolute()) {
            return Ok(Path::new(base).join(".config/tasks/config.toml"));
        }
        Err(Error::Config(
            "host configuration needs an absolute XDG_CONFIG_HOME or HOME".into(),
        ))
    }

    /// An absent file is not an error: every field takes its default. A present but
    /// unreadable or invalid file is, because it was written on purpose.
    pub fn load() -> Result<HostConfig> {
        Self::load_from(&Self::path()?)
    }

    pub fn load_from(path: &Path) -> Result<HostConfig> {
        let shown = path.display().to_string();
        match std::fs::symlink_metadata(path) {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(error) => return Err(Error::Io(format!("{shown}: {error}"))),
        }
        let text = std::fs::read_to_string(path)
            .map_err(|error| Error::Io(format!("{shown}: {error}")))?;
        Self::parse(&text, &shown)
    }

    pub fn parse(text: &str, path: &str) -> Result<HostConfig> {
        let file: FileShape =
            toml::from_str(text).map_err(|error| Error::Config(format!("{path}: {error}")))?;
        for (scheme, command) in &file.docs.schemes {
            if scheme == "files" {
                return Err(Error::Config(format!(
                    "{path}: [docs.schemes] key files is reserved for task attachments"
                )));
            }
            if !crate::format::valid_doc_scheme(scheme) {
                return Err(Error::Config(format!(
                    "{path}: [docs.schemes] key {scheme:?} must match [a-z][a-z0-9-]*"
                )));
            }
            if command.trim().is_empty() || command.contains('\0') {
                return Err(Error::Config(format!(
                    "{path}: [docs.schemes] command for {scheme} must be nonblank and NUL-free"
                )));
            }
        }
        let text_sizing = file
            .output
            .text_sizing
            .as_deref()
            .map(|value| {
                crate::style::TextSizing::parse(value).map_err(|_| {
                    Error::Config(format!(
                        "{path}: [output] text_sizing must be auto, always, or never, got {value:?}"
                    ))
                })
            })
            .transpose()?;
        let mut blob_stores = BTreeMap::new();
        for (id, raw) in file.blob_stores {
            crate::attachments::blob::validate_store_id(&id)
                .map_err(|e| Error::Config(format!("{path}: [blob_stores.{id}]: {e}")))?;
            if raw.cache_dir.trim().is_empty() || raw.cache_dir.contains('\0') {
                return Err(Error::Config(format!(
                    "{path}: [blob_stores.{id}] cache_dir must be nonblank and NUL-free"
                )));
            }
            let cache_dir = PathBuf::from(&raw.cache_dir);
            if !cache_dir.is_absolute()
                || cache_dir
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
            {
                return Err(Error::Config(format!(
                    "{path}: [blob_stores.{id}] cache_dir must be an absolute path without '..' components"
                )));
            }
            if raw.remote.trim().is_empty() || raw.remote.contains('\0') {
                return Err(Error::Config(format!(
                    "{path}: [blob_stores.{id}] remote must be nonblank and NUL-free"
                )));
            }
            if raw.quota_remote.trim().is_empty() || raw.quota_remote.contains('\0') {
                return Err(Error::Config(format!(
                    "{path}: [blob_stores.{id}] quota_remote must be nonblank and NUL-free"
                )));
            }
            if raw.reserve_bytes == Some(0) {
                return Err(Error::Config(format!(
                    "{path}: [blob_stores.{id}] reserve_bytes must be a positive integer"
                )));
            }
            blob_stores.insert(
                id,
                BlobStoreConfig {
                    cache_dir,
                    remote: raw.remote,
                    quota_remote: raw.quota_remote,
                    reserve_bytes: raw.reserve_bytes,
                },
            );
        }
        Ok(HostConfig {
            headers: file.output.headers,
            text_sizing,
            relay_identity: file.identity.relay,
            docs_schemes: file.docs.schemes,
            blob_stores,
            decay: DecayLifetimes {
                feedback: lifetime(path, "feedback", file.decay.feedback)?,
                default: lifetime(path, "default", file.decay.default)?,
                user: lifetime(path, "user", file.decay.user)?,
            },
        })
    }

    /// Resolve a configured blob store binding on demand.
    #[allow(dead_code)]
    pub fn blob_store(&self, id: &str) -> Result<&BlobStoreConfig> {
        crate::attachments::blob::validate_store_id(id)
            .map_err(|e| Error::Config(format!("invalid blob store id: {e}")))?;
        self.blob_stores.get(id).ok_or_else(|| {
            Error::Config(format!(
                "blob store {id:?} is not configured in host config ([blob_stores.{id}])"
            ))
        })
    }
}

fn lifetime(
    path: &str,
    class: &str,
    raw: Option<String>,
) -> Result<Option<crate::periodic::Interval>> {
    raw.map(|value| {
        crate::periodic::Interval::parse(&value)
            .map_err(|error| Error::Config(format!("{path}: [decay] {class}: {error}")))
    })
    .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_precedence_and_eager_environment_validation() {
        for (config, on, off, env, want) in [
            (false, false, false, None, false),
            (true, false, false, None, true),
            (true, false, false, Some("false"), false),
            (false, false, false, Some("true"), true),
            (false, true, false, Some("false"), true),
            (true, false, true, Some("true"), false),
        ] {
            let host = HostConfig {
                headers: config,
                ..HostConfig::default()
            };
            assert_eq!(
                host.resolve_headers(on, off, env.map(OsStr::new)).unwrap(),
                want
            );
        }
        let host = HostConfig::default();
        for input in ["", "yes", "TRUE", "0"] {
            for (on, off) in [(false, false), (true, false), (false, true)] {
                assert!(
                    host.resolve_headers(on, off, Some(OsStr::new(input)))
                        .is_err()
                );
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            assert!(
                host.resolve_headers(true, false, Some(OsStr::from_bytes(b"\xff")))
                    .is_err()
            );
        }
    }

    #[test]
    fn output_headers_defaults_and_preserves_existing_sections() {
        assert!(!HostConfig::parse("", "c.toml").unwrap().headers);
        let config = HostConfig::parse(
            "[identity]\nrelay = true\n[docs.schemes]\nstub = 'provider'\n[output]\nheaders = true\n",
            "c.toml",
        ).unwrap();
        assert!(config.headers);
        assert!(config.relay_identity);
        assert_eq!(config.docs_schemes["stub"], "provider");
    }

    #[test]
    fn output_headers_rejects_unknown_and_nonboolean_values() {
        for text in [
            "[output]\nheaders = 'true'\n",
            "[output]\nheaders = 1\n",
            "[output]\nheader = true\n",
            "[output]\nheaders = true\nunknown = false\n",
            "[output]\n[output]\n",
        ] {
            assert!(HostConfig::parse(text, "c.toml").is_err(), "{text}");
        }
    }

    #[test]
    fn host_path_requires_absolute_base() {
        use std::ffi::OsStr;
        let absolute = OsStr::new("/config");
        let home = OsStr::new("/home/tester");
        for xdg in [None, Some(OsStr::new("")), Some(OsStr::new("relative"))] {
            assert_eq!(
                HostConfig::path_from(xdg, Some(home)).unwrap(),
                PathBuf::from("/home/tester/.config/tasks/config.toml")
            );
        }
        assert_eq!(
            HostConfig::path_from(Some(absolute), None).unwrap(),
            PathBuf::from("/config/tasks/config.toml")
        );
        assert_eq!(
            HostConfig::path_from(Some(absolute), Some(home)).unwrap(),
            PathBuf::from("/config/tasks/config.toml")
        );
        for home in [None, Some(OsStr::new("")), Some(OsStr::new("relative"))] {
            assert!(HostConfig::path_from(None, home).is_err());
        }
    }

    #[test]
    fn external_doc_config_keeps_identity_and_validates_commands() {
        let config = HostConfig::parse(
            "[identity]\nrelay = true\n[docs.schemes]\nx = 'printf'\n",
            "c.toml",
        )
        .unwrap();
        assert!(config.relay_identity);
        assert!(HostConfig::parse("[docs.schemes]\n", "c.toml").is_ok());
        for text in [
            "[docs]\nunknown = true\n",
            "[docs.schemes]\nDocs = 'cat'\n",
            "[docs.schemes]\nx = ''\n",
            "[docs.schemes]\nx = '   '\n",
            "[docs.schemes]\nx = 1\n",
        ] {
            assert!(HostConfig::parse(text, "c.toml").is_err(), "{text:?}");
        }
    }

    #[test]
    fn the_files_scheme_is_reserved() {
        let error = HostConfig::parse("[docs.schemes]\nfiles = 'cat'\n", "c.toml")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("files is reserved for task attachments"),
            "{error}"
        );
    }

    #[test]
    fn a_config_without_the_key_leaves_relay_off() {
        assert_eq!(
            HostConfig::parse("", "c.toml").unwrap(),
            HostConfig {
                relay_identity: false,
                ..HostConfig::default()
            }
        );
        assert_eq!(
            HostConfig::parse("[identity]\n", "c.toml").unwrap(),
            HostConfig {
                relay_identity: false,
                ..HostConfig::default()
            }
        );
    }

    #[test]
    fn a_config_relay_key_is_read() {
        assert_eq!(
            HostConfig::parse("[identity]\nrelay = true\n", "c.toml").unwrap(),
            HostConfig {
                relay_identity: true,
                ..HostConfig::default()
            }
        );
        assert_eq!(
            HostConfig::parse("[identity]\nrelay = false\n", "c.toml").unwrap(),
            HostConfig {
                relay_identity: false,
                ..HostConfig::default()
            }
        );
    }

    #[test]
    fn a_config_typo_is_loud_rather_than_silently_off() {
        for text in [
            "[identity]\nrelayy = true\n",   // unknown key in the table
            "[identityy]\nrelay = true\n",   // unknown table
            "[identity]\nrelay = \"yes\"\n", // wrong type
            "[identity\nrelay = true\n",     // malformed
        ] {
            let error = HostConfig::parse(text, "c.toml").unwrap_err().to_string();
            assert!(error.contains("c.toml"), "{text:?}: {error}");
        }
    }

    #[test]
    fn text_sizing_env_beats_config() {
        use crate::style::TextSizing;
        let host = HostConfig::parse("[output]\ntext_sizing = \"never\"\n", "c.toml").unwrap();
        assert_eq!(host.resolve_text_sizing(None).unwrap(), TextSizing::Never);
        assert_eq!(
            host.resolve_text_sizing(Some(OsStr::new("always")))
                .unwrap(),
            TextSizing::Always
        );
        assert_eq!(
            HostConfig::default().resolve_text_sizing(None).unwrap(),
            TextSizing::Auto
        );
        let error = host
            .resolve_text_sizing(Some(OsStr::new("big")))
            .unwrap_err()
            .to_string();
        assert!(error.contains("TASKS_TEXT_SIZING"), "{error}");
        let error = HostConfig::parse("[output]\ntext_sizing = \"big\"\n", "c.toml")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("text_sizing") && error.contains("c.toml"),
            "{error}"
        );
    }
}
