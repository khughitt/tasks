//! Host-local ownership claims and serialized record mutations.
pub mod fence;
mod wait;
use crate::conditions::{DisplayMode, HostLoad, RunConditions};
use crate::error::{Error, Result};
use crate::model::TaskId;
use crate::pin::{ParkValidity, PinCache, RefPin};
use crate::registry::Registry;
use crate::repo::atomic_write;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PidSource {
    /// Matched through the caller's own `/proc` ancestry with the start time.
    Relay,
    /// `/proc/self/stat`'s session id, translated by the kernel into the procfs's namespace.
    UnixSession,
    /// `TASKS_SESSION_PID` or `CLAUDE_PID`: a number whose namespace this process cannot see.
    Exported,
    /// Carried from the claim being continued rather than supplied by this write.
    Continued,
}

/// Who holds a claim, and the pid that proves it is still alive. `session` is raw, for
/// matching against the store; `tagged` is the same session with the scheme of the level
/// that resolved it, for records that outlive the claim (a park entry, docs/ownership.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub session: String,
    /// The pid and how it was obtained, which decides whether a claim write can establish
    /// its PID view (docs/ownership.md). `None` when this identity carries no pid.
    pub pid: Option<(u32, PidSource)>,
    pub tagged: String,
    pub proof: Option<Proof>,
    pub root_session: Option<String>,
}

/// Process proof adopted from a matched relay handle, written into the claim's existing
/// fields. Absent on every native level, which derives what it can from `pid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    pub pid_start: u64,
    pub boot_id: String,
    pub host: String,
}

/// The caller's Unix session id, from `/proc/self/stat` field 6 (field 4 of the remainder
/// after the last `)`). Stable across commands from one terminal, and itself a pid.
pub fn unix_session_id() -> Option<u32> {
    let text = std::fs::read_to_string("/proc/self/stat").ok()?;
    let (_, rest) = text.rsplit_once(") ")?;
    rest.split_whitespace().nth(3)?.parse().ok()
}

pub fn identity(host: &crate::config::HostConfig, warnings: &mut Vec<String>) -> Result<Identity> {
    identity_from(
        |key| std::env::var_os(key),
        unix_session_id(),
        || crate::whoami::level(host),
        warnings,
    )
}

/// Session and pid resolve as a pair from a single level. A level that yields a session
/// but no usable pid yields `pid: None` and falls to the TTL path; it is never welded to
/// an unrelated fallback pid.
///
/// The Codex level validates both exports and selects the concrete `CODEX_THREAD_ID`
/// when present, otherwise the root `CODEX_SESSION_ID`. Malformed values refuse.
/// Codex runs each command as its own session leader, so the Unix fallback would die with
/// the command; the level exports no pid, so a Codex claim lives by the TTL.
pub fn identity_from(
    get: impl Fn(&str) -> Option<OsString>,
    session_pid: Option<u32>,
    relay: impl FnOnce() -> Result<Option<crate::whoami::Resolved>>,
    _warnings: &mut Vec<String>,
) -> Result<Identity> {
    let var = |key: &str| {
        get(key)
            .and_then(|value| value.into_string().ok())
            .filter(|value| !value.is_empty())
    };
    let pid_of = |key: &str| var(key).and_then(|value| value.parse().ok());
    if let Some(session) = var("TASKS_SESSION") {
        let pid = pid_of("TASKS_SESSION_PID").map(|pid| (pid, PidSource::Exported));
        return Ok(Identity {
            tagged: session.clone(),
            session,
            pid,
            proof: None,
            root_session: None,
        });
    }
    // Stage 1 docs/ownership.md is above: an explicit pair short-circuits, so the relay level is
    // never invoked and none of its stages run.
    if let Some(resolved) = relay()? {
        return Ok(Identity {
            tagged: resolved.session.clone(),
            session: resolved.session,
            pid: Some((resolved.process.pid, PidSource::Relay)),
            root_session: resolved.root_session,
            proof: Some(Proof {
                pid_start: resolved.process.start,
                boot_id: resolved.process.boot_id,
                host: resolved.process.host,
            }),
        });
    }
    if let Some(session) = var("CLAUDE_CODE_SESSION_ID") {
        let pid = pid_of("CLAUDE_PID").map(|pid| (pid, PidSource::Exported));
        return Ok(Identity {
            tagged: format!("claude:{session}"),
            session,
            pid,
            proof: None,
            root_session: None,
        });
    }
    let invalid_native = |detail| {
        Error::Config(format!(
            "{detail}; correct the native variables or set TASKS_SESSION to this session's explicit identity (use the exact held session from tasks show when recovering an existing claim)"
        ))
    };
    let session = crate::native::value(&get, "CODEX_SESSION_ID").map_err(invalid_native)?;
    let thread = crate::native::value(&get, "CODEX_THREAD_ID").map_err(invalid_native)?;
    let root_session = session.as_ref().map(|id| format!("codex:{id}"));
    if let Some(session) = thread.or(session) {
        return Ok(Identity {
            tagged: format!("codex:{session}"),
            session,
            pid: None,
            proof: None,
            root_session,
        });
    }
    if let Some(conv) =
        crate::native::value(&get, "ANTIGRAVITY_CONVERSATION_ID").map_err(invalid_native)?
    {
        let session = format!("agy:{conv}");
        return Ok(Identity {
            tagged: session.clone(),
            session,
            pid: None,
            proof: None,
            root_session: None,
        });
    }
    match session_pid {
        // The session leader lives outside this PID namespace, so every shell in the
        // namespace reads 0: it would key them all as one owner.
        Some(0) => Err(Error::Config(
            "cannot determine a session identity: set TASKS_SESSION (this command's Unix \
             session leader is outside this PID namespace, so its session id is 0, shared by \
             every shell here)"
                .into(),
        )),
        Some(pid) => Ok(Identity {
            session: format!("sid:{pid}"),
            tagged: format!("sid:{pid}"),
            pid: Some((pid, PidSource::UnixSession)),
            proof: None,
            root_session: None,
        }),
        None => Err(Error::Config(
            "cannot determine a session identity: set TASKS_SESSION (no \
             CLAUDE_CODE_SESSION_ID, CODEX_SESSION_ID, or ANTIGRAVITY_CONVERSATION_ID, and \
             /proc/self/stat is unreadable)"
                .into(),
        )),
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|name| name.trim().to_string())
        .unwrap_or_else(|_| "unknown".into())
}

/// One session's advisory hold on a task. Lives outside git deliberately: a claim is
/// ephemeral machine state, and keeping it on a branch is what made `doing` invisible
/// across worktrees in the first place.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Claim {
    pub owner: String,
    pub session: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_start: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot_id: Option<String>,
    /// The PID view `pid` was established in, `"<dev>:<ino>"` (docs/ownership.md).
    /// Absent when no write could establish it; such a pid is then never judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_view: Option<String>,
    pub host: String,
    pub worktree: String,
    pub started: String,
    pub seen: String,
    /// The exclusive needs this claim holds: the task's needs that its own project declares
    /// exclusive, computed on every acquire (docs/user-guide.md). Absent in entries
    /// written before holds existed, which therefore hold nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WaitingOn {
    User,
    Agent,
}

impl WaitingOn {
    /// Default first, the order the shared CLI table lists a value set in.
    pub const ALL: [WaitingOn; 2] = [WaitingOn::Agent, WaitingOn::User];

    pub fn parse(s: &str) -> Result<WaitingOn> {
        WaitingOn::ALL
            .into_iter()
            .find(|who| who.as_str() == s)
            .ok_or_else(|| {
                Error::Validation(format!("--waiting-on must be user or agent, got {s:?}"))
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            WaitingOn::User => "user",
            WaitingOn::Agent => "agent",
        }
    }
}

/// Why the work stopped, from the eight-word vocabulary of the park designs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reason {
    Review,
    Decision,
    Approval,
    Environment,
    Dependency,
    Session,
    Capability,
    Quiet,
}

impl Reason {
    pub const ALL: [Reason; 8] = [
        Reason::Review,
        Reason::Decision,
        Reason::Approval,
        Reason::Environment,
        Reason::Dependency,
        Reason::Session,
        Reason::Capability,
        Reason::Quiet,
    ];

    pub fn parse(s: &str) -> Result<Reason> {
        Reason::ALL
            .into_iter()
            .find(|reason| reason.as_str() == s)
            .ok_or_else(|| {
                let accepted: Vec<&str> =
                    Reason::ALL.iter().map(|reason| reason.as_str()).collect();
                Error::Validation(format!(
                    "--reason must be one of {}, got {s:?}",
                    accepted.join(", ")
                ))
            })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Review => "review",
            Reason::Decision => "decision",
            Reason::Approval => "approval",
            Reason::Environment => "environment",
            Reason::Dependency => "dependency",
            Reason::Session => "session",
            Reason::Capability => "capability",
            Reason::Quiet => "quiet",
        }
    }
}

/// The `needs` a park carried before `conditions`: read from old store files only, and
/// folded into `conditions` when a park enters a store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Needs {
    Idle,
    Headless,
}

impl Needs {
    /// The run conditions this need stands for.
    pub fn run_conditions(self) -> RunConditions {
        let idle = RunConditions {
            host_load: HostLoad::Idle,
            ..RunConditions::default()
        };
        match self {
            Needs::Idle => idle,
            Needs::Headless => RunConditions {
                display: DisplayMode::Tty,
                ..idle
            },
        }
    }
}

/// The stop parenthetical of a park: who it waits on and why, then the run conditions and
/// minutes it declared, then `pin ...` for its ref pins (records
/// docs/specs/2026-12-06-park-run-conditions-design.md §7.2).
pub fn describe_stop(
    who: WaitingOn,
    reason: Option<Reason>,
    conditions: Option<&RunConditions>,
    minutes: Option<u32>,
    pins: &[RefPin],
) -> String {
    let mut text = match reason {
        Some(reason) => format!("{}, {}", who.as_str(), reason.as_str()),
        None => who.as_str().to_string(),
    };
    let recipe: Vec<String> = conditions
        .map(RunConditions::compact_badges)
        .unwrap_or_default()
        .into_iter()
        .chain(minutes.map(|minutes| format!("{minutes} min")))
        .collect();
    if !recipe.is_empty() {
        text.push_str("; ");
        text.push_str(&recipe.join(", "));
    }
    if !pins.is_empty() {
        let summaries: Vec<String> = pins.iter().map(RefPin::short_summary).collect();
        text.push_str("; pin ");
        text.push_str(&summaries.join(", "));
    }
    text
}

/// Optional foreign-task decision watch stored on an agent dependency park.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AwaitedDecision {
    pub task: String,
    pub decision: String,
}

/// A task set down with its next step: the store's other entry kind. No liveness, no
/// heartbeat, never pruned by a read; `start` replaces it, `done` and `drop` remove it.
/// See docs/ownership.md
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Park {
    pub owner: String,
    /// Scheme-tagged (`Identity::tagged`); opaque to tasks.
    pub session: String,
    pub host: String,
    pub worktree: String,
    pub at: String,
    pub next_step: String,
    pub waiting_on: WaitingOn,
    /// Why the work stopped, when the parking session said. Absent in store files written
    /// before the vocabulary existed and whenever `park` ran without `--reason`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
    /// Read only from store files written before `conditions`: never serialized, and
    /// folded into `conditions` wherever a park enters a store (`normalize_legacy`), so a
    /// rewrite of the store cannot drop it.
    #[serde(default, skip_serializing)]
    pub needs: Option<Needs>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<RunConditions>,
    /// Refs the queued work was prepared against; checked at read time, never written back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<RefPin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    /// Linked human decision UUIDv4 for `--waiting-on user --reason review|decision|approval`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_id: Option<String>,
    /// Optional watched decision on a foreign task for `--waiting-on agent --reason dependency --on-decision`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaited_decision: Option<AwaitedDecision>,
    /// Snapshot at park time, for rows whose task file is unreachable (docs/ownership.md).
    pub title: String,
}

impl Park {
    /// The run conditions this park declares: stored ones, else those its legacy `needs`
    /// or a pre-`needs` quiet reason implied (spec §5.2).
    pub fn effective_conditions(&self) -> Option<RunConditions> {
        if let Some(conditions) = &self.conditions {
            return Some(conditions.clone());
        }
        match self.needs {
            Some(needs) => Some(needs.run_conditions()),
            None if self.reason == Some(Reason::Quiet) => Some(Needs::Idle.run_conditions()),
            None => None,
        }
    }

    /// Store `needs` as `conditions` and clear it, so the next save keeps what it meant.
    pub fn normalize_legacy(&mut self) {
        self.conditions = self.effective_conditions();
        self.needs = None;
    }
}

/// A session under a cutoff found the task needs more reasoning than it could supply and
/// raised its rating. Shared outside git so every checkout's picker sees the new level
/// before the record merges; survives `start` and later parks; removed only by an explicit
/// `edit --complexity`/`--no-complexity` or by closing the task. See
/// docs/user-guide.md
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Escalation {
    pub level: crate::model::Complexity,
    pub at: String,
    /// Scheme-tagged (`Identity::tagged`); opaque to tasks.
    pub session: String,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct StoreFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    adopted_from: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    claims: BTreeMap<String, Claim>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    parks: BTreeMap<String, Park>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    escalations: BTreeMap<String, Escalation>,
}

#[derive(Debug)]
pub struct ClaimStore {
    path: PathBuf,
    adopted_from: Option<String>,
    claims: BTreeMap<String, Claim>,
    parks: BTreeMap<String, Park>,
    escalations: BTreeMap<String, Escalation>,
}

impl ClaimStore {
    /// `XDG_STATE_HOME`, else `$HOME/.local/state`. Mirrors `Registry::path`, but under
    /// state rather than config: a claim is disposable, and losing the file costs only the
    /// overlay, never a task.
    ///
    /// The lookup is a parameter so tests can exercise resolution without `set_var`; the
    /// gate runs tests in parallel and process environment is shared.
    pub fn path_with(prefix: &str, get: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
        let base = if let Some(state) = get("XDG_STATE_HOME") {
            PathBuf::from(state)
        } else if let Some(home) = get("HOME") {
            PathBuf::from(home).join(".local/state")
        } else {
            return Err(Error::Config(
                "neither XDG_STATE_HOME nor HOME is set".into(),
            ));
        };
        Ok(base.join(format!("tasks/claims/{prefix}.toml")))
    }

    pub fn path_for(prefix: &str) -> Result<PathBuf> {
        Self::path_with(prefix, |key| std::env::var_os(key))
    }

    pub fn load(prefix: &str) -> Result<ClaimStore> {
        Self::load_from(&Self::path_for(prefix)?)
    }

    pub fn load_from(path: &Path) -> Result<ClaimStore> {
        let file = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str::<StoreFile>(&text)
                .map_err(|error| Error::Config(format!("{}: {error}", path.display())))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => StoreFile::default(),
            Err(error) => return Err(error.into()),
        };
        let StoreFile {
            adopted_from,
            claims,
            mut parks,
            escalations,
        } = file;
        for park in parks.values_mut() {
            park.normalize_legacy();
        }
        for (id, claim) in &claims {
            if let Some(root) = &claim.root_session {
                match root.strip_prefix("codex:") {
                    Some(id) if !id.is_empty() && !id.chars().any(char::is_control) => {}
                    _ => {
                        return Err(Error::Config(format!(
                            "{}: claim {id} has an invalid root_session",
                            path.display()
                        )));
                    }
                }
            }
            for (field, value) in [("started", &claim.started), ("seen", &claim.seen)] {
                crate::time::parse(value).map_err(|error| {
                    Error::Config(format!(
                        "{}: claim {id} has an unreadable {field}: {error}",
                        path.display()
                    ))
                })?;
            }
        }
        for (id, park) in &parks {
            crate::time::parse(&park.at).map_err(|error| {
                Error::Config(format!(
                    "{}: park {id} has an unreadable at: {error}",
                    path.display()
                ))
            })?;
            crate::format::validate_line("next_step", &park.next_step).map_err(|error| {
                Error::Config(format!("{}: park {id}: {error}", path.display()))
            })?;
            if let Some(decision_id) = &park.decision_id
                && !crate::entries::is_valid_uuidv4(decision_id)
            {
                return Err(Error::Config(format!(
                    "{}: park {id} has an invalid decision_id {decision_id:?}",
                    path.display()
                )));
            }
            if let Some(watched) = &park.awaited_decision {
                TaskId::parse(&watched.task).map_err(|error| {
                    Error::Config(format!(
                        "{}: park {id} has an invalid awaited_decision.task {:?}: {error}",
                        path.display(),
                        watched.task
                    ))
                })?;
                if !crate::entries::is_valid_uuidv4(&watched.decision) {
                    return Err(Error::Config(format!(
                        "{}: park {id} has an invalid awaited_decision.decision {:?}",
                        path.display(),
                        watched.decision
                    )));
                }
            }
            if claims.contains_key(id) {
                return Err(Error::Config(format!(
                    "{}: {id} has both a claim and a park; one entry per task",
                    path.display()
                )));
            }
        }
        for (id, escalation) in &escalations {
            crate::time::parse(&escalation.at).map_err(|error| {
                Error::Config(format!(
                    "{}: escalation {id} has an unreadable at: {error}",
                    path.display()
                ))
            })?;
        }
        Ok(ClaimStore {
            path: path.to_path_buf(),
            adopted_from,
            claims,
            parks,
            escalations,
        })
    }

    pub fn save(&self) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = StoreFile {
            adopted_from: self.adopted_from.clone(),
            claims: self.claims.clone(),
            parks: self.parks.clone(),
            escalations: self.escalations.clone(),
        };
        atomic_write(
            &self.path,
            toml::to_string(&file)
                .expect("claim store serializes")
                .as_bytes(),
        )
    }

    pub fn get(&self, id: &TaskId) -> Option<&Claim> {
        self.claims.get(&id.to_string())
    }

    /// A claim displaces a park on the same id: one entry per task (docs/ownership.md).
    pub fn insert(&mut self, id: &TaskId, claim: Claim) {
        let key = id.to_string();
        self.parks.remove(&key);
        self.claims.insert(key, claim);
    }

    /// A park displaces a claim on the same id. Every park enters the store normalized, here
    /// or in `load_from`, so saves and `carried_renamed_text` never meet a legacy `needs`.
    pub fn insert_park(&mut self, id: &TaskId, mut park: Park) {
        park.normalize_legacy();
        let key = id.to_string();
        self.claims.remove(&key);
        self.parks.insert(key, park);
    }

    pub fn park(&self, id: &TaskId) -> Option<&Park> {
        self.parks.get(&id.to_string())
    }

    pub fn remove(&mut self, id: &TaskId) -> Option<Claim> {
        self.claims.remove(&id.to_string())
    }

    pub fn remove_park(&mut self, id: &TaskId) -> Option<Park> {
        self.parks.remove(&id.to_string())
    }

    pub fn escalation(&self, id: &TaskId) -> Option<&Escalation> {
        self.escalations.get(&id.to_string())
    }

    /// Replaces any earlier entry; the caller has already checked the level never falls.
    pub fn insert_escalation(&mut self, id: &TaskId, escalation: Escalation) {
        self.escalations.insert(id.to_string(), escalation);
    }

    pub fn remove_escalation(&mut self, id: &TaskId) -> Option<Escalation> {
        self.escalations.remove(&id.to_string())
    }

    pub fn escalations(&self) -> impl Iterator<Item = (&String, &Escalation)> {
        self.escalations.iter()
    }

    /// Nothing `rename` would need to carry: no parks and no escalations. Claims are
    /// never carried; a rename refuses while any are live.
    pub fn carries_nothing(&self) -> bool {
        self.parks.is_empty() && self.escalations.is_empty()
    }

    pub fn prune_with(&mut self, keep: impl Fn(&Claim) -> bool) {
        self.claims.retain(|_, claim| keep(claim));
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Claim)> {
        self.claims.iter()
    }

    pub fn parks(&self) -> impl Iterator<Item = (&String, &Park)> {
        self.parks.iter()
    }

    /// The store `rename` writes for the target prefix: this store's park and escalation
    /// entries with their ids re-prefixed, and no claims. Pure; nothing on disk changes.
    pub fn carried_renamed_text(&self, source: &str, target: &str) -> Result<String> {
        let rekey = |key: &String, kind: &str| -> Result<String> {
            let id = TaskId::parse(key)?;
            if id.prefix != source {
                return Err(Error::Config(format!(
                    "{kind} entry {key} does not belong to prefix {source:?}"
                )));
            }
            Ok(format!("{target}-{}", id.hex))
        };
        let mut parks = BTreeMap::new();
        for (key, park) in &self.parks {
            let mut carried_park = park.clone();
            if let Some(watched) = &mut carried_park.awaited_decision {
                let owner_id = TaskId::parse(&watched.task)?;
                if owner_id.prefix == source {
                    watched.task = format!("{target}-{}", owner_id.hex);
                }
            }
            parks.insert(rekey(key, "park")?, carried_park);
        }
        let mut escalations = BTreeMap::new();
        for (key, escalation) in &self.escalations {
            escalations.insert(rekey(key, "escalation")?, escalation.clone());
        }
        Ok(toml::to_string(&StoreFile {
            adopted_from: None,
            claims: BTreeMap::new(),
            parks,
            escalations,
        })
        .expect("claim store serializes"))
    }

    /// A target store may already have consumed carried parks while the registry is old.
    /// Keep its claims, and write only when no carried park or escalation is present yet.
    pub fn adoption_target_text(
        &self,
        source: &str,
        target: &str,
        destination: &ClaimStore,
    ) -> Result<Option<String>> {
        if let Some(previous) = &destination.adopted_from {
            if previous == source {
                return Ok(None);
            }
            return Err(Error::Validation(format!(
                "target store was adopted from {previous:?}, not {source:?}"
            )));
        }
        let mut carried: StoreFile = toml::from_str(&self.carried_renamed_text(source, target)?)
            .expect("carried store serializes");
        for (id, park) in &destination.parks {
            if carried.parks.get(id) != Some(park) {
                return Err(Error::Validation(format!(
                    "target park {id} conflicts with adoption"
                )));
            }
        }
        for (id, escalation) in &destination.escalations {
            if carried.escalations.get(id) != Some(escalation) {
                return Err(Error::Validation(format!(
                    "target escalation {id} conflicts with adoption"
                )));
            }
        }
        if !destination.parks.is_empty() || !destination.escalations.is_empty() {
            return Ok(None);
        }
        if carried.parks.is_empty() && carried.escalations.is_empty() {
            return Ok(None);
        }
        if let Some(id) = carried
            .parks
            .keys()
            .find(|id| destination.claims.contains_key(*id))
        {
            return Err(Error::Validation(format!(
                "target claim {id} conflicts with carried park"
            )));
        }
        carried.claims = destination.claims.clone();
        carried.adopted_from = Some(source.into());
        Ok(Some(
            toml::to_string(&carried).expect("claim store serializes"),
        ))
    }

    pub fn prune_dead(&mut self) {
        self.prune_with(|claim| !liveness(claim).is_stale());
    }
}

/// Serializes every read-modify-write against one project: the task markdown files *and*
/// the claim store together.
///
/// It has to span both. The guard in `transition` and the write in `save` are separate
/// steps, so a lock over the claim store alone leaves a takeover race in the gap between
/// them. And `note`, whatever its append-only meaning, rewrites the whole markdown file at
/// the storage layer, so an unserialized note can clobber a concurrent status change.
///
/// The lock is its own file because `atomic_write` replaces the store's inode by rename:
/// locking the store itself would leave each writer holding a lock on a file no longer at
/// that path. A process that dies holding it has it released by the kernel, so there is no
/// stale-lock recovery path.
#[derive(Debug)]
pub struct MutationLock {
    _file: std::fs::File,
    wait: std::time::Duration,
}

impl MutationLock {
    pub fn path_with(prefix: &str, get: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf> {
        Ok(ClaimStore::path_with(prefix, get)?.with_file_name(format!("{prefix}.lock")))
    }

    pub fn path_for(prefix: &str) -> Result<PathBuf> {
        // A closure, for the same higher-ranked-lifetime reason as `ClaimStore::path_for`.
        Self::path_with(prefix, |key| std::env::var_os(key))
    }

    pub fn wait(&self) -> std::time::Duration {
        self.wait
    }

    pub fn acquire(prefix: &str) -> Result<MutationLock> {
        Self::acquire_project(prefix, None)
    }

    pub fn acquire_project(prefix: &str, records: Option<&Path>) -> Result<MutationLock> {
        let lock = Self::acquire_with_notice(
            &Self::path_for(prefix)?,
            &format!("prefix {prefix}"),
            records,
        )?;
        crate::timing::record_prefix_wait(lock.wait);
        Ok(lock)
    }

    pub fn acquire_with_notice(
        path: &Path,
        scope: &str,
        records: Option<&Path>,
    ) -> Result<MutationLock> {
        let file = Self::open(path)?;
        let wait = wait::lock(&file, path, scope, records)
            .map_err(|error| Error::Io(format!("locking {}: {error}", path.display())))?;
        Ok(MutationLock { _file: file, wait })
    }

    pub fn acquire_at(path: &Path) -> Result<MutationLock> {
        let file = Self::open(path)?;
        file.lock()
            .map_err(|error| Error::Io(format!("locking {}: {error}", path.display())))?;
        Ok(MutationLock {
            _file: file,
            wait: std::time::Duration::ZERO,
        })
    }

    fn open(path: &Path) -> Result<std::fs::File> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        Ok(std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?)
    }
}

/// Hours a claim whose liveness cannot be established stays live. It applies *only* on the
/// unverifiable path: a confirmed-live process outlives it, and a confirmed-dead one gets
/// no grace at all.
pub const TTL_HOURS: i64 = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Liveness {
    Live,
    Stale(String),
    /// Judged through a PID view other than the one that recorded the pid, or where
    /// either is unknown (docs/ownership.md). Protected like `Live`: only `Stale`
    /// permits pruning, takeover without `--force`, or releasing holds.
    Unverifiable(String),
}

impl Liveness {
    pub fn is_stale(&self) -> bool {
        matches!(self, Liveness::Stale(_))
    }
}

/// Every claim in scope, with its liveness verdict, and every park entry, read once per
/// command.
#[derive(Debug, Default)]
pub struct ClaimSnapshot {
    by_id: BTreeMap<String, (Claim, Liveness)>,
    parks: BTreeMap<String, Park>,
    escalations: BTreeMap<String, Escalation>,
    store_paths: BTreeMap<String, PathBuf>,
    /// Pin checks per park key, filled by `evaluate_park_validities` for the parks that
    /// declare pins; empty until a read asks.
    validities: BTreeMap<String, ParkValidity>,
}

impl ClaimSnapshot {
    pub fn load<'a>(prefixes: impl Iterator<Item = &'a str>) -> Result<ClaimSnapshot> {
        let paths = prefixes
            .map(ClaimStore::path_for)
            .collect::<Result<Vec<_>>>()?;
        Self::load_from_paths(paths.into_iter())
    }

    pub(crate) fn load_at(
        prefixes: impl Iterator<Item = impl AsRef<str>>,
        now: time::OffsetDateTime,
    ) -> Result<ClaimSnapshot> {
        let paths = prefixes
            .map(|prefix| ClaimStore::path_for(prefix.as_ref()))
            .collect::<Result<Vec<_>>>()?;
        Self::load_from_paths_at(paths.into_iter(), now)
    }

    /// The path form, so a test can point at a file without setting the environment.
    pub fn load_from_paths(paths: impl Iterator<Item = PathBuf>) -> Result<ClaimSnapshot> {
        Self::load_from_paths_with(paths, liveness)
    }

    fn load_from_paths_at(
        paths: impl Iterator<Item = PathBuf>,
        now: time::OffsetDateTime,
    ) -> Result<ClaimSnapshot> {
        let boot = boot_id();
        let view = crate::pidview::current();
        Self::load_from_paths_with(paths, |claim| {
            liveness_with(claim, now, boot.as_deref(), view.as_ref(), proc_stat)
        })
    }

    fn load_from_paths_with(
        paths: impl Iterator<Item = PathBuf>,
        observe: impl Fn(&Claim) -> Liveness,
    ) -> Result<ClaimSnapshot> {
        let mut by_id = BTreeMap::new();
        let mut parks = BTreeMap::new();
        let mut escalations = BTreeMap::new();
        let mut store_paths = BTreeMap::new();
        for path in paths {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                store_paths.insert(stem.to_string(), path.clone());
            }
            let store = ClaimStore::load_from(&path)?;
            for (id, claim) in store.iter() {
                by_id.insert(id.clone(), (claim.clone(), observe(claim)));
            }
            for (id, park) in store.parks() {
                parks.insert(id.clone(), park.clone());
            }
            for (id, escalation) in store.escalations() {
                escalations.insert(id.clone(), escalation.clone());
            }
        }
        Ok(ClaimSnapshot {
            by_id,
            parks,
            escalations,
            store_paths,
            validities: BTreeMap::new(),
        })
    }

    /// The literal form, for tests that need a snapshot without files.
    #[cfg(test)]
    pub fn from_parts(
        by_id: BTreeMap<String, (Claim, Liveness)>,
        parks: BTreeMap<String, Park>,
        escalations: BTreeMap<String, Escalation>,
    ) -> ClaimSnapshot {
        ClaimSnapshot {
            by_id,
            parks,
            escalations,
            store_paths: BTreeMap::new(),
            validities: BTreeMap::new(),
        }
    }

    /// A snapshot whose pin checks are the given ones, for tests of readers that only
    /// branch on them.
    #[cfg(test)]
    pub fn with_validities(mut self, validities: BTreeMap<String, ParkValidity>) -> ClaimSnapshot {
        self.validities = validities;
        self
    }

    /// Checks the pins of every park that declares any, once for this read: one `PinCache`
    /// serves them all, and a park without pins costs no Git call. Run after the repairs
    /// that drop or hand off parks, so a park the read no longer shows is not checked.
    /// `current_host` is the host the read runs on; pins of parks written elsewhere are
    /// unknown, not stale.
    pub fn evaluate_park_validities(&mut self, registry: &Registry, current_host: &str) {
        let mut cache = PinCache::new();
        self.validities = self
            .parks
            .iter()
            .filter_map(|(key, park)| {
                let id = TaskId::parse(key).ok();
                cache
                    .evaluate_park(id.as_ref(), park, registry, current_host)
                    .map(|validity| (key.clone(), validity))
            })
            .collect();
    }

    pub fn park_validity(&self, id: &TaskId) -> Option<&ParkValidity> {
        self.park_validity_by_key(&id.to_string())
    }

    /// For a store key that need not be a task id.
    pub fn park_validity_by_key(&self, key: &str) -> Option<&ParkValidity> {
        self.validities.get(key)
    }

    /// Derive and lazily repair local linked user parks whose durable decision has been resolved
    /// (including resolutions synced from another host) or whose task is now closed.
    /// Re-verifies under the project's lock that the store still holds the exact same linked
    /// `waiting_on == user` park so a newer handoff on another decision is never overwritten.
    pub fn repair_resolved_parks(
        &mut self,
        tasks: &[crate::model::Task],
        warnings: &mut Vec<String>,
    ) {
        self.apply_resolved_parks(tasks, Some(warnings));
    }

    /// Derive the same linked handoffs for a read that leaves the store untouched.
    pub(crate) fn observe_resolved_parks(&mut self, tasks: &[crate::model::Task]) {
        self.apply_resolved_parks(tasks, None);
    }

    fn apply_resolved_parks(
        &mut self,
        tasks: &[crate::model::Task],
        mut repair_warnings: Option<&mut Vec<String>>,
    ) {
        enum Repair {
            Remove,
            Handoff { at: String },
        }
        let mut repairs: Vec<(TaskId, String, Repair)> = Vec::new();
        for task in tasks {
            let key = task.id.to_string();
            let Some(park) = self.parks.get(&key) else {
                continue;
            };
            if park.waiting_on != WaitingOn::User {
                continue;
            }
            let Some(did) = park.decision_id.clone() else {
                continue;
            };
            if !task.status.is_open() {
                repairs.push((task.id.clone(), did, Repair::Remove));
            } else if let Some((res_entry, _)) = crate::decisions::find_resolution(task, &did) {
                repairs.push((
                    task.id.clone(),
                    did,
                    Repair::Handoff {
                        at: res_entry.at.clone(),
                    },
                ));
            }
        }

        for (task_id, did, repair) in repairs {
            let key = task_id.to_string();
            match &repair {
                Repair::Remove => {
                    self.parks.remove(&key);
                }
                Repair::Handoff { at } => {
                    if let Some(park) = self.parks.get_mut(&key) {
                        park.waiting_on = WaitingOn::Agent;
                        park.decision_id = None;
                        park.at = at.clone();
                    }
                }
            }
            let Some(warnings) = repair_warnings.as_deref_mut() else {
                continue;
            };
            let Some(store_path) = self.store_paths.get(&task_id.prefix).cloned() else {
                continue;
            };
            let lock_path = store_path.with_file_name(format!("{}.lock", task_id.prefix));
            let result: Result<()> = (|| {
                let _lock = MutationLock::acquire_at(&lock_path)?;
                let mut store = ClaimStore::load_from(&store_path)?;
                let still_matches = store.park(&task_id).is_some_and(|park| {
                    park.waiting_on == WaitingOn::User
                        && park.decision_id.as_deref() == Some(did.as_str())
                });
                if !still_matches {
                    return Ok(());
                }
                match &repair {
                    Repair::Remove => {
                        store.remove_park(&task_id);
                    }
                    Repair::Handoff { at } => {
                        if let Some(mut park) = store.park(&task_id).cloned() {
                            park.waiting_on = WaitingOn::Agent;
                            park.decision_id = None;
                            park.at = at.clone();
                            store.insert_park(&task_id, park);
                        }
                    }
                }
                store.save()
            })();
            if let Err(err) = result {
                warnings.push(format!(
                    "{task_id}: derived linked-park handoff for resolved decision {did}, but local store repair failed ({err})"
                ));
            }
        }
    }

    pub fn park(&self, id: &TaskId) -> Option<&Park> {
        self.parks.get(&id.to_string())
    }

    pub fn parks(&self) -> impl Iterator<Item = (&String, &Park)> {
        self.parks.iter()
    }

    pub fn escalation(&self, id: &TaskId) -> Option<&Escalation> {
        self.escalations.get(&id.to_string())
    }

    pub fn get(&self, id: &TaskId) -> Option<&(Claim, Liveness)> {
        self.by_id.get(&id.to_string())
    }

    /// The claim on `id` unless it is stale: `Live` and `Unverifiable` both hold.
    pub fn held(&self, id: &TaskId) -> Option<&Claim> {
        match self.get(id) {
            Some((claim, liveness)) if !liveness.is_stale() => Some(claim),
            _ => None,
        }
    }

    /// Every claim with its liveness verdict, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (&String, &(Claim, Liveness))> {
        self.by_id.iter()
    }

    pub fn stale(&self) -> impl Iterator<Item = (&String, &Claim, &String)> {
        self.by_id
            .iter()
            .filter_map(|(id, (claim, live))| match live {
                Liveness::Stale(why) => Some((id, claim, why)),
                _ => None,
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcStat {
    NotFound,
    /// The process may exist; we could not tell. Not evidence of death.
    Unreadable,
    Found {
        state: char,
        starttime: u64,
    },
}

/// The `comm` field can contain spaces and parentheses, so fields are taken from after the
/// *last* `)`: in that remainder, state is field 1 and start time is field 20 (fields 3 and
/// 22 of the whole line).
pub fn parse_proc_stat(line: &str) -> ProcStat {
    let Some((_, rest)) = line.rsplit_once(") ") else {
        return ProcStat::Unreadable;
    };
    let fields: Vec<&str> = rest.split_whitespace().collect();
    match (
        fields.first().and_then(|s| s.chars().next()),
        fields.get(19).and_then(|s| s.parse().ok()),
    ) {
        (Some(state), Some(starttime)) => ProcStat::Found { state, starttime },
        _ => ProcStat::Unreadable,
    }
}

pub fn proc_stat(pid: u32) -> ProcStat {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(text) => parse_proc_stat(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => ProcStat::NotFound,
        Err(_) => ProcStat::Unreadable,
    }
}

pub fn boot_id() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .ok()
        .map(|id| id.trim().to_string())
}

/// The process evidence a claim write records (docs/ownership.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub pid: Option<u32>,
    pub pid_start: Option<u64>,
    pub boot_id: Option<String>,
    pub pid_view: Option<String>,
}

impl Evidence {
    pub fn of(claim: &Claim) -> Evidence {
        Evidence {
            pid: claim.pid,
            pid_start: claim.pid_start,
            boot_id: claim.boot_id.clone(),
            pid_view: claim.pid_view.clone(),
        }
    }
}

/// What a claim write records. `own` is the caller's existing claim when this write
/// continues it (a heartbeat), and `None` for a fresh acquisition or a takeover. A view is
/// recorded only when this write establishes the pid in a known view. Exported pids
/// establish one only in the initial PID namespace, because no numeric match can prove an
/// inherited number's namespace. A heartbeat that establishes nothing keeps
/// the recorded evidence unless it reports a different pid ('s table), or that evidence
/// already reads stale from this view: keeping a dead pid would write the owner's own claim
/// stale, free for anyone to take.
///
/// A pid this view refutes is no liveness handle, and the write records a pid-less (TTL)
/// claim instead, heartbeat or not: pid 0, a Unix session id this procfs numbers and
/// finds gone or a zombie, or an exported pid gone or a zombie in the initial namespace,
/// which numbers every process. Recorded without a view it would read `Unverifiable`
/// everywhere and be held until reboot, and a zombie recorded with one would read `Stale`
/// at once (tasks-f11052). An exported pid missing from any other view may be an outer
/// namespace's, so its absence refutes nothing. A recorded pid 0 is never kept either.
pub fn evidence(
    me: &Identity,
    own: Option<&Claim>,
    view: Option<&crate::pidview::PidView>,
    boot_id: Option<String>,
    now: time::OffsetDateTime,
    stat: impl Fn(u32) -> ProcStat,
) -> Evidence {
    let boot_id_now = boot_id.clone();
    let pid = me.pid.map(|(pid, _)| pid);
    let read = match &me.proof {
        Some(_) => None,
        None => pid.map(&stat),
    };
    let gone = matches!(
        read,
        Some(ProcStat::NotFound | ProcStat::Found { state: 'Z', .. })
    );
    let refuted = match me.pid {
        Some((0, _)) => true,
        Some((_, PidSource::UnixSession)) => gone,
        Some((_, PidSource::Exported)) => view.is_some_and(|view| view.is_initial()) && gone,
        Some((_, PidSource::Relay | PidSource::Continued)) | None => false,
    };
    if refuted {
        return Evidence {
            pid: None,
            pid_start: None,
            boot_id,
            pid_view: None,
        };
    }
    let start = match &me.proof {
        Some(proof) => Some(proof.pid_start),
        None => match read {
            Some(ProcStat::Found { starttime, .. }) => Some(starttime),
            _ => None,
        },
    };
    let established = match me.pid {
        Some((_, PidSource::Relay)) => true,
        Some((_, PidSource::UnixSession)) => start.is_some(),
        Some((_, PidSource::Exported)) => {
            view.is_some_and(|view| view.is_initial()) && start.is_some()
        }
        Some((_, PidSource::Continued)) | None => false,
    };
    let fresh = Evidence {
        pid,
        pid_start: start,
        boot_id: match &me.proof {
            Some(proof) => Some(proof.boot_id.clone()),
            None => boot_id,
        },
        pid_view: view.filter(|_| established).map(|view| view.to_string()),
    };
    match own {
        Some(own)
            if fresh.pid_view.is_none()
                && own.pid != Some(0)
                && (pid.is_none() || pid == own.pid)
                && !liveness_with(own, now, boot_id_now.as_deref(), view, &stat).is_stale() =>
        {
            Evidence::of(own)
        }
        _ => fresh,
    }
}

pub fn liveness(claim: &Claim) -> Liveness {
    liveness_with(
        claim,
        time::OffsetDateTime::now_utc(),
        boot_id().as_deref(),
        crate::pidview::current().as_ref(),
        proc_stat,
    )
}

pub fn liveness_with(
    claim: &Claim,
    now: time::OffsetDateTime,
    boot_id: Option<&str>,
    view: Option<&crate::pidview::PidView>,
    stat: impl Fn(u32) -> ProcStat,
) -> Liveness {
    let ttl = || match crate::time::parse(&claim.seen) {
        Ok(seen) if now - seen <= time::Duration::hours(TTL_HOURS) => Liveness::Live,
        Ok(seen) => Liveness::Stale(format!(
            "not seen for {}h",
            (now - seen).whole_hours().max(0)
        )),
        Err(_) => Liveness::Live,
    };

    let Some(pid) = claim.pid else { return ttl() };
    // A reboot ends every view, so it needs no view check (rule 1).
    if let (Some(current), Some(recorded)) = (boot_id, &claim.boot_id)
        && current != recorded
    {
        return Liveness::Stale("recorded on an earlier boot".into());
    }
    let recorded_view = match &claim.pid_view {
        None => return Liveness::Unverifiable("PID view not established when recorded".into()),
        Some(raw) => match crate::pidview::PidView::parse(raw) {
            Some(parsed) => parsed,
            None => return Liveness::Unverifiable("recorded PID view unreadable".into()),
        },
    };
    let Some(current_view) = view else {
        return Liveness::Unverifiable("this command cannot establish its PID view".into());
    };
    if recorded_view != *current_view {
        return Liveness::Unverifiable("recorded in another PID view".into());
    }
    if boot_id.is_none() || claim.boot_id.is_none() {
        return ttl();
    }
    match stat(pid) {
        ProcStat::NotFound => Liveness::Stale(format!("pid {pid} is gone")),
        ProcStat::Unreadable => ttl(),
        ProcStat::Found { state: 'Z', .. } => Liveness::Stale(format!("pid {pid} is a zombie")),
        ProcStat::Found { starttime, .. } => match claim.pid_start {
            Some(recorded) if recorded != starttime => {
                Liveness::Stale(format!("pid {pid} was reused by another process"))
            }
            Some(_) => Liveness::Live,
            None => ttl(),
        },
    }
}

/// A resolution that may be carried rather than raised. docs/ownership.md: an identity error is
/// deferred across the two steps where a right to act can be established without it, and
/// raised the moment acquisition is reached.
pub enum Resolution {
    Resolved(Identity),
    Failed(Error),
}

impl Resolution {
    pub fn identity(&self) -> Option<&Identity> {
        match self {
            Resolution::Resolved(identity) => Some(identity),
            Resolution::Failed(_) => None,
        }
    }

    /// Acquisition, including every takeover: `--force` displaces an owner but never
    /// substitutes for one, so there is nothing to record without a resolved identity.
    pub fn require(self) -> Result<Identity> {
        match self {
            Resolution::Resolved(identity) => Ok(identity),
            Resolution::Failed(error) => Err(error),
        }
    }
}

pub fn resolve_identity(
    host: &crate::config::HostConfig,
    warnings: &mut Vec<String>,
) -> Resolution {
    match identity(host, warnings) {
        Ok(identity) => Resolution::Resolved(identity),
        Err(error) => Resolution::Failed(error),
    }
}

/// The identity to record when ownership was established by **proof alone** — the claim's
/// own. docs/ownership.md: `existing.session` is never rewritten, so a claim keeps the identity it
/// was created with, and enabling relay mid-flight cannot re-key a natively-held claim.
///
/// This is deliberately *not* used when the resolved identity already matched the claim.
/// That path keeps using the freshly resolved identity, exactly as today, because the two
/// agree on the session anyway and the fresh one carries current fields — a repeated
/// `start` must still be able to replace a stale pid with the one this session supplies,
/// and a native level's `tagged` form (`codex:<id>` for a claim whose session is the raw
/// id) must still reach the park and escalation records that `tests/cli.rs` asserts.
pub fn continuation_identity(claim: &Claim) -> Identity {
    Identity {
        session: claim.session.clone(),
        root_session: claim.root_session.clone(),
        tagged: claim.session.clone(),
        pid: claim.pid.map(|pid| (pid, PidSource::Continued)),
        proof: match (claim.pid_start, &claim.boot_id) {
            (Some(pid_start), Some(boot_id)) => Some(Proof {
                pid_start,
                boot_id: boot_id.clone(),
                host: claim.host.clone(),
            }),
            _ => None,
        },
    }
}

/// Direct a held-claim resolution error to explicit owner recovery without exposing IDs.
/// A stored session may equal the other native input in a malformed-value diagnostic.
pub fn name_the_claim(error: Error, held: Option<&str>) -> Error {
    match held {
        Some(_) => Error::Config(format!(
            "{error}; inspect tasks show for the existing claim's exact session identity"
        )),
        None => error,
    }
}

/// Whether `claim_session` names the session `session_id` of `harness`. The same session is
/// written more than one way across the levels: natively a Claude claim stores the raw id,
/// its tagged form is `claude:<id>`, and a relay agent id is `claude-code:<id>`. Exactly
/// those known forms compare equal; any other difference is a real mismatch, never a
/// change of notation.
fn same_session(claim_session: &str, harness: &str, session_id: &str) -> bool {
    claim_session == session_id
        || claim_session == format!("{harness}:{session_id}")
        || (harness == "claude-code" && claim_session == format!("claude:{session_id}"))
}

/// Current contract (docs/ownership.md): does this caller own `claim`, proved from the claim's
/// own recorded process handle and the caller's nearest harness session process, whether or
/// not relay could name its session?
pub fn proves_ownership(claim: &Claim, caller: &crate::whoami::Caller) -> bool {
    // The *nearest* harness boundary, not any ancestor: a session nested under the owner
    // has the owner among its ancestors and must still be refused.
    let process = &caller.process;
    if claim.host != process.host
        || claim.boot_id.as_deref() != Some(process.boot_id.as_str())
        || claim.pid != Some(process.pid)
        || claim.pid_start != Some(process.start)
    {
        return false;
    }
    let same = |id: &str| same_session(&claim.session, &caller.harness, id);
    match caller.harness.as_str() {
        // One session per process, so only a contradicting hint refuses.
        "claude-code" | "opencode" => caller.hint.as_deref().is_none_or(same),
        // Workers share their controller's process: only the concrete thread tells them apart.
        "codex" => caller.thread.as_deref().is_some_and(same),
        // Sessions of one process are told apart by their own id.
        _ => caller.hint.as_deref().is_some_and(same),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conditions::{DisplayMode, HostLoad, Presence, RunConditions};
    use std::ffi::OsString;

    #[test]
    fn actions_claim_snapshot_uses_the_supplied_ttl_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("claims.toml");
        let mut store = ClaimStore::load_from(&path).unwrap();
        let id = TaskId::parse("aa-000001").unwrap();
        let claim = claim_of("pidless", None, None);
        let boundary = crate::time::parse(&claim.seen).unwrap() + time::Duration::hours(TTL_HOURS);
        store.insert(&id, claim);
        store.save().unwrap();

        let observed =
            |now| ClaimSnapshot::load_from_paths_at(std::iter::once(path.clone()), now).unwrap();
        assert!(observed(boundary).held(&id).is_some());
        assert!(
            observed(boundary + time::Duration::SECOND)
                .held(&id)
                .is_none()
        );
    }

    fn sample() -> Claim {
        Claim {
            owner: "main".into(),
            session: "s1".into(),
            pid: Some(42),
            pid_start: Some(999),
            boot_id: Some("boot-a".into()),
            pid_view: Some(INIT.to_string()),
            host: "h".into(),
            worktree: "/tmp/wt".into(),
            started: "2026-09-05T08:00:00Z".into(),
            seen: "2026-09-05T08:00:00Z".into(),
            holds: Vec::new(),
            root_session: None,
        }
    }

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> + use<> {
        let owned: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |key| {
            owned
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| OsString::from(v))
        }
    }

    const PROOF_BOOT: &str = "0f9d5a1e-1c2b-4d3e-8f4a-5b6c7d8e9f01";

    fn claim_of(session: &str, pid: Option<u32>, pid_start: Option<u64>) -> Claim {
        Claim {
            owner: "tester".into(),
            session: session.into(),
            pid,
            pid_start,
            boot_id: Some(PROOF_BOOT.into()),
            pid_view: None,
            host: "testhost".into(),
            worktree: "/w".into(),
            started: "2026-09-22T00:00:00Z".into(),
            seen: "2026-09-22T00:00:00Z".into(),
            holds: Vec::new(),
            root_session: None,
        }
    }

    fn caller(harness: &str, pid: u32, start: u64) -> crate::whoami::Caller {
        crate::whoami::Caller {
            harness: harness.into(),
            process: crate::whoami::Process {
                host: "testhost".into(),
                boot_id: PROOF_BOOT.into(),
                pid,
                start,
            },
            hint: None,
            thread: None,
        }
    }

    fn hinted(harness: &str, pid: u32, start: u64, hint: &str) -> crate::whoami::Caller {
        crate::whoami::Caller {
            hint: Some(hint.into()),
            thread: (harness == "codex").then(|| hint.into()),
            ..caller(harness, pid, start)
        }
    }

    #[test]
    fn every_relay_proof_only_case_matches_its_verdict() {
        let mut seen = 0;
        for case in crate::whoami::tests::corpus() {
            let Some(verdict) = case["tasks"]["proofOnly"].as_str() else {
                continue;
            };
            seen += 1;
            let held = &case["tasks"]["claim"];
            let mut claim = claim_of(
                held["session"].as_str().unwrap(),
                Some(held["pid"].as_u64().unwrap() as u32),
                Some(held["pidStart"].as_str().unwrap().parse().unwrap()),
            );
            claim.host = held["host"].as_str().unwrap().into();
            claim.boot_id = Some(held["bootId"].as_str().unwrap().into());
            let answer = crate::whoami::tests::answer(&case).unwrap();
            let proved = answer
                .caller()
                .is_some_and(|caller| proves_ownership(&claim, caller));
            assert_eq!(proved, verdict == "accept", "{}", case["name"]);
        }
        assert!(seen >= 12, "{seen}");
    }

    #[test]
    fn a_codex_proof_needs_the_concrete_thread_not_the_root_hint() {
        let claim = claim_of("codex:s1", Some(42), Some(900));
        assert!(proves_ownership(&claim, &hinted("codex", 42, 900, "s1")));
        assert!(!proves_ownership(&claim, &hinted("codex", 42, 900, "s2")));
        let root_only = crate::whoami::Caller {
            thread: None,
            ..hinted("codex", 42, 900, "s1")
        };
        assert!(!proves_ownership(&claim, &root_only));
        assert!(!proves_ownership(&claim, &caller("codex", 42, 900)));
    }

    #[test]
    fn a_proof_refuses_a_session_nested_under_the_owner() {
        // claude(8) owns the claim; a codex(9) session launched beneath it has 8 among its
        // ancestors, but its *nearest* boundary is 9.
        let claim = claim_of("claude-code:c1", Some(8), Some(800));
        assert!(!proves_ownership(
            &claim,
            &hinted("codex", 9, 900, "claude-code:c1")
        ));
        // A nested Claude Code session that inherits the outer session's id proves nothing.
        assert!(!proves_ownership(
            &claim,
            &hinted("claude-code", 9, 900, "c1")
        ));
    }

    #[test]
    fn a_proof_survives_a_known_representation_change_only() {
        for (stored, expected) in [
            ("c1", true),
            ("claude:c1", true),
            ("claude-code:c1", true),
            ("codex:c1", false),
            ("other", false),
        ] {
            let claim = claim_of(stored, Some(42), Some(900));
            assert_eq!(
                proves_ownership(&claim, &hinted("claude-code", 42, 900, "c1")),
                expected,
                "{stored}"
            );
        }
        // Only Claude Code has the `claude:` form.
        assert!(!proves_ownership(
            &claim_of("claude:s1", Some(42), Some(900)),
            &hinted("codex", 42, 900, "s1")
        ));
    }

    #[test]
    fn a_proof_fails_on_pid_reuse_a_new_boot_or_another_host() {
        let claim = claim_of("codex:s1", Some(42), Some(900));
        let good = hinted("codex", 42, 900, "s1");
        assert!(proves_ownership(&claim, &good));
        assert!(!proves_ownership(&claim, &hinted("codex", 43, 900, "s1")));
        assert!(!proves_ownership(&claim, &hinted("codex", 42, 901, "s1")));
        let mut rebooted = good.clone();
        rebooted.process.boot_id = "22222222-2222-4222-8222-222222222222".into();
        assert!(!proves_ownership(&claim, &rebooted));
        let mut elsewhere = good;
        elsewhere.process.host = "elsewhere".into();
        assert!(!proves_ownership(&claim, &elsewhere));
    }

    #[test]
    fn a_proof_is_unavailable_without_recorded_process_evidence() {
        // Native Claude without CLAUDE_PID, and every Codex claim, carry pid: None.
        let good = hinted("codex", 42, 900, "s1");
        assert!(!proves_ownership(&claim_of("codex:s1", None, None), &good));
        assert!(!proves_ownership(
            &claim_of("codex:s1", Some(42), None),
            &good
        ));
        let mut bootless = claim_of("codex:s1", Some(42), Some(900));
        bootless.boot_id = None;
        assert!(!proves_ownership(&bootless, &good));
    }

    #[test]
    fn a_shared_process_needs_its_own_session_id() {
        for harness in ["agy", "pi"] {
            let claim = claim_of(&format!("{harness}:conv-1"), Some(42), Some(900));
            let proves = |caller| proves_ownership(&claim, &caller);
            assert!(proves(hinted(harness, 42, 900, "conv-1")), "{harness}");
            assert!(!proves(hinted(harness, 42, 900, "conv-2")), "{harness}");
            assert!(!proves(caller(harness, 42, 900)), "{harness}");
        }
        let claim = claim_of("opencode:o1", Some(42), Some(900));
        assert!(proves_ownership(&claim, &caller("opencode", 42, 900)));
    }

    #[test]
    fn a_continuation_identity_is_the_claims_own() {
        let claim = claim_of("codex:s1", Some(42), Some(900));
        let me = continuation_identity(&claim);
        assert_eq!(me.session, "codex:s1");
        assert_eq!(me.tagged, "codex:s1");
        assert_eq!(me.pid, Some((42, PidSource::Continued)));
        let proof = me.proof.unwrap();
        assert_eq!(proof.pid_start, 900);
        assert_eq!(proof.boot_id, PROOF_BOOT);
        assert_eq!(proof.host, "testhost");

        // A claim with no recorded proof yields an identity with none.
        let pidless = continuation_identity(&claim_of("codex:s1", None, None));
        assert_eq!(pidless.pid, None);
        assert!(pidless.proof.is_none());
    }

    fn relay_off() -> impl FnOnce() -> Result<Option<crate::whoami::Resolved>> {
        || Ok(None)
    }

    fn relay_resolves(session: &str) -> impl FnOnce() -> Result<Option<crate::whoami::Resolved>> {
        let session = session.to_string();
        move || {
            Ok(Some(crate::whoami::Resolved {
                session,
                root_session: None,
                process: crate::whoami::Process {
                    host: "testhost".into(),
                    boot_id: "boot".into(),
                    pid: 42,
                    start: 900,
                },
            }))
        }
    }

    #[test]
    fn a_ladder_explicit_pair_short_circuits_the_relay_level() {
        let identity = identity_from(
            env_of(&[("TASKS_SESSION", "explicit"), ("TASKS_SESSION_PID", "7")]),
            Some(11),
            || panic!("the relay level must not run when TASKS_SESSION is set"),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(identity.session, "explicit");
        assert_eq!(identity.pid, Some((7, PidSource::Exported)));
        assert!(identity.proof.is_none());
    }

    #[test]
    fn a_ladder_relay_level_beats_the_native_variables() {
        let identity = identity_from(
            env_of(&[("CLAUDE_CODE_SESSION_ID", "raw")]),
            Some(11),
            relay_resolves("claude-code:raw"),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(identity.session, "claude-code:raw");
        assert_eq!(identity.tagged, "claude-code:raw");
        assert_eq!(identity.pid, Some((42, PidSource::Relay)));
        let proof = identity.proof.unwrap();
        assert_eq!(proof.pid_start, 900);
        assert_eq!(proof.boot_id, "boot");
        assert_eq!(proof.host, "testhost");
    }

    #[test]
    fn a_ladder_out_of_scope_leaves_the_native_levels_untouched() {
        let identity = identity_from(
            env_of(&[("CLAUDE_CODE_SESSION_ID", "raw")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(identity.session, "raw");
        assert_eq!(identity.tagged, "claude:raw");
        assert!(identity.proof.is_none());
    }

    #[test]
    fn a_ladder_relay_error_does_not_fall_to_a_lower_level() {
        let error = identity_from(
            env_of(&[("CLAUDE_CODE_SESSION_ID", "raw")]),
            Some(11),
            || Err(Error::Config("relay identity: no match".into())),
            &mut Vec::new(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("no match"), "{error}");
    }

    #[test]
    fn identity_prefers_the_explicit_pair() {
        let id = identity_from(
            env_of(&[
                ("TASKS_SESSION", "explicit"),
                ("TASKS_SESSION_PID", "7"),
                ("CLAUDE_CODE_SESSION_ID", "claude"),
                ("CLAUDE_PID", "9"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(id.session, "explicit");
        assert_eq!(id.pid, Some((7, PidSource::Exported)));
    }

    #[test]
    fn a_codex_session_is_a_level_below_claude_and_above_the_unix_fallback() {
        let mut warnings = Vec::new();
        let codex = identity_from(
            env_of(&[
                ("CODEX_SESSION_ID", "thread-1"),
                ("CODEX_THREAD_ID", "thread-1"),
            ]),
            Some(11),
            relay_off(),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(codex.session, "thread-1", "the raw session matches claims");
        assert_eq!(
            codex.tagged, "codex:thread-1",
            "the provenance key's scheme"
        );
        assert_eq!(
            codex.pid, None,
            "Codex exports no pid: the claim lives by the TTL, not by the command's session leader"
        );
        assert!(warnings.is_empty(), "{warnings:?}");

        let thread_only = identity_from(
            env_of(&[("CODEX_THREAD_ID", "thread-2")]),
            Some(11),
            relay_off(),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(thread_only.tagged, "codex:thread-2");

        let claude = identity_from(
            env_of(&[
                ("CLAUDE_CODE_SESSION_ID", "claude"),
                ("CODEX_SESSION_ID", "thread-1"),
            ]),
            Some(11),
            relay_off(),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(
            claude.tagged, "claude:claude",
            "the Claude level is read first"
        );
    }

    #[test]
    fn delegated_native_identity_is_the_thread() {
        let mut warnings = Vec::new();
        let id = identity_from(
            env_of(&[("CODEX_SESSION_ID", "root"), ("CODEX_THREAD_ID", "worker")]),
            Some(11),
            relay_off(),
            &mut warnings,
        )
        .unwrap();
        assert_eq!(id.session, "worker");
        assert_eq!(id.tagged, "codex:worker");
        assert_eq!(id.pid, None);
        assert!(id.proof.is_none());
        assert!(warnings.is_empty());
    }

    #[test]
    fn delegated_native_values_are_validated_without_leaking() {
        for name in ["CODEX_SESSION_ID", "CODEX_THREAD_ID"] {
            for bad in ["private\nvalue", "private\tvalue", "private\u{7f}value"] {
                let get = |key: &str| match key {
                    k if k == name => Some(OsString::from(bad)),
                    "CODEX_THREAD_ID" => Some("worker".into()),
                    _ => None,
                };
                let error = identity_from(get, Some(11), relay_off(), &mut Vec::new())
                    .unwrap_err()
                    .to_string();
                assert!(
                    error.contains(name) && error.contains("TASKS_SESSION"),
                    "{error}"
                );
                assert!(!error.contains("private"), "{error}");
                let overridden = |key: &str| {
                    if key == "TASKS_SESSION" {
                        Some("owner".into())
                    } else {
                        get(key)
                    }
                };
                assert_eq!(
                    identity_from(overridden, Some(11), relay_off(), &mut Vec::new())
                        .unwrap()
                        .session,
                    "owner"
                );
                let claude = |key: &str| {
                    if key == "CLAUDE_CODE_SESSION_ID" {
                        Some("claude".into())
                    } else {
                        get(key)
                    }
                };
                assert_eq!(
                    identity_from(claude, Some(11), relay_off(), &mut Vec::new())
                        .unwrap()
                        .session,
                    "claude"
                );
            }
        }
        for vars in [
            vec![],
            vec![("CODEX_SESSION_ID", ""), ("CODEX_THREAD_ID", "")],
        ] {
            assert_eq!(
                identity_from(env_of(&vars), Some(11), relay_off(), &mut Vec::new())
                    .unwrap()
                    .session,
                "sid:11"
            );
        }
        assert_eq!(
            identity_from(
                env_of(&[("CODEX_SESSION_ID", "root")]),
                Some(11),
                relay_off(),
                &mut Vec::new()
            )
            .unwrap()
            .session,
            "root"
        );
    }

    #[cfg(unix)]
    #[test]
    fn delegated_native_non_unicode_refuses() {
        use std::os::unix::ffi::OsStringExt;
        for name in ["CODEX_SESSION_ID", "CODEX_THREAD_ID"] {
            let error = identity_from(
                |key| {
                    if key == name {
                        Some(OsString::from_vec(vec![255]))
                    } else if key == "CODEX_THREAD_ID" {
                        Some("worker".into())
                    } else {
                        None
                    }
                },
                Some(11),
                relay_off(),
                &mut Vec::new(),
            )
            .unwrap_err()
            .to_string();
            assert!(
                error.contains(name)
                    && error.contains("not Unicode")
                    && error.contains("TASKS_SESSION")
            );
        }
    }

    #[test]
    fn an_agy_conversation_is_the_native_level_below_codex() {
        let id = identity_from(
            env_of(&[("ANTIGRAVITY_CONVERSATION_ID", "conv-1")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(id.session, "agy:conv-1");
        assert_eq!(id.tagged, "agy:conv-1");
        assert_eq!(id.pid, None);
        assert_eq!(id.root_session, None);
        assert_eq!(id.proof, None);
    }

    #[test]
    fn an_agy_conversation_never_displaces_claude_or_codex() {
        let claude = identity_from(
            env_of(&[
                ("CLAUDE_CODE_SESSION_ID", "c1"),
                ("ANTIGRAVITY_CONVERSATION_ID", "conv-1"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(claude.session, "c1");
        assert_eq!(claude.tagged, "claude:c1");

        let codex = identity_from(
            env_of(&[
                ("CODEX_THREAD_ID", "t1"),
                ("ANTIGRAVITY_CONVERSATION_ID", "conv-1"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(codex.session, "t1");
        assert_eq!(codex.tagged, "codex:t1");

        let all_three = identity_from(
            env_of(&[
                ("CLAUDE_CODE_SESSION_ID", "c1"),
                ("CODEX_THREAD_ID", "t1"),
                ("ANTIGRAVITY_CONVERSATION_ID", "conv-1"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(all_three.session, "c1");
        assert_eq!(all_three.tagged, "claude:c1");

        let claude_with_malformed_agy = identity_from(
            env_of(&[
                ("CLAUDE_CODE_SESSION_ID", "c1"),
                ("ANTIGRAVITY_CONVERSATION_ID", "a\nb"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(claude_with_malformed_agy.session, "c1");
        assert_eq!(claude_with_malformed_agy.tagged, "claude:c1");

        let codex_with_malformed_agy = identity_from(
            env_of(&[
                ("CODEX_THREAD_ID", "t1"),
                ("ANTIGRAVITY_CONVERSATION_ID", "a\nb"),
            ]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(codex_with_malformed_agy.session, "t1");
        assert_eq!(codex_with_malformed_agy.tagged, "codex:t1");
    }

    #[test]
    fn a_malformed_agy_conversation_refuses_when_agy_is_selected() {
        let error = identity_from(
            env_of(&[("ANTIGRAVITY_CONVERSATION_ID", "bad\nvalue")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("ANTIGRAVITY_CONVERSATION_ID"), "{error}");
        assert!(error.contains("TASKS_SESSION"), "{error}");
        assert!(!error.contains("bad"), "{error}");
    }

    #[test]
    fn an_empty_agy_conversation_is_unset() {
        let id = identity_from(
            env_of(&[("ANTIGRAVITY_CONVERSATION_ID", "")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(id.session, "sid:11");
    }

    #[test]
    fn a_level_never_borrows_another_levels_pid() {
        let id = identity_from(
            env_of(&[("CLAUDE_CODE_SESSION_ID", "claude")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(id.session, "claude");
        assert_eq!(
            id.pid, None,
            "a session without its own pid must not be welded to the fallback pid"
        );
    }

    #[test]
    fn falls_back_to_the_unix_session_id() {
        let id = identity_from(env_of(&[]), Some(11), relay_off(), &mut Vec::new()).unwrap();
        assert_eq!(id.session, "sid:11");
        assert_eq!(id.pid, Some((11, PidSource::UnixSession)));
    }

    #[test]
    fn a_zero_session_id_is_refused_rather_than_shared_by_every_shell_in_the_namespace() {
        let error = identity_from(env_of(&[]), Some(0), relay_off(), &mut Vec::new())
            .unwrap_err()
            .to_string();
        assert!(error.contains("TASKS_SESSION"), "{error}");
        assert!(error.contains("outside this PID namespace"), "{error}");
        let explicit = identity_from(
            env_of(&[("TASKS_SESSION", "s")]),
            Some(0),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            explicit.session, "s",
            "an explicit identity never reads sid:0"
        );
    }

    #[test]
    fn an_empty_variable_does_not_count_as_set() {
        let id = identity_from(
            env_of(&[("TASKS_SESSION", "")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            id.session, "sid:11",
            "emptiness is filtered inside the helper"
        );
    }

    #[test]
    fn unresolvable_identity_is_an_error_not_a_shared_placeholder() {
        let error = identity_from(env_of(&[]), None, relay_off(), &mut Vec::new()).unwrap_err();
        assert_eq!(error.kind(), "config");
        let msg = error.to_string();
        assert!(
            msg.contains("TASKS_SESSION") && msg.contains("ANTIGRAVITY_CONVERSATION_ID"),
            "the message names the way out: {error}"
        );
    }

    #[test]
    fn the_lock_serializes_two_writers() {
        use std::sync::{Arc, Barrier};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sci.lock");

        let held = MutationLock::acquire_at(&path).unwrap();
        let ready = Arc::new(Barrier::new(2));
        let waiter = {
            let ready = Arc::clone(&ready);
            let path = path.clone();
            std::thread::spawn(move || {
                ready.wait();
                let _second = MutationLock::acquire_at(&path).unwrap();
                std::time::Instant::now()
            })
        };

        ready.wait();
        std::thread::sleep(std::time::Duration::from_millis(150));
        let released = std::time::Instant::now();
        drop(held);

        assert!(
            waiter.join().unwrap() >= released,
            "the second writer must not enter before the first leaves"
        );
    }

    #[test]
    fn the_lock_is_a_separate_file_from_the_store() {
        let store = ClaimStore::path_with("sci", env_of(&[("XDG_STATE_HOME", "/xdg")])).unwrap();
        let lock = MutationLock::path_with("sci", env_of(&[("XDG_STATE_HOME", "/xdg")])).unwrap();
        assert_ne!(store, lock);
        assert_eq!(lock, PathBuf::from("/xdg/tasks/claims/sci.lock"));
    }

    #[test]
    fn delegated_root_store_roundtrip_and_validation() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("sci.toml");
        let id = TaskId::parse("sci-000001").unwrap();
        for root in [None, Some("codex:root"), Some("codex:codex:x")] {
            let mut store = ClaimStore::load_from(&path).unwrap();
            let mut claim = sample();
            claim.root_session = root.map(String::from);
            store.insert(&id, claim.clone());
            store.save().unwrap();
            let loaded = ClaimStore::load_from(&path).unwrap();
            assert_eq!(loaded.get(&id), Some(&claim));
            assert_eq!(
                continuation_identity(loaded.get(&id).unwrap()).root_session,
                root.map(String::from)
            );
            if root.is_none() {
                assert!(
                    !std::fs::read_to_string(&path)
                        .unwrap()
                        .contains("root_session")
                );
            }
        }
        for root in [
            "codex:",
            "claude:private-root",
            "codex:private\nroot",
            "codex:private\u{7f}root",
        ] {
            let mut store = ClaimStore::load_from(&path).unwrap();
            let mut claim = sample();
            claim.root_session = Some(root.into());
            store.insert(&id, claim);
            store.save().unwrap();
            let error = ClaimStore::load_from(&store.path).unwrap_err().to_string();
            assert!(
                error.contains("root_session") && error.contains(&id.to_string()),
                "{error}"
            );
            assert!(!error.contains("private"), "{error}");
            std::fs::remove_file(&store.path).unwrap();
        }
    }

    #[test]
    fn store_roundtrips_and_is_keyed_by_prefix() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("claims/sci.toml");
        let id = TaskId::parse("sci-000001").unwrap();

        let mut store = ClaimStore::load_from(&path).unwrap();
        assert!(store.get(&id).is_none(), "an absent store loads empty");
        store.insert(&id, sample());
        store.save().unwrap();

        let reloaded = ClaimStore::load_from(&path).unwrap();
        assert_eq!(reloaded.get(&id).unwrap().session, "s1");
        assert_eq!(reloaded.get(&id).unwrap().pid, Some(42));
    }

    #[test]
    fn an_unreadable_store_parent_is_an_io_error() {
        use std::os::unix::fs::PermissionsExt;

        let home = tempfile::tempdir().unwrap();
        let parent = home.path().join("claims");
        let path = parent.join("sci.toml");
        std::fs::create_dir(&parent).unwrap();
        std::fs::write(&path, "claims = {}").unwrap();
        let original = std::fs::metadata(&parent).unwrap().permissions();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = ClaimStore::load_from(&path);
        std::fs::set_permissions(&parent, original).unwrap();

        assert_eq!(result.unwrap_err().kind(), "io");
    }

    #[test]
    fn remove_reports_whether_anything_was_there() {
        let home = tempfile::tempdir().unwrap();
        let mut store = ClaimStore::load_from(&home.path().join("sci.toml")).unwrap();
        let id = TaskId::parse("sci-000001").unwrap();
        store.insert(&id, sample());
        assert!(store.remove(&id).is_some());
        assert!(store.remove(&id).is_none());
    }

    #[test]
    fn path_prefers_xdg_state_home_then_home() {
        assert_eq!(
            ClaimStore::path_with("sci", env_of(&[("XDG_STATE_HOME", "/xdg")])).unwrap(),
            PathBuf::from("/xdg/tasks/claims/sci.toml")
        );
        assert_eq!(
            ClaimStore::path_with("sci", env_of(&[("HOME", "/home/x")])).unwrap(),
            PathBuf::from("/home/x/.local/state/tasks/claims/sci.toml")
        );
        assert_eq!(
            ClaimStore::path_with("sci", env_of(&[]))
                .unwrap_err()
                .kind(),
            "config",
            "no state directory is a typed error, not a silent fallback"
        );
    }

    #[test]
    fn prune_with_drops_exactly_what_the_predicate_rejects() {
        let home = tempfile::tempdir().unwrap();
        let mut store = ClaimStore::load_from(&home.path().join("sci.toml")).unwrap();
        let keep = TaskId::parse("sci-000001").unwrap();
        let go = TaskId::parse("sci-000002").unwrap();
        store.insert(&keep, sample());
        store.insert(
            &go,
            Claim {
                pid: Some(43),
                ..sample()
            },
        );
        store.prune_with(|claim| claim.pid == Some(42));
        assert!(store.get(&keep).is_some());
        assert!(store.get(&go).is_none());
    }

    fn at(s: &str) -> time::OffsetDateTime {
        crate::time::parse(s).unwrap()
    }

    fn seen(when: &str) -> Claim {
        Claim {
            seen: when.into(),
            ..sample()
        }
    }

    fn found(starttime: u64) -> impl Fn(u32) -> ProcStat {
        move |_| ProcStat::Found {
            state: 'S',
            starttime,
        }
    }

    #[test]
    fn a_confirmed_live_process_beats_any_ttl() {
        assert_eq!(
            liveness_with(
                &seen("2026-09-01T00:00:00Z"),
                at("2026-09-05T00:00:00Z"),
                Some("boot-a"),
                Some(&INIT),
                found(999)
            ),
            Liveness::Live,
            "an agent that thinks for days is not dead"
        );
    }

    #[test]
    fn a_confirmed_dead_pid_is_stale_at_once_with_no_grace() {
        assert!(matches!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T00:00:01Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::NotFound
            ),
            Liveness::Stale(_)
        ));
    }

    #[test]
    fn a_recycled_pid_does_not_resurrect_a_claim() {
        assert!(matches!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T00:00:01Z"),
                Some("boot-a"),
                Some(&INIT),
                found(12345)
            ),
            Liveness::Stale(_)
        ));
    }

    #[test]
    fn a_missing_recorded_start_time_takes_the_ttl_path_not_the_reuse_path() {
        let no_evidence = Claim {
            pid_start: None,
            ..seen("2026-09-05T00:00:00Z")
        };
        assert_eq!(
            liveness_with(
                &no_evidence,
                at("2026-09-05T01:00:00Z"),
                Some("boot-a"),
                Some(&INIT),
                found(999)
            ),
            Liveness::Live,
            "inside the TTL"
        );
        assert!(
            matches!(
                liveness_with(
                    &no_evidence,
                    at("2026-09-05T05:00:00Z"),
                    Some("boot-a"),
                    Some(&INIT),
                    found(999)
                ),
                Liveness::Stale(_)
            ),
            "and past it, by TTL rather than by a false reuse verdict"
        );
    }

    #[test]
    fn a_reboot_invalidates_the_pid_and_start_time_pair() {
        assert!(
            matches!(
                liveness_with(
                    &seen("2026-09-05T00:00:00Z"),
                    at("2026-09-05T00:00:01Z"),
                    Some("boot-b"),
                    Some(&INIT),
                    found(999)
                ),
                Liveness::Stale(_)
            ),
            "start time counts ticks since boot, so the pair means nothing across boots"
        );
    }

    #[test]
    fn a_zombie_is_dead() {
        assert!(matches!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T00:00:01Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::Found {
                    state: 'Z',
                    starttime: 999
                }
            ),
            Liveness::Stale(_)
        ));
    }

    #[test]
    fn unreadable_proc_falls_to_ttl_rather_than_reading_as_death() {
        assert_eq!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T03:59:00Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::Unreadable
            ),
            Liveness::Live,
            "a permission failure is not proof of death"
        );
        assert_eq!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T04:00:00Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::Unreadable
            ),
            Liveness::Live,
            "exactly four hours is still inside the TTL"
        );
        assert!(matches!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T04:00:01Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::Unreadable
            ),
            Liveness::Stale(_)
        ));
    }

    #[test]
    fn an_unreadable_boot_id_or_a_pidless_claim_falls_to_ttl() {
        assert_eq!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T01:00:00Z"),
                None,
                Some(&INIT),
                found(999)
            ),
            Liveness::Live
        );
        let pidless = Claim {
            pid: None,
            ..seen("2026-09-05T00:00:00Z")
        };
        assert!(matches!(
            liveness_with(
                &pidless,
                at("2026-09-05T05:00:00Z"),
                Some("boot-a"),
                Some(&INIT),
                found(999)
            ),
            Liveness::Stale(_)
        ));
    }

    #[test]
    fn a_corrupt_timestamp_is_rejected_on_load_rather_than_read_as_stale() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("sci.toml");
        std::fs::write(
            &path,
            "[claims.\"sci-000001\"]\nowner = \"o\"\nsession = \"s\"\nhost = \"h\"\n\
             worktree = \"/w\"\nstarted = \"2026-09-05T00:00:00Z\"\nseen = \"garbage\"\n",
        )
        .unwrap();
        let error = ClaimStore::load_from(&path).unwrap_err();
        assert_eq!(error.kind(), "config");
        assert!(error.to_string().contains("seen"), "{error}");
    }

    #[test]
    fn proc_stat_parses_a_comm_containing_spaces_and_parentheses() {
        assert_eq!(
            parse_proc_stat(
                "7 (weird ) name) S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 4242 x"
            ),
            ProcStat::Found {
                state: 'S',
                starttime: 4242
            },
            "fields are counted from after the LAST ')'"
        );
        assert_eq!(parse_proc_stat("garbage"), ProcStat::Unreadable);
    }

    const A_CLAIM: &str = "[claims.\"sci-000001\"]\nowner = \"o\"\nsession = \"a\"\nhost = \"h\"\n\
        worktree = \"/w\"\nstarted = \"2026-09-09T20:00:00Z\"\nseen = \"2026-09-09T20:00:00Z\"\n";
    const A_PARK: &str = "[parks.\"sci-000002\"]\nowner = \"o\"\nsession = \"claude:x\"\nhost = \"h\"\n\
        worktree = \"/w\"\nat = \"2026-09-09T21:00:00Z\"\nnext_step = \"write §3\"\n\
        waiting_on = \"agent\"\ntitle = \"T\"\n";

    fn store_from(text: &str) -> (tempfile::TempDir, ClaimStore) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sci.toml");
        std::fs::write(&path, text).unwrap();
        let store = ClaimStore::load_from(&path).unwrap();
        (dir, store)
    }

    fn sample_claim() -> Claim {
        Claim {
            owner: "o".into(),
            session: "a".into(),
            pid: None,
            pid_start: None,
            boot_id: None,
            pid_view: None,
            host: "h".into(),
            worktree: "/w".into(),
            started: "2026-09-09T20:00:00Z".into(),
            seen: "2026-09-09T20:00:00Z".into(),
            holds: Vec::new(),
            root_session: None,
        }
    }

    fn sample_park() -> Park {
        Park {
            owner: "o".into(),
            session: "claude:x".into(),
            host: "h".into(),
            worktree: "/w".into(),
            at: "2026-09-09T21:00:00Z".into(),
            next_step: "write §3".into(),
            waiting_on: WaitingOn::Agent,
            reason: None,
            needs: None,
            conditions: None,
            pins: Vec::new(),
            minutes: None,
            decision_id: None,
            awaited_decision: None,
            title: "T".into(),
        }
    }

    #[test]
    fn identity_tags_the_session_by_the_level_that_resolved_it() {
        let explicit = identity_from(
            env_of(&[("TASKS_SESSION", "mine:7")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(explicit.tagged, "mine:7", "verbatim; the caller tags it");
        let claude = identity_from(
            env_of(&[("CLAUDE_CODE_SESSION_ID", "abc-123")]),
            Some(11),
            relay_off(),
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            claude.session, "abc-123",
            "the raw session still matches claims"
        );
        assert_eq!(claude.tagged, "claude:abc-123");
        let unix = identity_from(env_of(&[]), Some(11), relay_off(), &mut Vec::new()).unwrap();
        assert_eq!(unix.tagged, "sid:11");
    }

    #[test]
    fn waiting_on_parses_its_two_values_only() {
        assert_eq!(WaitingOn::parse("user").unwrap(), WaitingOn::User);
        assert_eq!(WaitingOn::parse("agent").unwrap(), WaitingOn::Agent);
        assert!(matches!(
            WaitingOn::parse("nobody"),
            Err(Error::Validation(_))
        ));
    }

    #[test]
    fn reason_parses_its_eight_values_only() {
        for (text, reason) in [
            ("review", Reason::Review),
            ("decision", Reason::Decision),
            ("approval", Reason::Approval),
            ("environment", Reason::Environment),
            ("dependency", Reason::Dependency),
            ("session", Reason::Session),
            ("capability", Reason::Capability),
            ("quiet", Reason::Quiet),
        ] {
            assert_eq!(Reason::parse(text).unwrap(), reason);
            assert_eq!(reason.as_str(), text);
        }
        match Reason::parse("boredom") {
            Err(Error::Validation(detail)) => {
                assert!(
                    detail.contains(
                        "review, decision, approval, environment, dependency, session, capability, quiet"
                    ),
                    "{detail}"
                );
                assert!(detail.contains("\"boredom\""), "{detail}");
            }
            other => panic!("expected a validation error, got {other:?}"),
        }
    }

    #[test]
    fn describe_stop_appends_the_recipe_when_present() {
        let idle = RunConditions {
            host_load: HostLoad::Idle,
            ..RunConditions::default()
        };
        assert_eq!(
            describe_stop(WaitingOn::User, None, None, None, &[]),
            "user"
        );
        assert_eq!(
            describe_stop(WaitingOn::Agent, Some(Reason::Session), None, None, &[]),
            "agent, session"
        );
        assert_eq!(
            describe_stop(
                WaitingOn::User,
                Some(Reason::Quiet),
                Some(&idle),
                Some(50),
                &[]
            ),
            "user, quiet; idle, 50 min"
        );
        let tty = RunConditions {
            display: DisplayMode::Tty,
            ..idle.clone()
        };
        assert_eq!(
            describe_stop(WaitingOn::User, Some(Reason::Quiet), Some(&tty), None, &[]),
            "user, quiet; idle, tty"
        );
        assert_eq!(
            describe_stop(
                WaitingOn::User,
                Some(Reason::Quiet),
                Some(&RunConditions::default()),
                Some(5),
                &[]
            ),
            "user, quiet; 5 min",
            "default conditions add no badge"
        );
        let rich = RunConditions {
            presence: Presence::UserPresent,
            display: DisplayMode::Tty,
            host_load: HostLoad::Idle,
            sessions: Some(crate::conditions::SessionConditions {
                exited: Some(crate::conditions::HarnessScope::Harnesses {
                    harnesses: vec!["claude-code".into(), "codex".into()],
                }),
                idle: None,
            }),
            ..RunConditions::default()
        };
        assert_eq!(
            describe_stop(
                WaitingOn::User,
                Some(Reason::Quiet),
                Some(&rich),
                Some(35),
                &[]
            ),
            "user, quiet; idle, tty, user-present, sessions-exited=claude-code,codex, 35 min"
        );
        let pins = [
            RefPin {
                hold: None,
                project: Some("obs".into()),
                ref_name: "main".into(),
                commit: "5b5be749".repeat(5),
                paths: vec!["src/a.rs".into()],
            },
            RefPin {
                hold: None,
                project: None,
                ref_name: "dev".into(),
                commit: "0123abcd".repeat(5),
                paths: Vec::new(),
            },
        ];
        assert_eq!(
            describe_stop(WaitingOn::Agent, None, None, None, &pins),
            "agent; pin obs:main@5b5be749[src/a.rs], dev@0123abcd"
        );
        assert_eq!(
            describe_stop(
                WaitingOn::User,
                Some(Reason::Quiet),
                Some(&idle),
                Some(50),
                &pins[..1]
            ),
            "user, quiet; idle, 50 min; pin obs:main@5b5be749[src/a.rs]"
        );
    }

    #[test]
    fn park_pins_round_trip_through_the_store() {
        let (dir, mut store) = store_from("");
        let id = TaskId::parse("sci-000007").unwrap();
        let mut park = sample_park();
        park.pins = vec![
            RefPin {
                hold: None,
                project: Some("obs".into()),
                ref_name: "main".into(),
                commit: "5b5be749".repeat(5),
                paths: vec!["src/a.rs".into(), "src/b.rs".into()],
            },
            RefPin {
                hold: None,
                project: None,
                ref_name: "dev".into(),
                commit: "0123abcd".repeat(5),
                paths: Vec::new(),
            },
        ];
        store.insert_park(&id, park.clone());
        store.save().unwrap();
        let path = dir.path().join("sci.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("ref = \"main\""), "{text}");
        let reloaded = ClaimStore::load_from(&path).unwrap();
        assert_eq!(reloaded.park(&id).unwrap().pins, park.pins);
        let unpinned = sample_park();
        store.insert_park(&id, unpinned);
        store.save().unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("pins"));
    }

    #[test]
    fn a_quiet_park_round_trips_its_recipe_and_old_files_load() {
        let (dir, mut store) = store_from(A_PARK);
        let two = TaskId::parse("sci-000002").unwrap();
        assert_eq!(store.park(&two).unwrap().conditions, None);
        assert_eq!(store.park(&two).unwrap().minutes, None);

        let three = TaskId::parse("sci-000003").unwrap();
        store.insert_park(
            &three,
            Park {
                owner: "o".into(),
                session: "a".into(),
                host: "h".into(),
                worktree: "/w".into(),
                at: "2026-09-13T10:00:00Z".into(),
                next_step: "rerun the preflight".into(),
                waiting_on: WaitingOn::User,
                reason: Some(Reason::Quiet),
                needs: Some(Needs::Headless),
                conditions: None,
                pins: Vec::new(),
                minutes: Some(50),
                decision_id: None,
                awaited_decision: None,
                title: "T".into(),
            },
        );
        store.save().unwrap();
        let path = dir.path().join("sci.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("reason = \"quiet\""), "{text}");
        assert!(
            !text.contains("needs ="),
            "the legacy key is never written: {text}"
        );
        assert!(text.contains("display = \"tty\""), "{text}");
        assert!(text.contains("minutes = 50"), "{text}");
        let reloaded = ClaimStore::load_from(&path).unwrap();
        let park = reloaded.park(&three).unwrap();
        assert_eq!(park.needs, None);
        assert_eq!(
            park.conditions,
            Some(RunConditions {
                display: DisplayMode::Tty,
                host_load: HostLoad::Idle,
                ..RunConditions::default()
            })
        );
        assert_eq!(park.minutes, Some(50));
    }

    #[test]
    fn the_store_does_not_police_a_recipe_without_the_quiet_reason() {
        let text = format!("{A_PARK}needs = \"idle\"\nminutes = 20\n");
        let (_dir, store) = store_from(&text);
        let two = TaskId::parse("sci-000002").unwrap();
        let park = store.park(&two).unwrap();
        assert_eq!(park.reason, None);
        assert_eq!(park.needs, None, "normalized on load");
        assert_eq!(
            park.conditions,
            Some(RunConditions {
                host_load: HostLoad::Idle,
                ..RunConditions::default()
            })
        );
        assert_eq!(park.minutes, Some(20));
    }

    /// A legacy quiet park as an older binary wrote it: `needs`, no `conditions`.
    fn legacy_park(id: &str, needs: &str) -> String {
        format!(
            "[parks.\"{id}\"]\nowner = \"o\"\nsession = \"claude:x\"\nhost = \"h\"\n\
             worktree = \"/w\"\nat = \"2026-09-09T21:00:00Z\"\nnext_step = \"rerun\"\n\
             waiting_on = \"user\"\nreason = \"quiet\"\nneeds = \"{needs}\"\nminutes = 30\n\
             title = \"T\"\n"
        )
    }

    #[test]
    fn legacy_store_normalization_survives_unrelated_save() {
        let text = format!(
            "{}{}",
            legacy_park("sci-000004", "headless"),
            legacy_park("sci-000005", "idle")
        );
        let (dir, mut store) = store_from(&text);
        store.insert(&TaskId::parse("sci-000009").unwrap(), sample_claim());
        store.save().unwrap();
        let path = dir.path().join("sci.toml");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("needs ="), "{saved}");

        let reloaded = ClaimStore::load_from(&path).unwrap();
        let headless = reloaded
            .park(&TaskId::parse("sci-000004").unwrap())
            .unwrap()
            .conditions
            .clone()
            .expect("headless park keeps its conditions");
        assert_eq!(headless.display, DisplayMode::Tty);
        assert_eq!(headless.host_load, HostLoad::Idle);
        let idle = reloaded
            .park(&TaskId::parse("sci-000005").unwrap())
            .unwrap()
            .conditions
            .clone()
            .expect("idle park keeps its conditions");
        assert_eq!(idle.display, DisplayMode::Any);
        assert_eq!(idle.host_load, HostLoad::Idle);
    }

    #[test]
    fn carried_renamed_text_normalizes_legacy_headless_park() {
        let (_dir, store) = store_from(&legacy_park("old-000004", "headless"));
        let text = store.carried_renamed_text("old", "new").unwrap();
        assert!(text.contains("display = \"tty\""), "{text}");
        assert!(text.contains("host_load = \"idle\""), "{text}");
        assert!(!text.contains("needs ="), "{text}");
    }

    #[test]
    fn effective_conditions_follow_conditions_then_needs_then_reason() {
        let mut park = sample_park();
        assert_eq!(park.effective_conditions(), None, "no reason, no needs");
        park.reason = Some(Reason::Quiet);
        assert_eq!(
            park.effective_conditions(),
            Some(RunConditions {
                host_load: HostLoad::Idle,
                ..RunConditions::default()
            }),
            "a pre-needs quiet park is an idle run"
        );
        park.needs = Some(Needs::Headless);
        assert_eq!(
            park.effective_conditions().map(|c| c.display),
            Some(DisplayMode::Tty)
        );
        let stored = RunConditions {
            presence: Presence::UserPresent,
            ..RunConditions::default()
        };
        park.conditions = Some(stored.clone());
        assert_eq!(
            park.effective_conditions(),
            Some(stored.clone()),
            "stored wins"
        );
        park.normalize_legacy();
        assert_eq!(park.needs, None);
        assert_eq!(park.conditions, Some(stored));
    }

    #[test]
    fn inserting_a_legacy_park_normalizes_it() {
        let (_dir, mut store) = store_from("");
        let id = TaskId::parse("sci-000006").unwrap();
        let mut park = sample_park();
        park.reason = Some(Reason::Quiet);
        park.needs = Some(Needs::Headless);
        store.insert_park(&id, park);
        let stored = store.park(&id).unwrap();
        assert_eq!(stored.needs, None);
        assert_eq!(
            stored.conditions.as_ref().map(|c| c.display),
            Some(DisplayMode::Tty)
        );
    }

    #[test]
    fn a_park_without_a_reason_loads_and_a_park_with_one_writes_the_key() {
        let (dir, mut store) = store_from(A_PARK);
        let two = TaskId::parse("sci-000002").unwrap();
        assert_eq!(
            store.park(&two).unwrap().reason,
            None,
            "pre-reason store files load"
        );

        let three = TaskId::parse("sci-000003").unwrap();
        store.insert_park(
            &three,
            Park {
                owner: "o".into(),
                session: "a".into(),
                host: "h".into(),
                worktree: "/w".into(),
                at: "2026-09-11T10:00:00Z".into(),
                next_step: "open the sheet".into(),
                waiting_on: WaitingOn::User,
                reason: Some(Reason::Review),
                needs: None,
                conditions: None,
                pins: Vec::new(),
                minutes: None,
                decision_id: None,
                awaited_decision: None,
                title: "T".into(),
            },
        );
        store.save().unwrap();
        let path = dir.path().join("sci.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("reason = \"review\""), "{text}");
        assert_eq!(
            text.matches("reason =").count(),
            1,
            "the reason-less park writes no key: {text}"
        );
        let reloaded = ClaimStore::load_from(&path).unwrap();
        assert_eq!(reloaded.park(&three).unwrap().reason, Some(Reason::Review));
    }

    #[test]
    fn inserting_a_park_displaces_a_claim_on_the_same_id() {
        let (_dir, mut store) = store_from(A_CLAIM);
        let id = TaskId::parse("sci-000001").unwrap();
        store.insert_park(
            &id,
            Park {
                owner: "o".into(),
                session: "a".into(),
                host: "h".into(),
                worktree: "/w".into(),
                at: "2026-09-09T23:00:00Z".into(),
                next_step: "x".into(),
                waiting_on: WaitingOn::User,
                reason: None,
                needs: None,
                conditions: None,
                pins: Vec::new(),
                minutes: None,
                decision_id: None,
                awaited_decision: None,
                title: "T".into(),
            },
        );
        assert!(store.get(&id).is_none(), "one entry per task");
        assert_eq!(store.parks().count(), 1);
    }

    #[test]
    fn park_and_remove_park_read_and_clear_one_entry() {
        let (_dir, mut store) = store_from(A_PARK);
        let id = TaskId::parse("sci-000002").unwrap();
        assert_eq!(
            store.park(&id).map(|p| p.next_step.as_str()),
            Some("write §3")
        );
        assert!(store.remove_park(&id).is_some());
        assert!(store.park(&id).is_none());
        assert!(store.remove_park(&id).is_none());
    }

    #[test]
    fn escalations_round_trip_and_are_independent_of_claims_and_parks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sci.toml");
        let id = TaskId::parse("sci-4f2a9c").unwrap();
        let mut store = ClaimStore::load_from(&path).unwrap();
        assert!(store.carries_nothing());
        store.insert_escalation(
            &id,
            Escalation {
                level: crate::model::Complexity::High,
                at: "2026-09-12T10:00:00Z".into(),
                session: "s:agent-a".into(),
            },
        );
        assert!(!store.carries_nothing());
        store.save().unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[escalations.sci-4f2a9c]"), "{text}");
        assert!(text.contains("level = \"high\""), "{text}");

        let mut store = ClaimStore::load_from(&path).unwrap();
        assert_eq!(
            store.escalation(&id).map(|e| e.level),
            Some(crate::model::Complexity::High)
        );
        // A claim on the same id leaves the escalation alone; so does a park.
        store.insert(&id, sample_claim());
        assert!(store.escalation(&id).is_some());
        store.remove(&id);
        store.insert_park(&id, sample_park());
        assert!(store.escalation(&id).is_some());
        assert!(store.remove_escalation(&id).is_some());
        assert!(store.remove_escalation(&id).is_none());

        let bad =
            "[escalations.sci-4f2a9c]\nlevel = \"high\"\nat = \"yesterday\"\nsession = \"s\"\n";
        std::fs::write(&path, bad).unwrap();
        let error = ClaimStore::load_from(&path).unwrap_err().to_string();
        assert!(
            error.contains("escalation sci-4f2a9c has an unreadable at"),
            "{error}"
        );
    }

    #[test]
    fn a_store_loads_and_saves_claims_and_parks_side_by_side() {
        let (dir, store) = store_from(&format!("{A_CLAIM}{A_PARK}"));
        let claimed = TaskId::parse("sci-000001").unwrap();
        let parked = TaskId::parse("sci-000002").unwrap();
        assert_eq!(store.get(&claimed).map(|c| c.session.as_str()), Some("a"));
        let park = store
            .parks()
            .find(|(id, _)| *id == "sci-000002")
            .map(|(_, park)| park)
            .unwrap();
        assert_eq!(park.next_step, "write §3");
        assert_eq!(park.waiting_on, WaitingOn::Agent);
        assert_eq!(park.title, "T");
        assert!(store.get(&parked).is_none(), "a park is not a claim");

        store.save().unwrap();
        let text = std::fs::read_to_string(dir.path().join("sci.toml")).unwrap();
        assert!(text.contains("[parks.sci-000002]"), "{text}");
        assert!(text.contains("[claims.sci-000001]"), "{text}");
        let reloaded = ClaimStore::load_from(&dir.path().join("sci.toml")).unwrap();
        assert_eq!(reloaded.parks().count(), 1);
        assert_eq!(reloaded.iter().count(), 1);
    }

    #[test]
    fn an_empty_kind_is_absent_from_the_file() {
        let (dir, store) = store_from(A_PARK);
        store.save().unwrap();
        let text = std::fs::read_to_string(dir.path().join("sci.toml")).unwrap();
        assert!(
            !text.contains("claims"),
            "an empty claims map must not write [claims]: {text}"
        );
    }

    #[test]
    fn carried_renamed_text_re_prefixes_ids_and_drops_claims() {
        let (_dir, store) = store_from(&format!(
            "{}{}",
            A_CLAIM.replace("sci-", "old-"),
            A_PARK.replace("sci-", "old-")
        ));
        let text = store.carried_renamed_text("old", "new").unwrap();
        assert!(text.contains("[parks.new-000002]"), "{text}");
        assert!(!text.contains("claims"), "{text}");
        assert!(!text.contains("old-"), "{text}");
        assert!(matches!(
            store.carried_renamed_text("sci", "new"),
            Err(Error::Config(_))
        ));
    }

    #[test]
    fn inserting_a_claim_displaces_a_park_on_the_same_id() {
        let (_dir, mut store) = store_from(A_PARK);
        let id = TaskId::parse("sci-000002").unwrap();
        store.insert(
            &id,
            Claim {
                owner: "o".into(),
                session: "b".into(),
                pid: None,
                pid_start: None,
                boot_id: None,
                pid_view: None,
                host: "h".into(),
                worktree: "/w".into(),
                started: "2026-09-09T22:00:00Z".into(),
                seen: "2026-09-09T22:00:00Z".into(),
                holds: Vec::new(),
                root_session: None,
            },
        );
        assert_eq!(store.parks().count(), 0, "one entry per task");
        assert_eq!(store.get(&id).map(|c| c.session.as_str()), Some("b"));
    }

    #[test]
    fn loading_rejects_an_id_in_both_maps_and_a_bad_park() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sci.toml");
        std::fs::write(
            &path,
            format!("{A_CLAIM}{}", A_PARK.replace("sci-000002", "sci-000001")),
        )
        .unwrap();
        let error = ClaimStore::load_from(&path).unwrap_err().to_string();
        assert!(error.contains("both a claim and a park"), "{error}");

        std::fs::write(&path, A_PARK.replace("2026-09-09T21:00:00Z", "yesterday")).unwrap();
        let error = ClaimStore::load_from(&path).unwrap_err().to_string();
        assert!(error.contains("unreadable at"), "{error}");

        std::fs::write(&path, A_PARK.replace("write §3", "")).unwrap();
        let error = ClaimStore::load_from(&path).unwrap_err().to_string();
        assert!(error.contains("next_step"), "{error}");
    }

    #[test]
    fn the_snapshot_carries_parks() {
        let (dir, _store) = store_from(&format!("{A_CLAIM}{A_PARK}"));
        let snapshot =
            ClaimSnapshot::load_from_paths(std::iter::once(dir.path().join("sci.toml"))).unwrap();
        let parked = TaskId::parse("sci-000002").unwrap();
        assert_eq!(
            snapshot.park(&parked).map(|p| p.session.as_str()),
            Some("claude:x")
        );
        assert!(
            snapshot
                .park(&TaskId::parse("sci-000001").unwrap())
                .is_none()
        );
        assert!(snapshot.held(&parked).is_none());
    }

    #[test]
    fn a_claim_written_before_holds_loads_holding_nothing_and_saves_without_the_key() {
        let (dir, store) = store_from(A_CLAIM);
        let id = TaskId::parse("sci-000001").unwrap();
        assert!(store.get(&id).unwrap().holds.is_empty());
        store.save().unwrap();
        let text = std::fs::read_to_string(dir.path().join("sci.toml")).unwrap();
        assert!(!text.contains("holds"), "{text}");
    }

    #[test]
    fn holds_round_trip_on_a_claim_entry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sci.toml");
        let id = TaskId::parse("sci-000001").unwrap();
        let mut store = ClaimStore::load_from(&path).unwrap();
        store.insert(
            &id,
            Claim {
                holds: vec!["quiet".into()],
                ..sample_claim()
            },
        );
        store.save().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("holds = [\"quiet\"]"), "{text}");
        assert_eq!(
            ClaimStore::load_from(&path)
                .unwrap()
                .get(&id)
                .unwrap()
                .holds,
            ["quiet"]
        );
    }

    const INIT: crate::pidview::PidView = crate::pidview::PidView {
        dev: 5,
        ino: crate::pidview::PROC_PID_INIT_INO,
    };
    const CHILD: crate::pidview::PidView = crate::pidview::PidView {
        dev: 5,
        ino: 4026533720,
    };

    fn ident(pid: Option<(u32, PidSource)>) -> Identity {
        Identity {
            session: "s1".into(),
            tagged: "s1".into(),
            pid,
            proof: None,
            root_session: None,
        }
    }

    /// Just after `sample`'s `seen`, inside the TTL.
    fn t0() -> time::OffsetDateTime {
        at("2026-09-05T08:00:01Z")
    }

    fn boot() -> Option<String> {
        Some("boot-a".into())
    }

    #[test]
    fn an_exported_pid_found_in_the_initial_namespace_records_the_view() {
        let got = evidence(
            &ident(Some((42, PidSource::Exported))),
            None,
            Some(&INIT),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(got.pid_view, Some(INIT.to_string()));
        assert_eq!((got.pid, got.pid_start), (Some(42), Some(999)));
    }

    #[test]
    fn an_exported_pid_records_no_view_outside_the_initial_namespace() {
        // Spec round 2: a colliding ancestor is found, and still establishes nothing.
        let got = evidence(
            &ident(Some((2, PidSource::Exported))),
            None,
            Some(&CHILD),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(got.pid_view, None);
        assert_eq!((got.pid, got.pid_start), (Some(2), Some(999)));
    }

    #[test]
    fn an_exported_pid_not_found_in_the_initial_namespace_or_in_an_unknown_view() {
        let missing = evidence(
            &ident(Some((42, PidSource::Exported))),
            None,
            Some(&INIT),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!(
            (missing.pid, missing.pid_start, missing.pid_view),
            (None, None, None),
            "the initial namespace numbers every pid, so a missing one is refuted"
        );
        let unknown = evidence(
            &ident(Some((42, PidSource::Exported))),
            None,
            None,
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(unknown.pid_view, None);
    }

    #[test]
    fn a_found_session_id_records_the_view_in_any_known_view() {
        let got = evidence(
            &ident(Some((7, PidSource::UnixSession))),
            None,
            Some(&CHILD),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(got.pid_view, Some(CHILD.to_string()));
    }

    #[test]
    fn a_zero_pid_is_recorded_pidless_from_any_source() {
        for source in [PidSource::UnixSession, PidSource::Exported] {
            let got = evidence(
                &ident(Some((0, source))),
                None,
                Some(&CHILD),
                boot(),
                t0(),
                found(999),
            );
            assert_eq!(
                (got.pid, got.pid_start, got.pid_view),
                (None, None, None),
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_gone_or_zombie_session_id_is_recorded_pidless() {
        let zombie = |_| ProcStat::Found {
            state: 'Z',
            starttime: 999,
        };
        for view in [Some(&CHILD), None] {
            let gone = evidence(
                &ident(Some((7, PidSource::UnixSession))),
                None,
                view,
                boot(),
                t0(),
                |_| ProcStat::NotFound,
            );
            assert_eq!((gone.pid, gone.pid_view), (None, None));
            let dead = evidence(
                &ident(Some((7, PidSource::UnixSession))),
                None,
                view,
                boot(),
                t0(),
                zombie,
            );
            assert_eq!(
                (dead.pid, dead.pid_start, dead.pid_view),
                (None, None, None)
            );
        }
    }

    #[test]
    fn an_unreadable_session_id_keeps_its_pid_without_a_view() {
        let got = evidence(
            &ident(Some((7, PidSource::UnixSession))),
            None,
            Some(&CHILD),
            boot(),
            t0(),
            |_| ProcStat::Unreadable,
        );
        assert_eq!((got.pid, got.pid_view), (Some(7), None));
    }

    #[test]
    fn an_exported_pid_missing_outside_the_initial_namespace_keeps_its_pid() {
        // The number may belong to an outer namespace: absence here refutes nothing.
        let got = evidence(
            &ident(Some((42, PidSource::Exported))),
            None,
            Some(&CHILD),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!((got.pid, got.pid_view), (Some(42), None));
    }

    #[test]
    fn an_exported_zombie_in_the_initial_namespace_is_recorded_pidless() {
        let got = evidence(
            &ident(Some((42, PidSource::Exported))),
            None,
            Some(&INIT),
            boot(),
            t0(),
            |_| ProcStat::Found {
                state: 'Z',
                starttime: 999,
            },
        );
        assert_eq!((got.pid, got.pid_start, got.pid_view), (None, None, None));
    }

    #[test]
    fn a_refuted_session_id_replaces_evidence_recorded_with_a_view() {
        let own = Claim {
            pid: Some(7),
            pid_view: Some(INIT.to_string()),
            ..sample()
        };
        let got = evidence(
            &ident(Some((7, PidSource::UnixSession))),
            Some(&own),
            Some(&INIT),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!((got.pid, got.pid_view), (None, None));
    }

    #[test]
    fn a_pidless_heartbeat_never_keeps_a_recorded_pid_zero() {
        // A legacy sid:0 holder recovering with TASKS_SESSION=sid:0 and no pid.
        let own = Claim {
            pid: Some(0),
            pid_view: None,
            ..sample()
        };
        let got = evidence(
            &ident(None),
            Some(&own),
            Some(&CHILD),
            boot(),
            t0(),
            found(1),
        );
        assert_eq!((got.pid, got.pid_view), (None, None));
    }

    #[test]
    fn a_heartbeat_with_a_refuted_pid_drops_the_unverifiable_evidence_it_would_keep() {
        // The owner's earlier write recorded pid 42 with no view: Unverifiable everywhere.
        let own = Claim {
            pid: Some(42),
            pid_view: None,
            ..sample()
        };
        let got = evidence(
            &ident(Some((42, PidSource::Exported))),
            Some(&own),
            Some(&INIT),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!((got.pid, got.pid_start, got.pid_view), (None, None, None));
        let zero = evidence(
            &ident(Some((0, PidSource::UnixSession))),
            Some(&Claim {
                pid: Some(0),
                pid_view: None,
                ..sample()
            }),
            Some(&CHILD),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(zero.pid, None);
    }

    #[test]
    fn a_relay_match_records_the_view_from_its_proof() {
        let me = Identity {
            proof: Some(Proof {
                pid_start: 555,
                boot_id: "boot-r".into(),
                host: "h".into(),
            }),
            ..ident(Some((42, PidSource::Relay)))
        };
        let got = evidence(&me, None, Some(&CHILD), boot(), t0(), |_| {
            ProcStat::NotFound
        });
        assert_eq!(got.pid_view, Some(CHILD.to_string()));
        assert_eq!(
            (got.pid_start, got.boot_id.as_deref()),
            (Some(555), Some("boot-r"))
        );
    }

    fn recorded() -> Claim {
        Claim {
            pid_view: Some(INIT.to_string()),
            ..sample()
        }
    }

    #[test]
    fn an_established_heartbeat_replaces_the_evidence() {
        let got = evidence(
            &ident(Some((43, PidSource::Exported))),
            Some(&recorded()),
            Some(&INIT),
            boot(),
            t0(),
            found(1000),
        );
        assert_eq!((got.pid, got.pid_start), (Some(43), Some(1000)));
        assert_eq!(got.pid_view, Some(INIT.to_string()));
    }

    #[test]
    fn an_unestablished_heartbeat_of_the_same_pid_keeps_the_evidence() {
        // The sandbox heartbeat: same exported pid, child view, so nothing is established.
        let own = recorded();
        let got = evidence(
            &ident(own.pid.map(|pid| (pid, PidSource::Exported))),
            Some(&own),
            Some(&CHILD),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!(got, Evidence::of(&own));
    }

    #[test]
    fn an_unestablished_heartbeat_of_the_same_dead_pid_replaces_stale_evidence() {
        // Row 2 when recorded evidence reads Stale in this view (e.g. recorded in CHILD and
        // now gone there, while this write supplies the same pid unestablished via Exported):
        // keeping own would leave the claim Stale, so fresh unestablished evidence (that pid
        // with no view, Unverifiable) replaces it.
        let own = Claim {
            pid_view: Some(CHILD.to_string()),
            ..sample()
        };
        assert!(
            liveness_with(&own, t0(), Some("boot-a"), Some(&CHILD), |_| {
                ProcStat::NotFound
            })
            .is_stale()
        );
        let got = evidence(
            &ident(own.pid.map(|pid| (pid, PidSource::Exported))),
            Some(&own),
            Some(&CHILD),
            boot(),
            t0(),
            |_| ProcStat::NotFound,
        );
        assert_eq!(
            (got.pid, got.pid_start, got.boot_id, got.pid_view),
            (own.pid, None, boot(), None)
        );
    }

    #[test]
    fn an_unestablished_heartbeat_of_a_new_pid_records_it_without_a_view() {
        let got = evidence(
            &ident(Some((77, PidSource::Exported))),
            Some(&recorded()),
            Some(&CHILD),
            boot(),
            t0(),
            found(31),
        );
        assert_eq!(
            (got.pid, got.pid_start, got.pid_view),
            (Some(77), Some(31), None)
        );
    }

    #[test]
    fn a_heartbeat_without_a_pid_keeps_the_recorded_evidence() {
        let own = recorded();
        let got = evidence(
            &ident(None),
            Some(&own),
            Some(&INIT),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(got, Evidence::of(&own));
    }

    #[test]
    fn a_proof_continuation_keeps_the_claims_evidence() {
        let own = recorded();
        let got = evidence(
            &continuation_identity(&own),
            Some(&own),
            Some(&INIT),
            boot(),
            t0(),
            found(999),
        );
        assert_eq!(got, Evidence::of(&own));
    }

    #[test]
    fn a_claim_from_another_view_is_unverifiable_however_it_would_read() {
        for stat in [
            ProcStat::NotFound,
            ProcStat::Found {
                state: 'S',
                starttime: 12345,
            },
        ] {
            assert_eq!(
                liveness_with(
                    &seen("2026-09-05T00:00:00Z"),
                    at("2026-09-05T00:00:01Z"),
                    Some("boot-a"),
                    Some(&CHILD),
                    |_| stat.clone()
                ),
                Liveness::Unverifiable("recorded in another PID view".into())
            );
        }
    }

    #[test]
    fn an_unverifiable_claim_never_ages_into_stale() {
        assert!(
            matches!(
                liveness_with(
                    &seen("2026-09-01T00:00:00Z"),
                    at("2026-09-05T00:00:00Z"),
                    Some("boot-a"),
                    Some(&CHILD),
                    |_| ProcStat::Unreadable
                ),
                Liveness::Unverifiable(_)
            ),
            "a live owner past four hours keeps its claim against a sandboxed caller"
        );
    }

    #[test]
    fn a_legacy_pid_claim_is_unverifiable_even_when_its_pid_is_gone() {
        let legacy = Claim {
            pid_view: None,
            ..seen("2026-09-05T00:00:00Z")
        };
        assert_eq!(
            liveness_with(
                &legacy,
                at("2026-09-05T00:00:01Z"),
                Some("boot-a"),
                Some(&INIT),
                |_| ProcStat::NotFound
            ),
            Liveness::Unverifiable("PID view not established when recorded".into())
        );
    }

    #[test]
    fn an_unknown_current_view_is_unverifiable() {
        assert_eq!(
            liveness_with(
                &seen("2026-09-05T00:00:00Z"),
                at("2026-09-05T00:00:01Z"),
                Some("boot-a"),
                None,
                |_| ProcStat::NotFound
            ),
            Liveness::Unverifiable("this command cannot establish its PID view".into())
        );
    }

    #[test]
    fn a_malformed_recorded_view_is_unverifiable() {
        let odd = Claim {
            pid_view: Some("garbage".into()),
            ..seen("2026-09-05T00:00:00Z")
        };
        for view in [Some(&INIT), Some(&CHILD), None] {
            assert_eq!(
                liveness_with(
                    &odd,
                    at("2026-09-05T00:00:01Z"),
                    Some("boot-a"),
                    view,
                    |_| ProcStat::NotFound
                ),
                Liveness::Unverifiable("recorded PID view unreadable".into())
            );
        }
    }

    #[test]
    fn a_reboot_is_stale_whatever_the_view() {
        for view in [Some(&INIT), Some(&CHILD), None] {
            let legacy = Claim {
                pid_view: None,
                ..seen("2026-09-05T00:00:00Z")
            };
            assert!(matches!(
                liveness_with(
                    &legacy,
                    at("2026-09-05T00:00:01Z"),
                    Some("boot-b"),
                    view,
                    found(999)
                ),
                Liveness::Stale(_)
            ));
        }
    }

    #[test]
    fn a_pidless_claim_takes_the_ttl_whatever_the_view() {
        let pidless = Claim {
            pid: None,
            pid_view: None,
            ..seen("2026-09-05T00:00:00Z")
        };
        for view in [Some(&INIT), Some(&CHILD), None] {
            assert!(matches!(
                liveness_with(
                    &pidless,
                    at("2026-09-05T05:00:00Z"),
                    Some("boot-a"),
                    view,
                    found(999)
                ),
                Liveness::Stale(_)
            ));
        }
    }

    #[test]
    fn only_stale_is_stale() {
        assert!(Liveness::Stale("x".into()).is_stale());
        assert!(!Liveness::Live.is_stale());
        assert!(!Liveness::Unverifiable("x".into()).is_stale());
    }

    #[test]
    fn prune_keeps_an_unverifiable_claim() {
        let home = tempfile::tempdir().unwrap();
        let mut store = ClaimStore::load_from(&home.path().join("sci.toml")).unwrap();
        let id = TaskId::parse("sci-000001").unwrap();
        // This boot, so the boot rule cannot make it stale; a view no namespace has.
        store.insert(
            &id,
            Claim {
                pid_view: Some("0:1".into()),
                pid: Some(4_194_303),
                boot_id: boot_id(),
                ..sample()
            },
        );
        store.prune_dead();
        assert!(store.get(&id).is_some());
    }

    #[test]
    fn a_heartbeat_does_not_keep_evidence_that_reads_stale_here() {
        // Final review, Important 1: keeping a dead pid makes the owner's own new claim
        // stale, so another session could take it without --force.
        let own = recorded();
        let gone = evidence(&ident(None), Some(&own), Some(&INIT), boot(), t0(), |_| {
            ProcStat::NotFound
        });
        assert_eq!(
            (gone.pid, gone.pid_view),
            (None, None),
            "a pid-less heartbeat after death"
        );
        let rebooted = evidence(
            &ident(None),
            Some(&own),
            Some(&INIT),
            Some("boot-b".into()),
            t0(),
            found(999),
        );
        assert_eq!(
            rebooted.pid, None,
            "evidence from an earlier boot is not kept"
        );
        // Evidence this view cannot judge is still kept: the sandbox heartbeat.
        let elsewhere = evidence(&ident(None), Some(&own), Some(&CHILD), boot(), t0(), |_| {
            ProcStat::NotFound
        });
        assert_eq!(elsewhere, Evidence::of(&own));
    }

    #[test]
    fn awaited_decision_survives_unrelated_save_and_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.toml");
        let uuid = "11111111-1111-4111-8111-111111111111";
        let uuid2 = "22222222-2222-4222-8222-222222222222";
        let mut store = ClaimStore::load_from(&path).unwrap();
        let p1 = TaskId::parse("old-000001").unwrap();
        let p2 = TaskId::parse("old-000003").unwrap();
        let unrelated = TaskId::parse("old-000009").unwrap();
        store.insert_park(
            &p1,
            Park {
                reason: Some(Reason::Dependency),
                awaited_decision: Some(AwaitedDecision {
                    task: "old-000002".into(),
                    decision: uuid.into(),
                }),
                ..sample_park()
            },
        );
        store.insert_park(
            &p2,
            Park {
                reason: Some(Reason::Dependency),
                awaited_decision: Some(AwaitedDecision {
                    task: "other-000009".into(),
                    decision: uuid2.into(),
                }),
                ..sample_park()
            },
        );
        store.save().unwrap();

        let mut reloaded = ClaimStore::load_from(&path).unwrap();
        reloaded.insert(&unrelated, sample());
        reloaded.save().unwrap();

        let after = ClaimStore::load_from(&path).unwrap();
        assert_eq!(
            after.park(&p1).unwrap().awaited_decision,
            Some(AwaitedDecision {
                task: "old-000002".into(),
                decision: uuid.into(),
            })
        );
        assert_eq!(
            after.park(&p2).unwrap().awaited_decision,
            Some(AwaitedDecision {
                task: "other-000009".into(),
                decision: uuid2.into(),
            })
        );

        let renamed_text = after.carried_renamed_text("old", "new").unwrap();
        let renamed_path = dir.path().join("new.toml");
        std::fs::write(&renamed_path, renamed_text).unwrap();
        let renamed = ClaimStore::load_from(&renamed_path).unwrap();
        assert_eq!(
            renamed
                .park(&TaskId::parse("new-000001").unwrap())
                .unwrap()
                .awaited_decision,
            Some(AwaitedDecision {
                task: "new-000002".into(),
                decision: uuid.into(),
            })
        );
        assert_eq!(
            renamed
                .park(&TaskId::parse("new-000003").unwrap())
                .unwrap()
                .awaited_decision,
            Some(AwaitedDecision {
                task: "other-000009".into(),
                decision: uuid2.into(),
            })
        );

        let bad_task = dir.path().join("bad-task.toml");
        std::fs::write(
            &bad_task,
            format!(
                "[parks.old-000001]\nowner = \"o\"\nsession = \"s\"\nhost = \"h\"\nworktree = \"/w\"\nat = \"2026-12-07T00:00:00Z\"\nnext_step = \"go\"\nwaiting_on = \"agent\"\nreason = \"dependency\"\ntitle = \"T\"\n[parks.old-000001.awaited_decision]\ntask = \"not-a-task-id\"\ndecision = \"{uuid}\"\n"
            ),
        )
        .unwrap();
        assert!(matches!(
            ClaimStore::load_from(&bad_task),
            Err(Error::Config(_))
        ));

        let bad_uuid = dir.path().join("bad-uuid.toml");
        std::fs::write(
            &bad_uuid,
            "[parks.old-000001]\nowner = \"o\"\nsession = \"s\"\nhost = \"h\"\nworktree = \"/w\"\nat = \"2026-12-07T00:00:00Z\"\nnext_step = \"go\"\nwaiting_on = \"agent\"\nreason = \"dependency\"\ntitle = \"T\"\n[parks.old-000001.awaited_decision]\ntask = \"old-000002\"\ndecision = \"not-a-uuid\"\n",
        )
        .unwrap();
        assert!(matches!(
            ClaimStore::load_from(&bad_uuid),
            Err(Error::Config(_))
        ));
    }
}
