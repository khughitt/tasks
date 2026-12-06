//! Run conditions a quiet park declares for its queued run: who must be present, which
//! display session, how quiet the host, record exclusivity, other agent sessions, services
//! to stop and which hosts the run covers. Tasks declares and displays them; enforcement
//! stays with the host tooling. Every enum is tagged so TOML and JSON round-trip alike.
//! See records docs/specs/2026-12-06-park-run-conditions-design.md §5.1.

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct RunConditions {
    pub presence: Presence,
    pub display: DisplayMode,
    pub host_load: HostLoad,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub records_exclusive: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessions: Option<SessionConditions>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop_services: Vec<String>,
    pub host_scope: HostScope,
}

/// Whether the run needs a person: `user_present` covers both running the command and
/// attending it, and keeps the entry out of an overnight queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    #[default]
    Unattended,
    UserPresent,
}

/// `tty`: the compositor must be stopped (the old `headless`); `tty_preferred`: suggested
/// for cleaner measurements; `wayland`: an active desktop session is required.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    Any,
    Tty,
    TtyPreferred,
    Wayland,
}

/// `idle`: no competing CPU/GPU work; `any`: the run is not compute-constrained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostLoad {
    #[default]
    Any,
    Idle,
}

/// Other harness sessions: `exited` must be closed, `idle` may stay open but quiescent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionConditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exited: Option<HarnessScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle: Option<HarnessScope>,
}

/// Harness names match the `harness` vocabulary in ops `cli.toml`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "scope", rename_all = "snake_case")]
pub enum HarnessScope {
    All,
    Harnesses { harnesses: Vec<String> },
}

/// `current` is the host the park was written on (`Park.host`).
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostScope {
    #[default]
    Current,
    All,
    Named {
        host: String,
    },
}
