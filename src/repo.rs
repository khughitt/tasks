use crate::error::{Error, Result};
use crate::format::{parse_physical, serialize_physical, validate_doc_path};
use crate::model::{Status, Task, TaskId, is_valid_prefix};
use crate::registry::Registry;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const CONFIG_REL: &str = "tasks/.config.toml";

pub struct MixedScan {
    pub tasks: Vec<Task>,
    pub unsupported: Vec<crate::entries::FutureRecord>,
}

pub struct AuditScan {
    pub records: Vec<(Task, String)>,
    pub unsupported: Vec<crate::entries::FutureRecord>,
    pub errors: Vec<Error>,
}

pub(crate) struct StatusPaths {
    pub dirty: Vec<String>,
    pub ignored: Vec<String>,
}

pub(crate) fn atomic_write(path: &Path, contents: &[u8]) -> Result<()> {
    atomic_write_with(path, contents, || fastrand::u32(..0x100_0000))
}

fn atomic_write_with(
    path: &Path,
    contents: &[u8],
    mut candidate: impl FnMut() -> u32,
) -> Result<()> {
    let file_name = path.file_name().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} has no file name", path.display()),
        )
    })?;
    for _ in 0..16 {
        let mut temp_name = OsString::from(".");
        temp_name.push(file_name);
        temp_name.push(format!(".{:06x}.tmp", candidate()));
        let temp = path.with_file_name(temp_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)
        {
            Ok(mut file) => {
                if let Err(error) = file.write_all(contents) {
                    drop(file);
                    let _ = std::fs::remove_file(&temp);
                    return Err(error.into());
                }
                drop(file);
                if let Err(error) = std::fs::rename(&temp, path) {
                    let _ = std::fs::remove_file(&temp);
                    return Err(error.into());
                }
                return Ok(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Err(Error::Io(format!(
        "could not allocate an atomic temp for {} after 16 attempts",
        path.display()
    )))
}

pub const DEFAULT_SPEC_DIRS: &[&str] = &[
    "docs/specs",
    "docs/designs",
    "docs/superpowers/specs",
    "docs/superpowers/designs",
];
pub const DEFAULT_PLAN_DIRS: &[&str] = &["docs/plans", "docs/superpowers/plans"];

/// Where a project's records live relative to its code (record-home spec).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Records under the code checkout: root, checkout and records coincide.
    InTree,
    /// Records in a separate directory; the root is the code checkout.
    Detached,
    /// A records overlay linked to a foreign code checkout.
    Linked,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::InTree => "in-tree",
            Kind::Detached => "detached",
            Kind::Linked => "linked",
        }
    }
}

/// Frozen suffixes belonging to the retired project whose prefix was reclaimed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Predecessor {
    pub prefix: String,
    pub successor_alias: String,
    pub suffixes: BTreeSet<String>,
}

impl Predecessor {
    pub(crate) fn validate(&self, live: &str) -> Result<()> {
        if !is_valid_prefix(&self.prefix) || self.prefix == live {
            return Err(Error::Config(format!(
                "predecessor prefix {:?} must be valid and different from {live:?}",
                self.prefix
            )));
        }
        if !is_valid_prefix(&self.successor_alias)
            || self.successor_alias == live
            || self.successor_alias == self.prefix
        {
            return Err(Error::Config(format!(
                "predecessor successor_alias {:?} must be valid and distinct from live {live:?} and predecessor {:?}",
                self.successor_alias, self.prefix
            )));
        }
        if let Some(suffix) = self
            .suffixes
            .iter()
            .find(|s| !crate::shorthand::is_bare_suffix(s))
        {
            return Err(Error::Config(format!(
                "predecessor suffix {suffix:?} must be six lowercase hex digits"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Project {
    pub(crate) retention_reads: Option<crate::retained::read::Session>,
    /// The `[git] commit` switch: commit each record write as it lands. See
    /// docs/project-operations.md
    pub commit_records: bool,
    /// The registered root, what `tasks root` prints.
    pub root: PathBuf,
    /// The directory holding `tasks/` and `docs/`; canonical.
    pub records: PathBuf,
    pub kind: Kind,
    pub prefix: String,
    pub retention_lineage: Vec<crate::retained::lineage::RenameEdge>,
    pub(crate) retention_recovery: Option<crate::retained::recovery::RecoveryDeclaration>,
    pub color: Option<crate::palette::Rgb>,
    pub profile: Option<String>,
    pub(crate) stage: Option<toml::Value>,
    pub shorthand: Vec<String>,
    pub identity: Option<crate::catalogue::snapshot::Snapshot>,
    /// Roots a `spec` link may live under; also the search path for bare spec names.
    pub spec_dirs: Vec<String>,
    /// Roots a `plan` link may live under; also the search path for bare plan names.
    pub plan_dirs: Vec<String>,
    /// Effective tag definitions and the project's check mode.
    pub(crate) tags: crate::tags::Dictionary,
    /// The `[feedback]` table's scope: declares the shared tooling the project owns for
    /// feedback routing. See ops docs/specs/2026-09-26-ecosystem-feedback-design.md.
    pub feedback: Option<String>,
    /// The need vocabulary from the config's `[needs]` tables: name -> meaning and
    /// exclusivity. Empty when the project declares none. See
    /// docs/user-guide.md
    pub needs: crate::needs::Vocabulary,
    /// The per-file cap from `[attachments] max_bytes`; `attachments::DEFAULT_MAX_BYTES` when unset.
    pub attachments_max_bytes: u64,
    /// Optional blob store ID from `[attachments] store`; validated against `[a-z][a-z0-9-]*`.
    #[allow(dead_code)]
    pub attachments_store: Option<String>,
    pub multipart: crate::multipart::MultipartConfig,
    pub growth_warn_bytes: Option<u64>,
    /// The `[decay] enabled` switch: `false` keeps decay runs out of this project.
    pub decay_enabled: bool,
    /// The `[retired]` table: `Some` means the project is over and takes no writes.
    pub retired: Option<Retirement>,
    pub predecessor: Option<Predecessor>,
    /// The code checkout sessions run in: the config's `[checkout] path`, absolute and
    /// normalized, for a linked or detached project; the root for an in-tree one. It need
    /// not exist: `check` reports a missing one, and a missing one never matches (ops
    /// linked-checkouts).
    pub checkout: PathBuf,
    /// The code working tree this command runs in, when `locate` found the project through
    /// its `[checkout]` link; `None` otherwise. Claims and parks record it (ops
    /// linked-checkouts , "record location and resume location are separate").
    pub worktree: Option<PathBuf>,
    /// Where records content (task files, archives, attachments, records documents) is
    /// read from when it is not `records`: a private copy of the staged tree during
    /// `check --staged`. `records` stays the project's path for everything else: relative
    /// paths, registry comparisons and Git. `None` reads `records` itself.
    pub(crate) content: Option<PathBuf>,
}

/// One `git worktree list` record, with this project's root inside it.
struct WorktreeRecord {
    root: PathBuf,
    worktree: PathBuf,
    locked: bool,
}

/// One other checkout's copy of a record, as `sibling_task_copies` found it.
#[derive(Debug)]
pub enum SiblingCopy {
    /// The project root the copy was found in, the `updated` stamp it carries there, and
    /// its bytes, which a same-stamp comparison needs (docs/project-operations.md).
    Found {
        root: PathBuf,
        updated: String,
        raw: String,
    },
    /// The copy is present but could not be read or parsed.
    Unreadable { root: PathBuf, detail: String },
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Config {
    prefix: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    retention_lineage: Vec<crate::retained::lineage::RenameEdge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retention_recovery: Option<crate::retained::recovery::RecoveryDeclaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stage: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shorthand: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    identity: Option<crate::catalogue::snapshot::IdentityConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spec_dirs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    plan_dirs: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags: Option<crate::tags::Entries>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    feedback: Option<FeedbackConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attachments: Option<AttachmentsConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    growth: Option<GrowthConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    decay: Option<DecayConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    needs: Option<crate::needs::Vocabulary>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retired: Option<RetiredConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    predecessor: Option<Predecessor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkout: Option<CheckoutConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    git: Option<GitConfig>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RetiredConfig {
    date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    successor: Option<String>,
    reason: String,
}

/// The maturity declaration independent of project retirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectStage {
    Experimental,
    PreRelease,
    Supported,
}

/// A project's own retirement declaration, the `[retired]` table (docs/project-operations.md).
/// Named apart from the rename feature's retired *prefixes* (registry aliases).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Retirement {
    pub date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub successor: Option<String>,
    pub reason: String,
}

/// The `[decay]` table: `enabled = false` keeps decay runs out of the project.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DecayConfig {
    #[serde(default = "decay_enabled_default")]
    enabled: bool,
}

fn decay_enabled_default() -> bool {
    true
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GitConfig {
    #[serde(default)]
    commit: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CheckoutConfig {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

/// A `[checkout] path`: relative to the records directory as `init --checkout` writes it, or
/// absolute as written by hand. Normalized the way `resolve` normalizes paths, so a
/// symlinked spelling and its real path compare equal when the target exists.
fn checkout_kind(table: &CheckoutConfig) -> Result<Kind> {
    let kind = match table.kind.as_deref() {
        None => Kind::Linked,
        Some("detached") => Kind::Detached,
        Some(_) => {
            return Err(Error::Config(format!(
                "{CONFIG_REL}: [checkout] kind must be \"detached\" or absent"
            )));
        }
    };
    if table.path.is_empty() {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: [checkout] path must not be empty"
        )));
    }
    Ok(kind)
}
fn checkout_path(records: &Path, raw: Option<CheckoutConfig>) -> Result<Option<(Kind, PathBuf)>> {
    let Some(table) = raw else {
        return Ok(None);
    };
    let kind = checkout_kind(&table)?;
    crate::locations::normalize(Path::new(&table.path), records)
        .map(|path| Some((kind, path)))
        .map_err(|problem| Error::Config(format!("{CONFIG_REL}: [checkout] path: {problem}")))
}

/// The document roots and the `[git] commit` switch a config declares, with their
/// defaults: one reading for `Project::from_config` and `Project::plan_detached`, so a
/// planned config and the project it opens as cannot disagree.
fn doc_layout(config: &Config) -> Result<(Vec<String>, Vec<String>, bool)> {
    Ok((
        doc_roots("spec_dirs", config.spec_dirs.clone(), DEFAULT_SPEC_DIRS)?,
        doc_roots("plan_dirs", config.plan_dirs.clone(), DEFAULT_PLAN_DIRS)?,
        config.git.as_ref().is_some_and(|git| git.commit),
    ))
}

/// A detached pairing's config write, computed before anything is written
/// (docs/project-operations.md): `init` writes it after every refusal and computation,
/// saves the registry, and restores it when that save fails.
pub struct DetachedPlan {
    /// `<records>/tasks/.config.toml`.
    pub config: PathBuf,
    /// The config's bytes before the command; `None` when it did not exist.
    pub before: Option<Vec<u8>>,
    /// The text to write; `None` when the bytes would not change.
    pub after: Option<String>,
    /// The checkout the config declared before a relocation rewrote it.
    pub relocated_from: Option<PathBuf>,
    /// The first spec directory, relative to the records directory.
    pub spec_dir: PathBuf,
    /// The first plan directory, relative to the records directory.
    pub plan_dir: PathBuf,
    /// The planned config's `[git] commit`.
    pub commit_records: bool,
}

impl DetachedPlan {
    fn records(&self) -> &Path {
        self.config
            .parent()
            .and_then(Path::parent)
            .expect("the config path is <records>/tasks/.config.toml")
    }

    /// Creates `<records>/tasks` and the first spec and plan directories, then writes the
    /// planned config (atomic) when it changes.
    pub fn write(&self) -> Result<()> {
        let records = self.records();
        std::fs::create_dir_all(records.join("tasks"))?;
        std::fs::create_dir_all(records.join(&self.spec_dir))?;
        std::fs::create_dir_all(records.join(&self.plan_dir))?;
        if let Some(after) = &self.after {
            atomic_write(&self.config, after.as_bytes())?;
        }
        Ok(())
    }

    /// Puts the config back as it was before `write`: its previous bytes (atomic), or no
    /// file when `write` created it. Nothing to do when `write` changed nothing.
    pub fn restore(&self) -> Result<()> {
        if self.after.is_none() {
            return Ok(());
        }
        match &self.before {
            Some(bytes) => atomic_write(&self.config, bytes),
            None => Ok(std::fs::remove_file(&self.config)?),
        }
    }
}

/// A detached config re-pointed to a moved checkout (docs/project-operations.md): the
/// `[checkout] path` value replaced in place, keeping the key's decor and every comment,
/// then `detach_config`'s `[git] commit` rule.
fn relocate_config(text: &str, path: &str) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error| Error::Config(format!("{CONFIG_REL}: {error}")))?;
    let Some(value) = doc
        .get_mut("checkout")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|checkout| checkout.get_mut("path"))
        .and_then(toml_edit::Item::as_value_mut)
    else {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: [checkout] path is missing"
        )));
    };
    let decor = value.decor().clone();
    *value = toml_edit::Value::from(path);
    *value.decor_mut() = decor;
    detach_config(&doc.to_string(), path)
}

/// An existing config made detached, as a `toml_edit` edit so its comments and unrelated
/// tables survive (as `retire` edits `[retired]`): `[checkout]` with `path` and
/// `kind = "detached"` when the table is absent, and `[git] commit = true` when the table
/// or the key is absent or the value is `false` (docs/project-operations.md). The caller
/// has opened the config, so a present `[checkout]` already names this checkout.
fn detach_config(text: &str, path: &str) -> Result<String> {
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .map_err(|error| Error::Config(format!("{CONFIG_REL}: {error}")))?;
    if !doc.contains_key("checkout") {
        let mut table = toml_edit::Table::new();
        table["path"] = toml_edit::value(path);
        table["kind"] = toml_edit::value(Kind::Detached.as_str());
        doc["checkout"] = toml_edit::Item::Table(table);
    }
    match doc
        .get_mut("git")
        .and_then(toml_edit::Item::as_table_like_mut)
    {
        // Replacing the value in place keeps the key's own decor, a comment above it included.
        Some(git) => match git.get_mut("commit") {
            Some(commit) if commit.as_bool() == Some(true) => {}
            Some(commit) => *commit = toml_edit::value(true),
            None => {
                git.insert("commit", toml_edit::value(true));
            }
        },
        None => {
            let mut table = toml_edit::Table::new();
            table["commit"] = toml_edit::value(true);
            doc["git"] = toml_edit::Item::Table(table);
        }
    }
    Ok(doc.to_string())
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackConfig {
    scope: String,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AttachmentsConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    store: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    multipart_max_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    multipart_max_parts: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    multipart_validators: Option<Vec<crate::multipart::ValidatorSpec>>,
}

fn attachments_store(raw: Option<&AttachmentsConfig>) -> Result<Option<String>> {
    match raw.and_then(|table| table.store.as_deref()) {
        None => Ok(None),
        Some(store) => {
            crate::attachments::blob::validate_store_id(store)
                .map_err(|e| Error::Config(format!("{CONFIG_REL}: [attachments] store: {e}")))?;
            Ok(Some(store.to_owned()))
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct GrowthConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    warn_bytes: Option<u64>,
}

/// The per-file attachment cap: positive, or the default when the table or key is absent.
/// A negative value fails in the TOML parse; zero fails here.
fn attachments_max_bytes(raw: Option<AttachmentsConfig>) -> Result<u64> {
    match raw.and_then(|table| table.max_bytes) {
        None => Ok(crate::attachments::DEFAULT_MAX_BYTES),
        Some(0) => Err(Error::Config(format!(
            "{CONFIG_REL}: [attachments] max_bytes must be a positive integer"
        ))),
        Some(bytes) => Ok(bytes),
    }
}

fn multipart_config(raw: Option<&AttachmentsConfig>) -> Result<crate::multipart::MultipartConfig> {
    use crate::multipart::{MultipartConfig, RECOVERY_MAX_BYTES, RECOVERY_MAX_PARTS};

    let max_bytes = raw
        .and_then(|table| table.multipart_max_bytes)
        .unwrap_or(16_777_216);
    let max_parts = raw
        .and_then(|table| table.multipart_max_parts)
        .unwrap_or(16);
    if max_bytes > RECOVERY_MAX_BYTES {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: [attachments] multipart_max_bytes must not exceed {RECOVERY_MAX_BYTES}"
        )));
    }
    if max_parts > RECOVERY_MAX_PARTS {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: [attachments] multipart_max_parts must not exceed {RECOVERY_MAX_PARTS}"
        )));
    }
    Ok(MultipartConfig {
        max_bytes,
        max_parts,
        validators: raw.and_then(|table| table.multipart_validators.clone()),
    })
}

/// Each `[needs]` name follows the tag grammar and each meaning is one non-empty line;
/// anything else is a config error naming the entry. Unknown keys and a missing meaning
/// already failed the TOML parse (`deny_unknown_fields`).
fn need_vocabulary(raw: Option<crate::needs::Vocabulary>) -> Result<crate::needs::Vocabulary> {
    let vocabulary = raw.unwrap_or_default();
    for (name, decl) in &vocabulary {
        crate::needs::validate_name(name)
            .and_then(|()| crate::format::validate_line("meaning", &decl.meaning))
            .map_err(|error| Error::Config(format!("{CONFIG_REL}: [needs] {name:?}: {error}")))?;
    }
    Ok(vocabulary)
}

/// The scope of a `[feedback]` table: no control character (Unicode `Cc`: line breaks,
/// tabs, and the rest) and at least one non-whitespace character, since a blank owner
/// line would route no one anywhere. ops's `ops-projects` applies the same rule to the
/// same file (`feedback_scope_problem`); change both together.
fn feedback_scope(raw: Option<FeedbackConfig>) -> Result<Option<String>> {
    let Some(table) = raw else {
        return Ok(None);
    };
    if table.scope.chars().any(char::is_control) || table.scope.chars().all(char::is_whitespace) {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: [feedback] scope must be one line of text with no control characters"
        )));
    }
    Ok(Some(table.scope))
}

/// Validates a retirement declaration. The successor is checked for prefix grammar only:
/// whether it is registered is `tasks retire`'s question, asked once, so a host without
/// the successor still reads the table. `tasks retire` calls this before it writes, so it
/// never writes a table the next command would refuse to read.
pub fn validate_retirement(r: &Retirement) -> Result<()> {
    let bad = |what: String| Err(Error::Config(format!("{CONFIG_REL}: [retired] {what}")));
    if !is_iso_date(&r.date) {
        return bad("date must be YYYY-MM-DD".into());
    }
    if r.reason.chars().any(char::is_control) || r.reason.chars().all(char::is_whitespace) {
        return bad("reason must be one line of text with no control characters".into());
    }
    if let Some(successor) = &r.successor
        && !is_valid_prefix(successor)
    {
        return bad(format!("successor {successor:?} is not a prefix"));
    }
    Ok(())
}

/// `YYYY-MM-DD` naming a real calendar day from year 1: digits only, so no sign.
pub(crate) fn is_iso_date(text: &str) -> bool {
    let b = text.as_bytes();
    let digits = b
        .iter()
        .enumerate()
        .all(|(i, byte)| i == 4 || i == 7 || byte.is_ascii_digit());
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !digits || &text[0..4] == "0000" {
        return false;
    }
    let (Ok(y), Ok(m), Ok(d)) = (
        text[0..4].parse::<i32>(),
        text[5..7].parse::<u8>(),
        text[8..10].parse::<u8>(),
    ) else {
        return false;
    };
    time::Month::try_from(m).is_ok_and(|m| time::Date::from_calendar_date(y, m, d).is_ok())
}

fn retirement(raw: Option<RetiredConfig>) -> Result<Option<Retirement>> {
    let Some(table) = raw else {
        return Ok(None);
    };
    let r = Retirement {
        date: table.date,
        successor: table.successor,
        reason: table.reason,
    };
    validate_retirement(&r)?;
    Ok(Some(r))
}

/// Normalizes a configured doc root: one trailing slash is dropped; anything that is not a
/// plain relative path (`a/b`, no `.`/`..`/empty segments) is a config error.
fn doc_root(key: &str, raw: &str) -> Result<String> {
    let dir = raw.strip_suffix('/').unwrap_or(raw);
    let normalized = !dir.is_empty()
        && dir
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..");
    if !normalized || dir.split('/').next().unwrap_or_default().contains(':') {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: {key} entry {raw:?} must be a normalized relative path with no colon in its first segment"
        )));
    }
    Ok(dir.to_string())
}

fn doc_roots(key: &str, configured: Option<Vec<String>>, defaults: &[&str]) -> Result<Vec<String>> {
    let Some(configured) = configured else {
        return Ok(defaults.iter().map(|dir| dir.to_string()).collect());
    };
    if configured.is_empty() {
        return Err(Error::Config(format!(
            "{CONFIG_REL}: {key} must list at least one directory"
        )));
    }
    configured.iter().map(|raw| doc_root(key, raw)).collect()
}

/// The start path a command opens from (`-C`, or `where PATH`), canonical. Shared by
/// every command that resolves one (`locate`, `where`, `init`, `attachments`). A start that
/// does not exist (`NotFound`: removed, under a removed ancestor, a dangling symlink) is
/// `checkout_missing` naming it; ENOTDIR, ELOOP, EACCES and every other failure are not
/// absence and stay `io`. Every local lookup resolves its start here, so the kind means
/// the same wherever it comes from.
pub fn canonical_start(start: &Path) -> Result<PathBuf> {
    if start.is_relative() {
        // Resolved against the current directory: when that is gone, it is what is missing.
        current_start()?;
    }
    start
        .canonicalize()
        .map_err(|error| missing_start(error, || format!("{} does not exist", start.display())))
}

/// The current directory as the start path when no `-C` is given; one deleted out from
/// under the process is `checkout_missing`, named by what the kernel still records.
pub fn current_start() -> Result<PathBuf> {
    std::env::current_dir().map_err(|error| {
        missing_start(error, || match std::fs::read_link("/proc/self/cwd") {
            Ok(link) => {
                let link = link.to_string_lossy();
                let path = link.strip_suffix(" (deleted)").unwrap_or(&link);
                format!("the current directory {path} no longer exists")
            }
            Err(_) => "the current directory no longer exists".to_string(),
        })
    })
}

fn missing_start(error: std::io::Error, detail: impl FnOnce() -> String) -> Error {
    if error.kind() == std::io::ErrorKind::NotFound {
        Error::CheckoutMissing(detail())
    } else {
        error.into()
    }
}

impl Project {
    /// Where a session working on this project resumes: the code working tree for a
    /// project found through its link, otherwise the root. Claims, parks, and the owner
    /// fallback use it; records are never read from it.
    pub fn resume_root(&self) -> &Path {
        self.worktree.as_deref().unwrap_or(&self.root)
    }

    /// A plain `init` never adopts a detached project's records directory: registering it
    /// as the root would leave the registry and the config disagreeing about where the
    /// project's checkout is. Pairing is `init --records`, run from the checkout.
    pub fn refuse_detached_config(root: &Path) -> Result<()> {
        if !crate::scope::has_config(root)? {
            return Ok(());
        }
        let existing = Self::open(root)?;
        if existing.kind != Kind::Detached {
            return Ok(());
        }
        let records_root = existing.records.parent().unwrap_or(&existing.records);
        Err(Error::Config(format!(
            "{} is the records directory of detached project {}, whose checkout is {}; a \
             plain init does not adopt it: pair it with `tasks init --prefix {} --records {}` \
             run from {}",
            existing.records.display(),
            existing.prefix,
            existing.root.display(),
            existing.prefix,
            records_root.display(),
            existing.root.display()
        )))
    }

    pub fn init(root: &Path, prefix: &str, checkout: Option<&Path>) -> Result<Project> {
        if !is_valid_prefix(prefix) {
            return Err(Error::Config(format!(
                "prefix {prefix:?} must match [a-z][a-z0-9]{{1,7}}"
            )));
        }
        let config = root.join(CONFIG_REL);
        if config.exists() {
            Self::refuse_detached_config(root)?;
            let existing = Self::open(root)?;
            if existing.prefix != prefix {
                return Err(Error::Config(format!(
                    "{} already exists with prefix {:?}",
                    config.display(),
                    existing.prefix
                )));
            }
            if let Some(checkout) = checkout
                && (existing.kind != Kind::Linked || existing.checkout != checkout)
            {
                return Err(Error::Config(format!(
                    "{} already exists as a {} project without this checkout; init does not \
                     relink an existing project: add `[checkout] path = {:?}` by hand",
                    config.display(),
                    existing.kind.as_str(),
                    crate::link::relative_path(&existing.records, checkout)
                        .display()
                        .to_string()
                )));
            }
        }
        std::fs::create_dir_all(root.join("tasks"))?;
        if !config.exists() {
            let text = toml::to_string(&Config {
                prefix: prefix.into(),
                retention_lineage: Vec::new(),
                retention_recovery: None,
                color: None,
                profile: None,
                stage: Some(toml::Value::String("experimental".into())),
                shorthand: Vec::new(),
                identity: None,
                spec_dirs: None,
                plan_dirs: None,
                tags: None,
                feedback: None,
                attachments: None,
                growth: None,
                decay: None,
                needs: None,
                retired: None,
                predecessor: None,
                git: None,
                checkout: checkout
                    .map(|checkout| {
                        let relative = crate::link::relative_path(&root.canonicalize()?, checkout);
                        relative
                            .to_str()
                            .map(|path| CheckoutConfig {
                                path: path.to_string(),
                                kind: None,
                            })
                            .ok_or_else(|| {
                                Error::Config(format!(
                                    "checkout {} is not valid UTF-8",
                                    checkout.display()
                                ))
                            })
                    })
                    .transpose()?,
            })
            .expect("config serializes");
            atomic_write(&config, text.as_bytes())?;
        }
        let project = Self::open(root)?;
        std::fs::create_dir_all(project.records.join(&project.spec_dirs[0]))?;
        std::fs::create_dir_all(project.records.join(&project.plan_dirs[0]))?;
        Ok(project)
    }

    /// The config a detached project's pairing writes, computed without writing anything
    /// (docs/project-operations.md docs/project-operations.md). `records` is the records
    /// directory, canonical or under the canonical records root when it does not exist
    /// yet; `checkout` is the validated code checkout. A new config gets `prefix`,
    /// `[git] commit = true` and `[checkout]` with the path relative to `records` and
    /// `kind = "detached"`. An existing one (a migration, or a second host the sync
    /// delivered it to) keeps its text: a different prefix or another `[checkout]` is
    /// refused, a missing `[checkout]` is added and `[git] commit` is set. The planned
    /// text is never opened as a `Project`: on a first pairing `records` does not exist,
    /// and `[checkout] path` cannot be normalized through it.
    pub fn plan_detached(
        records: &Path,
        prefix: &str,
        checkout: &Path,
        force: bool,
    ) -> Result<DetachedPlan> {
        if !is_valid_prefix(prefix) {
            return Err(Error::Config(format!(
                "prefix {prefix:?} must match [a-z][a-z0-9]{{1,7}}"
            )));
        }
        let config = records.join(CONFIG_REL);
        let relative = crate::link::relative_path(records, checkout);
        let path = relative.to_str().ok_or_else(|| {
            Error::Config(format!(
                "checkout {} is not valid UTF-8",
                checkout.display()
            ))
        })?;
        let mut relocated_from = None;
        let (before, planned) = if config.exists() {
            let existing = Self::open(records)?;
            if existing.prefix != prefix {
                return Err(Error::Config(format!(
                    "{} already exists with prefix {:?}",
                    config.display(),
                    existing.prefix
                )));
            }
            if existing.kind == Kind::Linked {
                return Err(Error::Config(format!(
                    "{} already declares a {} checkout at {}; init does not relink an \
                     existing project",
                    config.display(),
                    existing.kind.as_str(),
                    existing.checkout.display()
                )));
            }
            // Current contract (docs/project-operations.md): a detached config naming another checkout is
            // re-pointed here only when that checkout is gone from this host and the
            // caller asserts the move with `--force`.
            if existing.kind == Kind::Detached && existing.checkout != checkout {
                let declared = &existing.checkout;
                if std::fs::symlink_metadata(declared).is_ok() {
                    return Err(Error::Config(format!(
                        "{} already declares a detached checkout at {}, which still exists \
                         on this host; init does not re-point a project away from an \
                         existing checkout",
                        config.display(),
                        declared.display()
                    )));
                }
                if !force {
                    return Err(Error::Config(format!(
                        "{} declares a detached checkout at {}, which is not on this host; \
                         add `--force` to re-point {prefix} to {}",
                        config.display(),
                        declared.display(),
                        checkout.display()
                    )));
                }
                relocated_from = Some(declared.clone());
            }
            let text = std::fs::read_to_string(&config)?;
            let planned = match relocated_from {
                Some(_) => relocate_config(&text, path)?,
                None => detach_config(&text, path)?,
            };
            (Some(text.into_bytes()), planned)
        } else {
            let text = toml::to_string(&Config {
                prefix: prefix.into(),
                retention_lineage: Vec::new(),
                retention_recovery: None,
                color: None,
                profile: None,
                stage: Some(toml::Value::String("experimental".into())),
                shorthand: Vec::new(),
                identity: None,
                spec_dirs: None,
                plan_dirs: None,
                tags: None,
                feedback: None,
                attachments: None,
                growth: None,
                decay: None,
                needs: None,
                retired: None,
                predecessor: None,
                checkout: Some(CheckoutConfig {
                    path: path.to_string(),
                    kind: Some(Kind::Detached.as_str().into()),
                }),
                git: Some(GitConfig { commit: true }),
            })
            .expect("config serializes");
            (None, text)
        };
        let parsed: Config = toml::from_str(&planned)
            .map_err(|error| Error::Config(format!("{CONFIG_REL}: {error}")))?;
        let (spec_dirs, plan_dirs, commit_records) = doc_layout(&parsed)?;
        let after = (before.as_deref() != Some(planned.as_bytes())).then_some(planned);
        Ok(DetachedPlan {
            config,
            before,
            after,
            relocated_from,
            spec_dir: PathBuf::from(&spec_dirs[0]),
            plan_dir: PathBuf::from(&plan_dirs[0]),
            commit_records,
        })
    }

    /// Opens the project whose `tasks/.config.toml` is under `dir`, the records directory.
    pub fn open(dir: &Path) -> Result<Project> {
        crate::records_sync::route::check_path(dir)?;
        let records = dir.canonicalize()?;
        let text = std::fs::read_to_string(records.join(CONFIG_REL))?;
        let project = Self::from_config(records, &text)?;
        crate::records_sync::route::check_prefix(&project.prefix)?;
        crate::attachments::transaction::recover(&project)?;
        Ok(project)
    }

    /// Historical config metadata must not resolve a checkout path that may have moved.
    pub(crate) fn retention_config(
        text: &str,
    ) -> Result<(String, Kind, Vec<crate::retained::lineage::RenameEdge>)> {
        let config: Config =
            toml::from_str(text).map_err(|e| Error::Config(format!("{CONFIG_REL}: {e}")))?;
        if !is_valid_prefix(&config.prefix) {
            return Err(Error::Config(format!(
                "{CONFIG_REL}: invalid source prefix"
            )));
        }
        let kind = config
            .checkout
            .as_ref()
            .map(checkout_kind)
            .transpose()?
            .unwrap_or(Kind::InTree);
        crate::retained::lineage::validate_shape(&config.prefix, kind, &config.retention_lineage)?;
        Ok((config.prefix, kind, config.retention_lineage))
    }

    /// Parse a configuration snapshot already read from a canonical records directory.
    pub(crate) fn from_config(records: PathBuf, text: &str) -> Result<Project> {
        let config_path = records.join(CONFIG_REL);
        let config: Config = toml::from_str(text)
            .map_err(|error| Error::Config(format!("{}: {error}", config_path.display())))?;
        if !is_valid_prefix(&config.prefix) {
            return Err(Error::Config(format!(
                "{CONFIG_REL}: bad prefix {:?}",
                config.prefix
            )));
        }
        if let Some(predecessor) = &config.predecessor {
            predecessor.validate(&config.prefix)?;
        }
        let (spec_dirs, plan_dirs, commit_records) = doc_layout(&config)?;
        if let Some(profile) = &config.profile {
            crate::needs::validate_name(profile)
                .map_err(|error| Error::Config(format!("{CONFIG_REL}: profile: {error}")))?;
        }
        for shorthand in &config.shorthand {
            crate::format::validate_line("shorthand", shorthand)
                .map_err(|error| Error::Config(format!("{CONFIG_REL}: {error}")))?;
        }
        let (kind, root, checkout) = match checkout_path(&records, config.checkout)? {
            None => (Kind::InTree, records.clone(), records.clone()),
            Some((Kind::Detached, code)) => (Kind::Detached, code.clone(), code),
            Some((kind, code)) => (kind, records.clone(), code),
        };
        crate::retained::lineage::validate_shape(&config.prefix, kind, &config.retention_lineage)
            .map_err(|e| Error::Config(format!("{CONFIG_REL}: {e}")))?;
        if let Some(d) = &config.retention_recovery {
            crate::retained::recovery::validate_shape(&config.prefix, kind, d)?;
            if !config.retention_lineage.is_empty() {
                return Err(Error::Config(
                    "recovery cannot coexist with rename lineage".into(),
                ));
            }
        }
        let tags = crate::tags::Dictionary::load(config.tags, &config_path.display().to_string())?;
        Ok(Project {
            retention_reads: None,
            root,
            records,
            kind,
            checkout,
            worktree: None,
            content: None,
            commit_records,
            prefix: config.prefix,
            retention_lineage: config.retention_lineage,
            retention_recovery: config.retention_recovery,
            profile: config.profile,
            stage: config.stage,
            shorthand: config.shorthand,
            identity: config
                .identity
                .map(crate::catalogue::snapshot::Snapshot::from_config)
                .transpose()?,
            color: config
                .color
                .map(|color| {
                    crate::palette::Rgb::parse_hex(&color).ok_or_else(|| {
                        Error::Config(format!("{CONFIG_REL}: color {color:?} must be #RRGGBB"))
                    })
                })
                .transpose()?,
            spec_dirs,
            plan_dirs,
            tags,
            feedback: feedback_scope(config.feedback)?,
            needs: need_vocabulary(config.needs)?,
            multipart: multipart_config(config.attachments.as_ref())?,
            attachments_store: attachments_store(config.attachments.as_ref())?,
            attachments_max_bytes: attachments_max_bytes(config.attachments)?,
            growth_warn_bytes: match config.growth.and_then(|growth| growth.warn_bytes) {
                Some(0) => {
                    return Err(Error::Config(format!(
                        "{CONFIG_REL}: [growth] warn_bytes must be a positive integer"
                    )));
                }
                limit => limit,
            },
            decay_enabled: config.decay.is_none_or(|decay| decay.enabled),
            retired: retirement(config.retired)?,
            predecessor: config.predecessor,
        })
    }

    /// Validate maturity when a caller needs policy, independently of ordinary reads.
    pub fn declared_stage(&self) -> Result<Option<ProjectStage>> {
        let Some(value) = &self.stage else {
            return Ok(None);
        };
        let stage = match value.as_str() {
            Some("experimental") => ProjectStage::Experimental,
            Some("pre-release") => ProjectStage::PreRelease,
            Some("supported") => ProjectStage::Supported,
            _ => {
                return Err(Error::Config(format!(
                    "{}: stage must be experimental, pre-release or supported",
                    self.records.join(CONFIG_REL).display()
                )));
            }
        };
        Ok(Some(stage))
    }

    /// Checks that a task's `spec`/`plan` links lie under this project's configured roots.
    /// Path shape (normalized, `.md`) is already covered by `validate_task`.
    pub fn validate_docs(&self, task: &Task) -> Result<()> {
        if let Some(spec) = &task.spec {
            validate_doc_path("spec", &self.spec_dirs, spec)?;
        }
        if let Some(plan) = &task.plan {
            validate_doc_path("plan", &self.plan_dirs, plan)?;
        }
        Ok(())
    }

    /// The project a command run in `start` opens (docs/project-operations.md). 1. The
    /// nearest `tasks/.config.toml` at or above it, as always; the registry is read on
    /// every hit, since an in-tree config whose prefix `[records]` pairs elsewhere is
    /// `records_moved`. 2. On a miss inside a git repository, the detached project
    /// registered at its main checkout. 3. Else the registered project whose `[checkout]`
    /// is that main checkout (docs/project-operations.md). A miss outside git stays
    /// `no_project` whatever state the registry is in; a missing registry is empty and a
    /// malformed one is an error.
    pub fn locate(start: &Path) -> Result<Project> {
        Self::locate_with_loader(start, Registry::load, false)
    }

    /// `locate` against a `Registry` the caller has already loaded.
    pub fn locate_with(registry: &Registry, start: &Path) -> Result<Project> {
        Self::locate_with_loader(start, || Ok(registry), false)
    }

    pub(crate) fn locate_for_check(start: &Path) -> Result<Project> {
        Self::locate_with_loader(start, Registry::load, true)
    }

    fn locate_with_loader<R: std::borrow::Borrow<Registry>>(
        start: &Path,
        load: impl FnOnce() -> Result<R>,
        checking: bool,
    ) -> Result<Project> {
        crate::records_sync::route::check_checkout(start)?;
        let start = canonical_start(start)?;
        let mut directory = Some(start.as_path());
        while let Some(path) = directory {
            if path.join(CONFIG_REL).is_file() {
                let project = Self::open(path)?;
                crate::link::refuse_moved(load()?.borrow(), &project)?;
                return Ok(project);
            }
            directory = path.parent();
        }
        let tree = match crate::link::GitTree::of(&start) {
            Err(Error::EmptyGitMarker { marker, detail }) => {
                return Err(Error::NoProjectEmptyGit {
                    dir: start,
                    marker,
                    detail,
                });
            }
            tree => tree?,
        };
        if let Some(tree) = tree {
            let registry = load()?;
            let locate = if checking {
                crate::link::project_of_tree_for_check
            } else {
                crate::link::project_of_tree
            };
            if let Some(project) = locate(registry.borrow(), &tree)? {
                return Ok(project);
            }
        }
        Err(Error::NoProject(start))
    }

    pub fn growth_warn_bytes(&self) -> u64 {
        self.growth_warn_bytes
            .unwrap_or_else(|| (self.attachments_max_bytes / 4).clamp(1, 65536))
    }

    /// The directory records content is read from: `content` when set, else `records`.
    pub(crate) fn content_root(&self) -> &Path {
        self.content.as_deref().unwrap_or(&self.records)
    }

    pub fn tasks_dir(&self) -> PathBuf {
        self.content_root().join("tasks")
    }

    /// A path under the records directory, such as a spec, plan or `--ref` document.
    pub fn doc_path(&self, rel: &str) -> PathBuf {
        self.content_root().join(rel)
    }

    pub fn task_path(&self, id: &TaskId) -> PathBuf {
        self.tasks_dir().join(format!("{id}.md"))
    }

    pub fn read_raw(&self, id: &TaskId) -> Result<String> {
        let path = self.task_path(id);
        if !path.is_file() {
            return Err(Error::TaskNotFound(id.to_string()));
        }
        let raw = std::fs::read(path)?;
        crate::history::record_metadata_read(raw.len());
        String::from_utf8(raw)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e).into())
    }

    pub fn read_archive(
        &self,
        id: &TaskId,
        archive: &crate::history::ArchiveDescriptor,
    ) -> Result<Vec<u8>> {
        crate::history::read_archive_at(
            self.content_root(),
            id,
            archive,
            self.attachments_max_bytes,
        )
    }

    pub(crate) fn physical_for_save(&self, task: &Task) -> Result<crate::format::PhysicalTask> {
        crate::history::physical_for_save(task, |archive| self.read_archive(&task.id, archive))
    }

    /// Inspect a record's envelope and raw bytes read-only without reserializing.
    #[allow(dead_code)]
    pub fn inspect_envelope(&self, id: &TaskId) -> Result<crate::entries::RecordEnvelope> {
        let raw = self.read_raw(id)?;
        let file = format!("tasks/{id}.md");
        let envelope = crate::entries::inspect_envelope(&raw, &file)?;
        if let crate::entries::RecordEnvelope::Future(ref future) = envelope {
            if future.id != *id {
                return Err(Error::Parse {
                    file,
                    detail: format!("id field is {}", future.id),
                });
            }
            if future.id.prefix != self.prefix {
                return Err(Error::Parse {
                    file,
                    detail: format!(
                        "prefix {:?} does not match project prefix {:?}",
                        future.id.prefix, self.prefix
                    ),
                });
            }
        }
        Ok(envelope)
    }

    pub fn read_task(&self, id: &TaskId) -> Result<Task> {
        self.read_task_with_raw(id).map(|(task, _)| task)
    }

    pub fn read_task_with_raw(&self, id: &TaskId) -> Result<(Task, String)> {
        let raw = self.read_raw(id)?;
        let file = format!("tasks/{id}.md");
        match crate::entries::inspect_envelope(&raw, &file)? {
            crate::entries::RecordEnvelope::Future(future) => {
                self.check_future_identity(id, &file, &future)?;
                Err(future.refusal())
            }
            crate::entries::RecordEnvelope::Format1
            | crate::entries::RecordEnvelope::Current(_) => {
                let task = self.decode_supported(id, &file, &raw)?;
                Ok((task, raw))
            }
        }
    }

    /// An intact future-format envelope must still belong to this file and project.
    fn check_future_identity(
        &self,
        id: &TaskId,
        file: &str,
        future: &crate::entries::FutureRecord,
    ) -> Result<()> {
        if future.id != *id {
            return Err(Error::Parse {
                file: file.to_string(),
                detail: format!("id field is {}", future.id),
            });
        }
        if future.id.prefix != self.prefix {
            return Err(Error::Parse {
                file: file.to_string(),
                detail: format!(
                    "prefix {:?} does not match project prefix {:?}",
                    future.id.prefix, self.prefix
                ),
            });
        }
        Ok(())
    }

    /// Decode and validate a record whose envelope is already known to be a supported
    /// format, from bytes the caller has read.
    fn decode_supported(&self, id: &TaskId, file: &str, raw: &str) -> Result<Task> {
        let physical = parse_physical(raw, file)?;
        if physical.id() != id {
            return Err(Error::Parse {
                file: file.to_string(),
                detail: format!("id field is {}", physical.id()),
            });
        }
        let task =
            crate::history::load_logical(physical, |archive| self.read_archive(id, archive))?;
        self.validate_move_source(&task)
            .map_err(|error| Error::Parse {
                file: file.to_string(),
                detail: error.to_string(),
            })?;
        self.validate_docs(&task).map_err(|error| Error::Parse {
            file: file.to_string(),
            detail: error.to_string(),
        })?;
        if task.id.prefix != self.prefix {
            return Err(Error::Parse {
                file: file.to_string(),
                detail: format!(
                    "prefix {:?} does not match project prefix {:?}",
                    task.id.prefix, self.prefix
                ),
            });
        }
        Ok(task)
    }

    pub(crate) fn task_files(&self) -> Result<Vec<TaskId>> {
        let mut ids = Vec::new();
        for entry in std::fs::read_dir(self.tasks_dir())? {
            let path = entry?.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            if stem.starts_with('.') {
                continue;
            }
            ids.push(TaskId::parse(stem).map_err(|_| Error::Parse {
                file: format!("tasks/{name}"),
                detail: "filename is not a valid task id".into(),
            })?);
        }
        ids.sort();
        Ok(ids)
    }

    /// A forced leaf needs only proof that no local record names it as parent.
    /// Keep logical history, other fields and foreign prerequisites out of that read.
    pub(crate) fn has_declared_child(&self, id: &TaskId, registry: &Registry) -> Result<bool> {
        let canonical = registry.canonical_id(id);
        for key in self.task_files()? {
            let raw = self.read_raw(&key)?;
            let parent = crate::format::declared_parent(&raw, &format!("tasks/{key}.md"))?;
            if parent.is_some_and(|p| registry.canonical_id(&p) == canonical) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Digest the direct-child records from the same project scan used by show.
    /// Callers doing a checked write hold the project mutation lock.
    pub(crate) fn children_revision(&self, id: &TaskId, registry: &Registry) -> Result<String> {
        use sha2::{Digest, Sha256};

        let id = registry.canonical_id(id);
        let mut lines = Vec::new();
        for child_id in self.task_files()? {
            let (child, raw) = self.read_task_with_raw(&child_id)?;
            if crate::hierarchy::is_direct_child(&child, &id, registry) {
                let canonical = registry.canonical_id(&child.id);
                let revision = crate::multipart::content::sha256_hex(raw.as_bytes());
                lines.push(format!("{canonical} {revision}\n"));
            }
        }
        lines.sort_unstable();
        let mut digest = Sha256::new();
        for line in lines {
            digest.update(line.as_bytes());
        }
        Ok(format!("{:x}", digest.finalize()))
    }

    pub fn scan(&self) -> Result<Vec<Task>> {
        self.task_files()?
            .into_iter()
            .map(|id| self.read_task(&id))
            .collect()
    }

    /// Mixed-version collection scan: keeps supported format 1/2 records, records intact
    /// future-format envelopes separately without modifying them, and still fails hard on
    /// malformed envelopes or malformed supported records.
    pub fn scan_mixed(&self) -> Result<MixedScan> {
        let mut tasks = Vec::new();
        let mut unsupported = Vec::new();
        for id in self.task_files()? {
            let raw = self.read_raw(&id)?;
            let file = format!("tasks/{id}.md");
            match crate::entries::inspect_envelope(&raw, &file)? {
                crate::entries::RecordEnvelope::Future(future) => {
                    self.check_future_identity(&id, &file, &future)?;
                    unsupported.push(future);
                }
                crate::entries::RecordEnvelope::Format1
                | crate::entries::RecordEnvelope::Current(_) => {
                    tasks.push(self.decode_supported(&id, &file, &raw)?);
                }
            }
        }
        Ok(MixedScan { tasks, unsupported })
    }

    pub fn scan_audit_with_raw(&self) -> AuditScan {
        let mut records = Vec::new();
        let mut unsupported = Vec::new();
        let mut errors = Vec::new();
        let entries = match std::fs::read_dir(self.tasks_dir()) {
            Ok(entries) => entries,
            Err(error) => {
                return AuditScan {
                    records,
                    unsupported,
                    errors: vec![error.into()],
                };
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    errors.push(error.into());
                    continue;
                }
            };
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            if stem.starts_with('.') {
                continue;
            }
            match TaskId::parse(stem) {
                Ok(id) => {
                    let file = format!("tasks/{id}.md");
                    let raw = match self.read_raw(&id) {
                        Ok(raw) => raw,
                        Err(error) => {
                            errors.push(error);
                            continue;
                        }
                    };
                    match crate::entries::inspect_envelope(&raw, &file) {
                        Ok(crate::entries::RecordEnvelope::Future(future)) => {
                            if future.id != id {
                                errors.push(Error::Parse {
                                    file,
                                    detail: format!("id field is {}", future.id),
                                });
                            } else if future.id.prefix != self.prefix {
                                errors.push(Error::Parse {
                                    file,
                                    detail: format!(
                                        "prefix {:?} does not match project prefix {:?}",
                                        future.id.prefix, self.prefix
                                    ),
                                });
                            } else {
                                unsupported.push(future);
                            }
                        }
                        Ok(
                            crate::entries::RecordEnvelope::Format1
                            | crate::entries::RecordEnvelope::Current(_),
                        ) => match self.read_task_with_raw(&id) {
                            Ok(task) => records.push(task),
                            Err(error) => errors.push(error),
                        },
                        Err(error) => errors.push(error),
                    }
                }
                Err(_) => errors.push(Error::Parse {
                    file: format!("tasks/{name}"),
                    detail: "filename is not a valid task id".into(),
                }),
            }
        }
        records.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));
        unsupported.sort_by(|left, right| left.id.cmp(&right.id));
        AuditScan {
            records,
            unsupported,
            errors,
        }
    }

    pub fn scan_lenient(&self) -> (Vec<Task>, Vec<Error>) {
        let (records, errors) = self.scan_lenient_with_raw();
        (records.into_iter().map(|(task, _)| task).collect(), errors)
    }

    pub fn scan_lenient_with_raw(&self) -> (Vec<(Task, String)>, Vec<Error>) {
        let mut tasks = Vec::new();
        let mut errors = Vec::new();
        let entries = match std::fs::read_dir(self.tasks_dir()) {
            Ok(entries) => entries,
            Err(error) => return (tasks, vec![error.into()]),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    errors.push(error.into());
                    continue;
                }
            };
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".md") else {
                continue;
            };
            if stem.starts_with('.') {
                continue;
            }
            match TaskId::parse(stem) {
                Ok(id) => match self.read_task_with_raw(&id) {
                    Ok(task) => tasks.push(task),
                    Err(error) => errors.push(error),
                },
                Err(_) => errors.push(Error::Parse {
                    file: format!("tasks/{name}"),
                    detail: "filename is not a valid task id".into(),
                }),
            }
        }
        tasks.sort_by(|(left, _), (right, _)| left.id.cmp(&right.id));
        (tasks, errors)
    }

    fn validate_move_source(&self, task: &Task) -> Result<()> {
        if let Some(from) = &task.moved_from
            && from.prefix == task.id.prefix
            && !self.is_reserved_suffix(&from.hex)
        {
            return Err(Error::Validation(format!(
                "{} moved_from {from} is in the same project and is not a reserved predecessor suffix",
                task.id
            )));
        }
        Ok(())
    }

    pub(crate) fn validate_invariants(&self, registry: &Registry, task: &Task) -> Result<()> {
        self.validate_invariants_among(registry, task, &[])
    }

    pub(crate) fn validate_invariants_among(
        &self,
        registry: &Registry,
        task: &Task,
        projected: &[Task],
    ) -> Result<()> {
        self.validate_move_source(task)?;
        if task.status == Status::Moved && !task.related.is_empty() {
            return Err(Error::Validation(format!(
                "{} is a tombstone and cannot carry related",
                task.id
            )));
        }
        crate::review::validate(task)?;
        crate::defer::validate(task)?;
        crate::hierarchy::validate_parent_among(self, registry, task, projected)?;
        crate::hierarchy::validate_lanes_among(self, registry, task, projected)?;
        crate::hierarchy::validate_periodic(self, registry, task)?;
        crate::hierarchy::validate_defer(self, registry, task)
    }

    pub fn write_task(&self, registry: &Registry, task: &Task) -> Result<()> {
        self.write_task_guarded(registry, task, || Ok(()))
    }

    pub(crate) fn write_task_guarded(
        &self,
        registry: &Registry,
        task: &Task,
        before_write: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.write_task_permitted(
            registry,
            task,
            before_write,
            crate::retained::publish::WritePermission::Ordinary,
        )
    }

    pub(crate) fn write_task_permitted(
        &self,
        registry: &Registry,
        task: &Task,
        before_write: impl FnOnce() -> Result<()>,
        permission: crate::retained::publish::WritePermission,
    ) -> Result<()> {
        if self.task_path(&task.id).exists() {
            let old = self.read_task(&task.id)?;
            crate::retained::publish::check_write(self, registry, &old, task, permission)?;
        }

        self.validate_invariants(registry, task)?;
        crate::migrating::freeze::check_stored(registry, self, task)?;
        let path = self.task_path(&task.id);
        let raw = serialize_physical(&self.physical_for_save(task)?);
        before_write()?;
        atomic_write(&path, raw.as_bytes())?;
        self.record_task_written(task);
        Ok(())
    }

    pub(crate) fn write_validated_task(&self, registry: &Registry, task: &Task) -> Result<()> {
        self.write_validated_task_permitted(
            registry,
            task,
            || Ok(()),
            crate::retained::publish::WritePermission::Ordinary,
        )
    }

    pub(crate) fn write_validated_task_permitted(
        &self,
        registry: &Registry,
        task: &Task,
        before_write: impl FnOnce() -> Result<()>,
        permission: crate::retained::publish::WritePermission,
    ) -> Result<()> {
        self.publish_validated_task(registry, task, permission, |path, raw| {
            before_write()?;
            atomic_write(path, raw)
        })
    }

    pub(crate) fn publish_validated_task(
        &self,
        registry: &Registry,
        task: &Task,
        permission: crate::retained::publish::WritePermission,
        publish: impl FnOnce(&Path, &[u8]) -> Result<()>,
    ) -> Result<()> {
        if self.task_path(&task.id).exists() {
            let old = self.read_task(&task.id)?;
            crate::retained::publish::check_write(self, registry, &old, task, permission)?;
        }

        let path = self.task_path(&task.id);
        let raw = serialize_physical(&self.physical_for_save(task)?);
        publish(&path, raw.as_bytes())?;
        self.record_task_written(task);
        Ok(())
    }

    // A recovered record may depend on segment files that an earlier command never committed.
    pub(crate) fn record_task_written(&self, task: &Task) {
        crate::written::record(&self.records, &self.task_path(&task.id));
        for archive in &task.note_archives {
            crate::written::record(
                &self.records,
                &crate::attachments::task_dir(self, &task.id).join(archive.file_name()),
            );
        }
    }

    fn git(&self, args: &[&str]) -> std::io::Result<std::process::Output> {
        crate::retained::test_observer::git_start("project", &self.records, args)
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        crate::git::at(&self.records).args(args).output()
    }

    /// git's own repository discovery from this project's root, canonicalized. `None` in
    /// exactly two documented cases: git itself says the root is not inside a repository,
    /// or there is no git executable. Any other git failure (permissions, a corrupt index,
    /// an unexpected exit) is an `io` error, not a skip.
    ///
    /// A repository whose HEAD is unreadable is reported by git as "not a git repository"
    /// and is treated the same way, since distinguishing the two would mean reimplementing
    /// discovery. `LC_ALL=C` pins git's messages to English so that the one string match
    /// is stable.
    fn git_toplevel(&self) -> Result<Option<PathBuf>> {
        match self.git(&["rev-parse", "--show-toplevel"]) {
            Ok(output) if output.status.success() => {
                let line = output.stdout.strip_suffix(b"\n").unwrap_or(&output.stdout);
                let path = crate::link::path_from_git(line);
                Ok(Some(path.canonicalize().unwrap_or(path)))
            }
            Ok(output) => {
                let stderr = String::from_utf8_lossy(&output.stderr);
                if stderr.contains("not a git repository") {
                    return Ok(None);
                }
                Err(Error::Io(format!(
                    "git rev-parse in {} failed ({}): {}",
                    self.records.display(),
                    output.status,
                    stderr.trim()
                )))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether this checkout is a linked worktree whose HEAD already holds `relative` (a
    /// path under the project root): the record was committed before the branch was made.
    /// `false` in the main worktree and outside git.
    pub fn linked_worktree_head_has(&self, relative: &str) -> Result<bool> {
        let Some(tree) = crate::link::GitTree::of(&self.records)? else {
            return Ok(false);
        };
        if tree.git_dir == tree.common {
            return Ok(false);
        }
        // Without --full-tree, ls-tree reads paths relative to the current directory.
        let output = self.git(&["ls-tree", "--name-only", "HEAD", "--", relative])?;
        if !output.status.success() {
            return Err(Error::Io(format!(
                "git ls-tree in {} failed ({}): {}",
                self.records.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(!output.stdout.is_empty())
    }

    pub fn worktree_count(&self) -> Result<Option<usize>> {
        if self.git_toplevel()?.is_none() {
            return Ok(None);
        }
        let output = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        if !output.status.success() {
            return Err(Error::Io(format!(
                "git worktree list in {} failed: {}",
                self.records.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(Some(
            output
                .stdout
                .split(|byte| *byte == 0)
                .filter(|field| field.starts_with(b"worktree "))
                .count(),
        ))
    }

    /// This project's root in every checkout: each linked worktree's, in git's order with
    /// the main one first, or this root alone outside git. A worktree missing from disk
    /// keeps its listed path, so reading it fails rather than skipping it.
    pub fn checkout_roots(&self) -> Result<Vec<PathBuf>> {
        Ok(self
            .worktree_roots()?
            .unwrap_or_else(|| vec![self.records.clone()]))
    }

    /// This project's root in every worktree of the repository, in git's order, so the
    /// main worktree comes first; this checkout is included. `None` in the two cases
    /// `git_toplevel` documents.
    fn worktree_roots(&self) -> Result<Option<Vec<PathBuf>>> {
        Ok(self
            .worktree_records()?
            .map(|records| records.into_iter().map(|record| record.root).collect()))
    }

    /// Why `root`, one of `checkout_roots`, has no `tasks/` on disk, phrased as what to do:
    /// its worktree is gone (locked, so `git worktree prune` skips it until unlocked, or
    /// prunable), or the worktree is there at a commit without this project's records.
    /// `None` when git lists no worktree with that root.
    pub fn missing_checkout_advice(&self, root: &Path) -> Result<Option<String>> {
        let Some(records) = self.worktree_records()? else {
            return Ok(None);
        };
        let Some(record) = records.into_iter().find(|record| record.root == root) else {
            return Ok(None);
        };
        let at = self.records.display();
        let worktree = record.worktree.display();
        Ok(Some(if record.worktree.exists() {
            let records = root.join("tasks");
            format!(
                "worktree {worktree} has no {} at its commit; remove that worktree or check \
                 out a commit that has the project there, then retry",
                records
                    .strip_prefix(&record.worktree)
                    .unwrap_or(&records)
                    .display()
            )
        } else if record.locked {
            format!(
                "git lists worktree {worktree} but it is gone, and it is locked; run \
                 `git worktree unlock {worktree}` and `git worktree prune` in {at}, then retry"
            )
        } else {
            format!(
                "git lists worktree {worktree} but it is gone; run `git worktree prune` in \
                 {at}, then retry"
            )
        }))
    }

    fn worktree_records(&self) -> Result<Option<Vec<WorktreeRecord>>> {
        let Some(toplevel) = self.git_toplevel()? else {
            return Ok(None);
        };
        // A nested project sits at the same offset below the top level in every worktree.
        let Ok(offset) = self.records.strip_prefix(&toplevel) else {
            return Err(Error::Io(format!(
                "git reports {} as the top level, which does not contain {}",
                toplevel.display(),
                self.records.display()
            )));
        };
        let listed = self.git(&["worktree", "list", "--porcelain", "-z"])?;
        if !listed.status.success() {
            return Err(Error::Io(format!(
                "git worktree list in {} failed ({}): {}",
                self.records.display(),
                listed.status,
                String::from_utf8_lossy(&listed.stderr).trim()
            )));
        }
        // porcelain with -z: NUL-terminated fields, paths verbatim (no quoting of spaces or
        // non-ASCII). Every record opens with a `worktree <path>` field; of the rest, only
        // `locked` (bare or with a reason) is ours to read.
        let stdout = String::from_utf8_lossy(&listed.stdout);
        let mut records: Vec<WorktreeRecord> = Vec::new();
        for field in stdout.split('\0') {
            if let Some(listed) = field.strip_prefix("worktree ") {
                let listed = PathBuf::from(listed);
                // A worktree git still lists but that is no longer on disk canonicalizes
                // to nothing; leave the path as given and let a read below it find nothing.
                let worktree = listed.canonicalize().unwrap_or(listed);
                // `join` on an empty offset would leave a trailing separator on the path
                // that goes into every warning.
                let root = if offset.as_os_str().is_empty() {
                    worktree.clone()
                } else {
                    worktree.join(offset)
                };
                records.push(WorktreeRecord {
                    root,
                    worktree,
                    locked: false,
                });
            } else if (field == "locked" || field.starts_with("locked "))
                && let Some(record) = records.last_mut()
            {
                record.locked = true;
            }
        }
        Ok(Some(records))
    }

    /// This project's root in the repository's main worktree, when this checkout is a
    /// linked worktree of it. `None` in the main worktree itself and in the two cases
    /// `git_toplevel` documents.
    pub fn main_checkout_root(&self) -> Result<Option<PathBuf>> {
        let Some(roots) = self.worktree_roots()? else {
            return Ok(None);
        };
        Ok(roots
            .into_iter()
            .next()
            .filter(|main| *main != self.records))
    }

    /// This record as it stands in every *other* worktree of the repository. `None` in the
    /// two cases `git_toplevel` documents.
    ///
    /// A worktree holding no copy of the record is absent from the result: it branched
    /// before the task existed and has nothing to say. A worktree whose copy cannot be read
    /// or parsed is reported rather than dropped, because a copy we cannot compare is not a
    /// copy we know to agree.
    pub fn sibling_task_copies(&self, id: &TaskId) -> Result<Option<Vec<SiblingCopy>>> {
        let Some(roots) = self.worktree_roots()? else {
            return Ok(None);
        };
        let file = format!("tasks/{id}.md");
        let mut copies = Vec::new();
        for root in roots {
            if root == self.records {
                continue;
            }
            let raw = match std::fs::read_to_string(root.join(&file)) {
                Ok(raw) => raw,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    copies.push(SiblingCopy::Unreadable {
                        root,
                        detail: error.to_string(),
                    });
                    continue;
                }
            };
            match parse_physical(&raw, &file) {
                Ok(task) => copies.push(SiblingCopy::Found {
                    root,
                    updated: task.updated().to_string(),
                    raw,
                }),
                Err(error) => copies.push(SiblingCopy::Unreadable {
                    root,
                    detail: error.to_string(),
                }),
            }
        }
        Ok(Some(copies))
    }

    /// Project-relative (`self.records`-relative) dirty and optionally gitignored paths
    /// under `pathspecs` (each relative to `self.records`), or `None` in the two cases
    /// `git_toplevel` documents. Filters `.tmp` and `.edit.md` scratch files out of `dirty`.
    pub(crate) fn status_paths(
        &self,
        pathspecs: &[&str],
        include_ignored: bool,
    ) -> Result<Option<StatusPaths>> {
        let Some(toplevel) = self.git_toplevel()? else {
            return Ok(None);
        };
        let mut args = vec![
            "-c",
            "core.quotePath=false",
            "--literal-pathspecs",
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            // Commit scopes need both deletions and additions, including staged renames.
            "--no-renames",
        ];
        if include_ignored {
            args.push("--ignored=matching");
        }
        args.push("--");
        args.extend_from_slice(pathspecs);
        let output = self.git(&args)?;
        if !output.status.success() {
            return Err(Error::Io(format!(
                "git status in {} failed ({}): {}",
                self.records.display(),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        // porcelain v1 with -z: NUL-terminated records, paths verbatim (no quoting of
        // spaces or non-ASCII), and a rename or copy record carries the new path in the
        // record and the old path as the next NUL-terminated field. Paths are relative to
        // the repository top level, which is not the project root for a nested project.
        let mut dirty = Vec::new();
        let mut ignored = Vec::new();
        let canonical_records = self.records.canonicalize().ok();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut fields = stdout.split('\0').filter(|field| !field.is_empty());
        while let Some(record) = fields.next() {
            let (status, repo_relative) = record.split_at(3.min(record.len()));
            if status.starts_with(['R', 'C']) {
                fields.next(); // the source path of the rename or copy
            }
            let absolute = toplevel.join(repo_relative); // bound first: strip_prefix borrows it
            let relative = match absolute.strip_prefix(&self.records).or_else(|_| {
                canonical_records
                    .as_deref()
                    .ok_or(())
                    .and_then(|canon| absolute.strip_prefix(canon).map_err(|_| ()))
            }) {
                Ok(rel) => rel,
                Err(()) => {
                    return Err(Error::Io(format!(
                        "git status reported {repo_relative:?}, which is not under {}",
                        self.records.display()
                    )));
                }
            };
            let rel_str = relative.display().to_string();
            if status == "!! " {
                ignored.push(rel_str);
                continue;
            }
            let name = relative
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if name.ends_with(".tmp") || name.ends_with(".edit.md") {
                continue; // transient files of an in-flight write or edit
            }
            dirty.push(rel_str);
        }
        Ok(Some(StatusPaths { dirty, ignored }))
    }

    /// Project-relative paths of changed or untracked files under tasks/, or `None` in the
    /// two cases `git_toplevel` documents.
    pub fn uncommitted_task_files(&self) -> Result<Option<Vec<String>>> {
        Ok(self.status_paths(&["tasks/"], false)?.map(|s| s.dirty))
    }

    pub(crate) fn lock_record_commit(&self) -> Result<Option<crate::record_commit::CommitLock>> {
        if !self.commit_records {
            return Ok(None);
        }
        crate::record_commit::try_lock(&self.records).map_err(Error::Io)
    }

    /// Tries the task's id first, then redraws on collision. The preparation and result
    /// belong to a single candidate and are kept only if its file is created exclusively.
    pub(crate) fn create_task<T>(
        &self,
        registry: &Registry,
        task: &mut Task,
        prepare: impl FnMut(&mut Task) -> Result<T>,
    ) -> Result<(T, Option<crate::record_commit::CommitLock>)> {
        self.create_task_with(registry, task, || fastrand::u32(..0x100_0000), prepare)
    }

    fn create_task_with<T>(
        &self,
        registry: &Registry,
        task: &mut Task,
        mut candidate: impl FnMut() -> u32,
        mut prepare: impl FnMut(&mut Task) -> Result<T>,
    ) -> Result<(T, Option<crate::record_commit::CommitLock>)> {
        let retries = std::iter::repeat_with(|| TaskId {
            prefix: self.prefix.clone(),
            hex: format!("{:06x}", candidate()),
        });
        for id in std::iter::once(task.id.clone()).chain(retries).take(16) {
            if self.is_reserved_suffix(&id.hex) || self.task_path(&id).exists() {
                continue;
            }
            let mut draft = task.clone();
            draft.id = id;
            let result = prepare(&mut draft)?;
            self.validate_invariants(registry, &draft)?;
            // A new record has nothing to restore.
            crate::migrating::freeze::check_write(registry, self, None, &draft)?;
            let raw = serialize_physical(&self.physical_for_save(&draft)?);
            let commit_lock = self.lock_record_commit()?;
            let linked = self.create_task_file(&draft, &raw);
            match linked {
                Ok(()) => {
                    *task = draft;
                    return Ok((result, commit_lock));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        Err(Error::Validation(
            "could not allocate a free id after 16 attempts".into(),
        ))
    }

    /// Create the journal's reserved id exclusively; never redraw it on a collision.
    pub fn create_task_exact(&self, registry: &Registry, task: &Task) -> Result<()> {
        if self.is_reserved_suffix(&task.id.hex) {
            return Err(Error::Validation(format!(
                "{} is reserved by predecessor {:?}",
                task.id,
                self.predecessor.as_ref().unwrap().prefix
            )));
        }
        crate::format::validate_task(task)?;
        self.validate_docs(task)?;
        crate::needs::require_declared(&self.needs, &task.needs)?;
        self.validate_invariants(registry, task)?;
        let raw = serialize_physical(&self.physical_for_save(task)?);
        for _ in 0..16 {
            let temp = self.tasks_dir().join(format!(
                ".{}.{:06x}.new.tmp",
                task.id,
                fastrand::u32(..0x100_0000)
            ));
            let file = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            };
            return match self.publish_task_file(task, &raw, file, &temp) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    Err(Error::Validation(format!("{} already exists", task.id)))
                }
                Err(error) => Err(error.into()),
            };
        }
        Err(Error::Io(format!(
            "could not allocate a creation temp for {} after 16 attempts",
            task.id
        )))
    }

    fn create_task_file(&self, task: &Task, raw: &str) -> std::io::Result<()> {
        let path = self.task_path(&task.id);
        let temp = path.with_file_name(format!(".{}.new.tmp", task.id));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        self.publish_task_file(task, raw, file, &temp)
    }

    fn publish_task_file(
        &self,
        task: &Task,
        raw: &str,
        mut file: std::fs::File,
        temp: &Path,
    ) -> std::io::Result<()> {
        if let Err(error) = file.write_all(raw.as_bytes()) {
            drop(file);
            let _ = std::fs::remove_file(temp);
            return Err(error);
        }
        drop(file);
        let linked = std::fs::hard_link(temp, self.task_path(&task.id));
        if linked.is_ok() {
            self.record_task_written(task);
        }
        let _ = std::fs::remove_file(temp);
        linked
    }

    pub fn is_reserved_suffix(&self, hex: &str) -> bool {
        self.predecessor
            .as_ref()
            .is_some_and(|pred| pred.suffixes.contains(hex))
    }

    pub fn new_id(&self) -> Result<TaskId> {
        self.new_id_with(|| fastrand::u32(..0x100_0000))
    }

    fn new_id_with(&self, mut candidate: impl FnMut() -> u32) -> Result<TaskId> {
        for _ in 0..16 {
            let id = TaskId {
                prefix: self.prefix.clone(),
                hex: format!("{:06x}", candidate()),
            };
            if !self.is_reserved_suffix(&id.hex) && !self.task_path(&id).exists() {
                return Ok(id);
            }
        }
        Err(Error::Validation(
            "could not allocate a free id after 16 attempts".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_mixed_reads_each_record_once() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut total = 0u64;
        for _ in 0..3 {
            let mut task = sample(&p);
            p.create_task_with(&registry, &mut task, || 7, |_| Ok(()))
                .unwrap();
            total += std::fs::metadata(p.task_path(&task.id)).unwrap().len();
        }
        let before = crate::history::metadata_bytes_read();
        let scan = p.scan_mixed().unwrap();
        assert_eq!(scan.tasks.len(), 3);
        assert_eq!(crate::history::metadata_bytes_read() - before, total);
    }

    #[test]
    fn moved_from_reclaimed_prefix_requires_frozen_predecessor_ownership() {
        let (_dir, mut p) = temp_project();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.moved_from = Some(TaskId::parse("tst-000001").unwrap());
        assert!(matches!(
            p.write_task(&registry, &task),
            Err(Error::Validation(_))
        ));
        p.predecessor = Some(Predecessor {
            prefix: "old".into(),
            successor_alias: "former".into(),
            suffixes: ["000001".into()].into(),
        });
        p.write_task(&registry, &task).unwrap();
        assert_eq!(p.read_task(&task.id).unwrap().moved_from, task.moved_from);
        p.predecessor = None;
        assert!(matches!(p.read_task(&task.id), Err(Error::Parse { .. })));
    }

    #[test]
    fn predecessor_config_validates_and_reserves_suffixes_in_create_and_new_id() {
        let (_dir, project) = project_with_config(
            "prefix = \"tst\"\n[predecessor]\nsuccessor_alias = \"forge2\"\nprefix = \"forge1\"\nsuffixes = [\"000001\"]\n",
        );
        let p = project.unwrap();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.id.hex = "000001".into();
        p.create_task_with(&registry, &mut task, || 2, |_| Ok(()))
            .unwrap();
        assert_eq!(task.id.hex, "000002");
        task.id.hex = "000001".into();
        let error = p.create_task_exact(&registry, &task).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("reserved by predecessor \"forge1\""),
            "{error}"
        );
        std::fs::remove_file(p.task_path(&TaskId::parse("tst-000002").unwrap())).unwrap();
        let mut candidates = [1, 2].into_iter();
        assert_eq!(
            p.new_id_with(|| candidates.next().unwrap()).unwrap().hex,
            "000002"
        );
        for bad in [
            "prefix = \"bad-prefix\"\nsuffixes = []",
            "prefix = \"tst\"\nsuffixes = []",
            "prefix = \"forge1\"\nsuffixes = [\"ABCDEF\"]",
            "prefix = \"forge1\"\nsuffixes = [\"12345\"]",
            "prefix = \"forge1\"\nsuffixes = []\nunknown = true",
        ] {
            let (_dir, result) = project_with_config(&format!(
                "prefix = \"tst\"\n[predecessor]\nsuccessor_alias = \"forge2\"\n{bad}\n"
            ));
            assert!(matches!(result, Err(Error::Config(_))), "{bad}: {result:?}");
        }
    }

    #[test]
    fn multipart_config_defaults() {
        for text in ["prefix = \"tst\"\n", "prefix = \"tst\"\n[attachments]\n"] {
            let (_dir, project) = project_with_config(text);
            let config = project.unwrap().multipart;
            assert_eq!(config.max_bytes, 16_777_216);
            assert_eq!(config.max_parts, 16);
            assert!(config.validators.is_none());
        }
    }

    #[test]
    fn multipart_config_reads_limits_and_validators() {
        let (_dir, project) = project_with_config(
            "prefix = \"tst\"\n[attachments]\nmax_bytes = 123\nmultipart_max_bytes = 268435456\nmultipart_max_parts = 256\nmultipart_validators = [{ match = \"*.md\", command = [\"checker\", \"{name}\"] }]\n",
        );
        let project = project.unwrap();
        assert_eq!(project.attachments_max_bytes, 123);
        assert_eq!(project.multipart.max_bytes, 268_435_456);
        assert_eq!(project.multipart.max_parts, 256);
        let validators = project.multipart.validators.unwrap();
        assert_eq!(validators.len(), 1);
        assert_eq!(validators[0].glob, "*.md");
        assert_eq!(validators[0].command, ["checker", "{name}"]);
    }

    #[test]
    fn multipart_config_preserves_explicit_zero_and_empty_validators() {
        let (_dir, project) = project_with_config(
            "prefix = \"tst\"\n[attachments]\nmultipart_max_bytes = 0\nmultipart_validators = []\n",
        );
        let config = project.unwrap().multipart;
        assert_eq!(config.max_bytes, 0);
        assert!(config.validators.unwrap().is_empty());
    }

    #[test]
    fn external_doc_roots_reserve_first_segment_colons() {
        assert!(doc_root("plan_dirs", "notes:x").is_err());
        assert!(doc_root("spec_dirs", "notes:x/sub/").is_err());
        assert_eq!(doc_root("plan_dirs", "notes/x:y/").unwrap(), "notes/x:y");
    }
    use crate::model::*;

    #[test]
    fn a_detached_config_opens_with_root_from_its_checkout_path() {
        let base = tempfile::tempdir().unwrap();
        let code = base.path().join("code");
        let records = base.path().join("records/det");
        std::fs::create_dir_all(&code).unwrap();
        std::fs::create_dir_all(records.join("tasks")).unwrap();
        std::fs::write(
            records.join("tasks/.config.toml"),
            "prefix = \"det\"\n\n[git]\ncommit = true\n\n[checkout]\npath = \"../../code\"\nkind = \"detached\"\n",
        )
        .unwrap();
        let project = Project::open(&records).unwrap();
        assert_eq!(project.kind, Kind::Detached);
        assert_eq!(project.records, records.canonicalize().unwrap());
        assert_eq!(project.root, code.canonicalize().unwrap());
        assert_eq!(project.checkout, project.root);
        assert_eq!(project.tasks_dir(), project.records.join("tasks"));
        assert!(project.commit_records);
    }

    #[test]
    fn in_tree_and_linked_configs_keep_their_shape() {
        let (dir, project) = project_with_config("prefix = \"tst\"\n");
        let project = project.unwrap();
        let root = dir.path().canonicalize().unwrap();
        assert_eq!(project.kind, Kind::InTree);
        assert_eq!(project.kind.as_str(), "in-tree");
        assert_eq!(
            (&project.root, &project.checkout, &project.records),
            (&root, &root, &root)
        );

        let base = tempfile::tempdir().unwrap();
        let code = base.path().join("code");
        let overlay = base.path().join("overlay/lnk");
        std::fs::create_dir_all(&code).unwrap();
        std::fs::create_dir_all(overlay.join("tasks")).unwrap();
        std::fs::write(
            overlay.join("tasks/.config.toml"),
            "prefix = \"lnk\"\n\n[checkout]\npath = \"../../code\"\n",
        )
        .unwrap();
        let project = Project::open(&overlay).unwrap();
        let overlay = overlay.canonicalize().unwrap();
        assert_eq!(project.kind, Kind::Linked);
        assert_eq!(project.kind.as_str(), "linked");
        assert_eq!((&project.root, &project.records), (&overlay, &overlay));
        assert_eq!(project.checkout, code.canonicalize().unwrap());
    }

    #[test]
    fn an_unknown_checkout_kind_is_a_config_error() {
        let (_dir, project) = project_with_config(
            "prefix = \"tst\"\n\n[checkout]\npath = \"x\"\nkind = \"overlay\"\n",
        );
        let error = project.unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.to_string().contains("[checkout] kind"), "{error}");
    }

    fn project_with_config(text: &str) -> (tempfile::TempDir, Result<Project>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tasks")).unwrap();
        std::fs::write(dir.path().join(CONFIG_REL), text).unwrap();
        let project = Project::open(dir.path());
        (dir, project)
    }

    #[test]
    fn retired_table_is_read_with_and_without_a_successor() {
        let (_dir, project) = project_with_config(
            "prefix = \"old\"\n\n[retired]\ndate = \"2026-10-04\"\nsuccessor = \"new\"\nreason = \"superseded\"\n",
        );
        assert_eq!(
            project.unwrap().retired,
            Some(Retirement {
                date: "2026-10-04".into(),
                successor: Some("new".into()),
                reason: "superseded".into()
            })
        );
        let (_dir, project) = project_with_config(
            "prefix = \"old\"\n\n[retired]\ndate = \"2026-10-04\"\nreason = \"ended\"\n",
        );
        assert_eq!(project.unwrap().retired.unwrap().successor, None);
        let (_dir, project) = project_with_config("prefix = \"old\"\n");
        assert_eq!(project.unwrap().retired, None);
    }

    #[test]
    fn retired_table_bad_is_a_config_error() {
        for body in [
            "[retired]\nreason = \"r\"\n",
            "[retired]\ndate = \"2026-10-04\"\n",
            "[retired]\ndate = \"04/10/2026\"\nreason = \"r\"\n",
            "[retired]\ndate = \"2026-02-30\"\nreason = \"r\"\n",
            "[retired]\ndate = \"+026-10-04\"\nreason = \"r\"\n",
            "[retired]\ndate = \"0000-01-01\"\nreason = \"r\"\n",
            "[retired]\ndate = \"2026-10-04\"\nreason = \"two\\nlines\"\n",
            "[retired]\ndate = \"2026-10-04\"\nreason = \"  \"\n",
            "[retired]\ndate = \"2026-10-04\"\nreason = \"r\"\nextra = 1\n",
            "[retired]\ndate = \"2026-10-04\"\nreason = \"r\"\nsuccessor = \"Bad Prefix\"\n",
        ] {
            let (_dir, project) = project_with_config(&format!("prefix = \"old\"\n\n{body}"));
            let error = project.err().unwrap_or_else(|| panic!("accepted: {body}"));
            assert_eq!(error.kind(), "config", "{body}");
        }
    }

    fn temp_project() -> (tempfile::TempDir, Project) {
        let dir = tempfile::tempdir().unwrap();
        let p = Project::init(dir.path(), "tst", None).unwrap();
        (dir, p)
    }

    fn sample(p: &Project) -> Task {
        Task {
            format: 1,
            open_decisions: Vec::new(),
            entries: Vec::new(),
            note_archives: Vec::new(),
            wake_on: Vec::new(),
            id: p.new_id().unwrap(),
            title: "T".into(),
            long_title: None,
            tldr: None,
            status: Status::Todo,
            priority: 2,
            size: None,
            complexity: None,
            process: None,
            parallel: false,
            lane: false,
            reviewed: false,
            awaiting_user: false,
            reviewed_at: None,
            closed: None,
            needs: vec![],
            every: None,
            defer: None,
            owner: None,
            created: crate::time::now(),
            updated: crate::time::now(),
            started: None,
            completed: None,
            last_done: None,
            depends: vec![],
            related: vec![],
            follows: vec![],
            pieces: vec![],
            parent: None,
            tags: vec![],
            source: None,
            model: None,
            agent: None,
            origin: None,
            spec: None,
            plan: None,
            step: None,
            moved_to: None,
            moved_from: None,
            body: String::new(),
            refs: vec![],
            notes: vec![],
        }
    }

    #[test]
    fn git_commit_is_off_by_default_and_its_table_is_validated() {
        let (_dir, project) = project_with_config("prefix = \"tst\"\n");
        assert!(!project.unwrap().commit_records);

        let (_dir, project) = project_with_config("prefix = \"tst\"\n\n[git]\ncommit = true\n");
        assert!(project.unwrap().commit_records);

        let (_dir, project) = project_with_config("prefix = \"tst\"\n\n[git]\ncommit = false\n");
        assert!(!project.unwrap().commit_records);

        let (_dir, project) = project_with_config("prefix = \"tst\"\n\n[git]\npush = true\n");
        assert!(matches!(project, Err(Error::Config(_))), "{project:?}");

        let (_dir, project) = project_with_config("prefix = \"tst\"\n\n[git]\ncommit = \"yes\"\n");
        assert!(matches!(project, Err(Error::Config(_))), "{project:?}");
    }

    #[test]
    fn tag_dictionary_is_optional_and_its_entries_are_validated() {
        let (dir, p) = temp_project();
        assert!(!p.tags.checked, "init enables no dictionary checks");
        let config = dir.path().join("tasks/.config.toml");
        std::fs::write(
            &config,
            "prefix = \"tst\"\n\n[tags]\ntesting = \"Tests, gates, and CI.\"\nperf = \"Speed or memory.\"\n",
        )
        .unwrap();
        let p = Project::open(dir.path()).unwrap();
        assert!(p.tags.checked);
        assert_eq!(
            p.tags.get("testing").unwrap().meaning,
            "Tests, gates, and CI."
        );

        std::fs::write(&config, "prefix = \"tst\"\n\n[tags]\ntesting = \"\"\n").unwrap();
        let error = Project::open(dir.path()).unwrap_err().to_string();
        assert!(error.contains("[tags] \"testing\""), "{error}");
        assert!(error.contains("must not be empty"), "{error}");
    }

    #[test]
    fn need_vocabulary_is_optional_and_its_entries_are_validated() {
        let (dir, p) = temp_project();
        assert!(p.needs.is_empty(), "init declares no needs");
        let config = dir.path().join("tasks/.config.toml");
        std::fs::write(
            &config,
            "prefix = \"tst\"\n\n[needs.quiet]\nmeaning = \"an idle host\"\nexclusive = true\n\n\
             [needs.owner]\nmeaning = \"the owner judges an image\"\n",
        )
        .unwrap();
        let p = Project::open(dir.path()).unwrap();
        assert_eq!(p.needs.len(), 2);
        assert!(p.needs["quiet"].exclusive);
        assert!(!p.needs["owner"].exclusive, "exclusive defaults to false");
        assert_eq!(p.needs["owner"].meaning, "the owner judges an image");

        // Each malformed table is a config error; ours name the entry.
        for (table, fragment) in [
            ("[needs.quiet]\n", None),
            ("[needs.quiet]\nmeaning = \"x\"\ncapacity = 2\n", None),
            (
                "[needs.quiet]\nmeaning = \"x\"\nexclusive = \"yes\"\n",
                None,
            ),
            ("[needs]\nquiet = \"an idle host\"\n", None),
            (
                "[needs.quiet]\nmeaning = \"\"\n",
                Some("[needs] \"quiet\": meaning must not be empty"),
            ),
            (
                "[needs.Quiet]\nmeaning = \"x\"\n",
                Some("[needs] \"Quiet\": need \"Quiet\""),
            ),
        ] {
            std::fs::write(&config, format!("prefix = \"tst\"\n\n{table}")).unwrap();
            let error = Project::open(dir.path()).unwrap_err();
            assert_eq!(error.kind(), "config", "{table}");
            if let Some(fragment) = fragment {
                assert!(error.to_string().contains(fragment), "{table}: {error}");
            }
        }
    }

    #[test]
    fn init_creates_layout_is_idempotent_and_refuses_other_prefix() {
        let (dir, p) = temp_project();
        assert!(dir.path().join("tasks/.config.toml").is_file());
        assert!(dir.path().join("docs/specs").is_dir());
        assert!(dir.path().join("docs/plans").is_dir());
        assert_eq!(p.prefix, "tst");
        std::fs::remove_dir(dir.path().join("docs/plans")).unwrap();
        assert!(
            Project::init(dir.path(), "tst", None).is_ok(),
            "rerun with the same prefix recovers"
        );
        assert!(dir.path().join("docs/plans").is_dir());
        assert!(Project::init(dir.path(), "oth", None).is_err());
        assert!(Project::init(tempfile::tempdir().unwrap().path(), "Bad", None).is_err());
    }

    #[test]
    fn locate_walks_up() {
        let (dir, _) = temp_project();
        let deep = dir.path().join("src/a/b");
        std::fs::create_dir_all(&deep).unwrap();
        let registry = Registry::default();
        let p = Project::locate_with(&registry, &deep).unwrap();
        assert_eq!(p.root, dir.path().canonicalize().unwrap());
        assert!(Project::locate_with(&registry, tempfile::tempdir().unwrap().path()).is_err());
    }

    #[test]
    fn write_scan_read_roundtrip() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let t = sample(&p);
        p.write_task(&registry, &t).unwrap();
        assert_eq!(p.read_task(&t.id).unwrap(), t);
        let (from_raw, raw) = p.read_task_with_raw(&t.id).unwrap();
        assert_eq!(from_raw, t);
        assert_eq!(crate::history::fixture(&raw, "test").unwrap(), t);
        assert_eq!(p.scan().unwrap(), vec![t.clone()]);
        assert!(std::fs::read_dir(p.tasks_dir()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        }));
    }

    #[test]
    fn write_task_refuses_a_bad_parent_on_any_write() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut t = sample(&p);
        t.parent = Some(TaskId {
            prefix: "tst".into(),
            hex: "ffffff".into(),
        });
        assert!(matches!(
            p.write_task(&registry, &t),
            Err(Error::UnresolvableId(_))
        ));
        t.parent = Some(t.id.clone());
        assert!(matches!(p.write_task(&registry, &t), Err(Error::Cycle(_))));
        t.parent = None;
        p.write_task(&registry, &t).unwrap();
    }

    #[test]
    fn write_task_survives_a_missing_ancestor_further_up_the_chain() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let grandparent = sample(&p);
        p.write_task(&registry, &grandparent).unwrap();
        let mut parent = sample(&p);
        parent.parent = Some(grandparent.id.clone());
        p.write_task(&registry, &parent).unwrap();
        let mut child = sample(&p);
        child.parent = Some(parent.id.clone());
        p.write_task(&registry, &child).unwrap();

        std::fs::remove_file(p.task_path(&grandparent.id)).unwrap();

        child.title = "unrelated change".into();
        p.write_task(&registry, &child).unwrap();
    }

    #[test]
    fn create_task_takes_the_next_free_id_and_leaves_no_temp() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut first = sample(&p);
        first.id = TaskId {
            prefix: "tst".into(),
            hex: "000001".into(),
        };
        first.title = "first".into();
        p.write_task(&registry, &first).unwrap();
        let mut second = sample(&p);
        second.title = "second".into();
        second.id = first.id.clone();
        let in_flight = p.tasks_dir().join(".tst-000002.new.tmp");
        std::fs::write(&in_flight, "other creator").unwrap();
        let mut candidates = [2, 3].into_iter();
        let cited = [
            TaskId::parse("tst-000002").unwrap(),
            TaskId::parse("tst-000003").unwrap(),
        ];
        let host = crate::config::HostConfig::default();
        let resolver = crate::resolve::Resolver::new(&p, &registry, &host);
        let mut attempted = Vec::new();
        let (warnings, _) = p
            .create_task_with(
                &registry,
                &mut second,
                || candidates.next().unwrap(),
                |draft| {
                    attempted.push(draft.id.clone());
                    crate::related::link_citations(
                        &p,
                        &registry,
                        &resolver,
                        draft,
                        &cited,
                        &crate::related::RelatedChange::default(),
                    )
                },
            )
            .unwrap();
        assert_eq!(attempted, cited);
        assert_eq!(second.id, cited[1]);
        assert_eq!(
            warnings,
            ["tst-000003 cites tst-000002, which resolves to no task here; not linked"]
        );
        assert_eq!(p.read_task(&first.id).unwrap().title, "first");
        assert_eq!(p.read_task(&second.id).unwrap(), second);
        assert!(second.related.is_empty());
        assert_eq!(
            std::fs::read_to_string(&in_flight).unwrap(),
            "other creator"
        );
        std::fs::remove_file(&in_flight).unwrap();
        assert!(std::fs::read_dir(p.tasks_dir()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")
        }));
    }

    #[test]
    fn create_task_refuses_reviewed_non_ideas_before_creating_files() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.reviewed = true;
        assert!(matches!(
            p.create_task(&registry, &mut task, |_| Ok(())),
            Err(Error::Validation(_))
        ));
        assert!(!p.task_path(&task.id).exists());
        assert!(
            std::fs::read_dir(p.tasks_dir())
                .unwrap()
                .all(|entry| entry.unwrap().file_name() == ".config.toml")
        );
        task.status = Status::Idea;
        p.create_task(&registry, &mut task, |_| Ok(())).unwrap();
        assert_eq!(p.read_task(&task.id).unwrap(), task);
    }

    #[test]
    fn create_task_exact_refuses_reviewed_non_ideas_before_creating_files() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.reviewed = true;
        assert!(matches!(
            p.create_task_exact(&registry, &task),
            Err(Error::Validation(_))
        ));
        assert!(!p.task_path(&task.id).exists());
        assert!(
            std::fs::read_dir(p.tasks_dir())
                .unwrap()
                .all(|entry| entry.unwrap().file_name() == ".config.toml")
        );
        task.status = Status::Idea;
        p.create_task_exact(&registry, &task).unwrap();
        assert_eq!(p.read_task(&task.id).unwrap(), task);
    }

    #[test]
    fn new_id_uses_prefix_and_avoids_existing() {
        let (_dir, p) = temp_project();
        let id = p.new_id().unwrap();
        assert_eq!(id.prefix, "tst");
        assert_eq!(id.hex.len(), 6);
    }

    #[test]
    fn rejects_task_with_foreign_prefix_in_this_project() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut t = sample(&p);
        t.id = TaskId {
            prefix: "oth".into(),
            hex: "000001".into(),
        };
        p.write_task(&registry, &t).unwrap();
        assert!(p.read_task(&t.id).is_err());
        assert!(p.scan().is_err());
    }

    #[test]
    fn scan_fails_on_bad_file_but_lenient_reports() {
        let (_dir, p) = temp_project();
        std::fs::write(p.tasks_dir().join("tst-000000.md"), "garbage").unwrap();
        assert!(p.scan().is_err());
        let (ok, errs) = p.scan_lenient();
        assert!(ok.is_empty());
        assert_eq!(errs.len(), 1);
    }

    #[test]
    fn atomic_write_retries_without_following_a_symlink_collision() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        let victim = dir.path().join("victim");
        std::fs::write(&target, "old").unwrap();
        std::fs::write(&victim, "untouched").unwrap();
        let collision = dir.path().join(".target.000001.tmp");
        std::os::unix::fs::symlink(&victim, &collision).unwrap();
        let mut candidates = [1, 2].into_iter();

        atomic_write_with(&target, b"new", || candidates.next().unwrap()).unwrap();

        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "untouched");
        assert_eq!(std::fs::read_link(&collision).unwrap(), victim);
        assert!(!dir.path().join(".target.000002.tmp").exists());
    }

    #[test]
    fn validate_invariants_refuses_related_on_a_tombstone() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.status = Status::Moved;
        task.moved_to = Some(TaskId::parse("tst-111111").unwrap());
        task.related = vec![TaskId::parse("tst-222222").unwrap()];
        let err = p
            .validate_invariants_among(&registry, &task, &[])
            .unwrap_err();
        match err {
            Error::Validation(msg) => {
                assert_eq!(
                    msg,
                    format!("{} is a tombstone and cannot carry related", task.id)
                );
            }
            other => panic!("expected Validation error, got: {other:?}"),
        }
        task.related.clear();
        assert!(p.validate_invariants_among(&registry, &task, &[]).is_ok());
    }

    #[test]
    fn validate_invariants_reports_first_error_on_simultaneous_review_issues() {
        let (_dir, p) = temp_project();
        let registry = Registry::default();
        let mut task = sample(&p);
        task.status = Status::Idea;
        task.reviewed = false;
        task.awaiting_user = true;
        task.reviewed_at = Some("2026-10-17T09:00:00Z".into());
        let err = p
            .validate_invariants_among(&registry, &task, &[])
            .unwrap_err();
        match err {
            Error::Validation(msg) => {
                assert_eq!(
                    msg,
                    format!(
                        "{} is not reviewed; only a reviewed idea carries awaiting_user",
                        task.id
                    )
                );
            }
            other => panic!("expected Validation error, got: {other:?}"),
        }
    }

    #[test]
    fn decay_table_reads_enabled_and_refuses_anything_else() {
        let read = |table: &str| {
            Project::from_config(
                PathBuf::from("/records"),
                &format!("prefix = \"sci\"\n{table}"),
            )
        };
        assert!(read("").unwrap().decay_enabled);
        assert!(read("[decay]\n").unwrap().decay_enabled);
        assert!(read("[decay]\nenabled = true\n").unwrap().decay_enabled);
        assert!(!read("[decay]\nenabled = false\n").unwrap().decay_enabled);
        for bad in [
            "[decay]\nenabled = \"no\"\n",
            "[decay]\nfeedback = \"7d\"\n",
        ] {
            assert_eq!(read(bad).err().map(|e| e.kind()), Some("config"), "{bad}");
        }
    }
}
