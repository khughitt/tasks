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

impl RunConditions {
    /// The active requirements as short badges, defaults omitted, in the order `badge_rank`
    /// gives: `idle`, the display, `user-present`, `records-exclusive`, `sessions-exited`,
    /// `sessions-idle`, one `stop:<service>` each, then the host scope.
    pub fn compact_badges(&self) -> Vec<String> {
        let mut badges = Vec::new();
        if self.host_load == HostLoad::Idle {
            badges.push("idle".to_string());
        }
        match self.display {
            DisplayMode::Any => {}
            DisplayMode::Tty => badges.push("tty".into()),
            DisplayMode::TtyPreferred => badges.push("tty-preferred".into()),
            DisplayMode::Wayland => badges.push("wayland".into()),
        }
        if self.presence == Presence::UserPresent {
            badges.push("user-present".into());
        }
        if self.records_exclusive {
            badges.push("records-exclusive".into());
        }
        if let Some(sessions) = &self.sessions {
            for (name, scope) in [("exited", &sessions.exited), ("idle", &sessions.idle)] {
                if let Some(scope) = scope {
                    badges.push(format!("sessions-{name}={}", scope.badge()));
                }
            }
        }
        badges.extend(
            self.stop_services
                .iter()
                .map(|service| format!("stop:{service}")),
        );
        match &self.host_scope {
            HostScope::Current => {}
            HostScope::All => badges.push("host:all".into()),
            HostScope::Named { host } => badges.push(format!("host:{host}")),
        }
        badges
    }
}

impl HarnessScope {
    fn badge(&self) -> String {
        match self {
            HarnessScope::All => "all".into(),
            HarnessScope::Harnesses { harnesses } => harnesses.join(","),
        }
    }
}

/// Where `badge` falls in `compact_badges` order, `None` when it is not a badge, so text
/// written from badges can be recognised without restating the grammar twice.
pub(crate) fn badge_rank(badge: &str) -> Option<u8> {
    let named = |prefix: &str| badge.strip_prefix(prefix).filter(|name| !name.is_empty());
    match badge {
        "idle" => Some(0),
        "tty" | "tty-preferred" | "wayland" => Some(1),
        "user-present" => Some(2),
        "records-exclusive" => Some(3),
        _ if named("sessions-exited=").is_some() => Some(4),
        _ if named("sessions-idle=").is_some() => Some(5),
        _ if named("stop:").is_some() => Some(6),
        _ if named("host:").is_some() => Some(7),
        _ => None,
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_badges_formats_non_defaults_in_order() {
        assert!(RunConditions::default().compact_badges().is_empty());
        let idle = RunConditions {
            host_load: HostLoad::Idle,
            ..RunConditions::default()
        };
        assert_eq!(idle.compact_badges(), ["idle"]);
        let rich = RunConditions {
            presence: Presence::UserPresent,
            display: DisplayMode::Tty,
            host_load: HostLoad::Idle,
            records_exclusive: false,
            sessions: Some(SessionConditions {
                exited: Some(HarnessScope::Harnesses {
                    harnesses: vec!["claude-code".into(), "codex".into()],
                }),
                idle: None,
            }),
            stop_services: vec!["dropbox".into()],
            host_scope: HostScope::All,
        };
        assert_eq!(
            rich.compact_badges(),
            [
                "idle",
                "tty",
                "user-present",
                "sessions-exited=claude-code,codex",
                "stop:dropbox",
                "host:all"
            ]
        );
        let rest = RunConditions {
            display: DisplayMode::Wayland,
            records_exclusive: true,
            sessions: Some(SessionConditions {
                exited: Some(HarnessScope::All),
                idle: Some(HarnessScope::All),
            }),
            stop_services: vec!["a".into(), "b".into()],
            host_scope: HostScope::Named {
                host: "elsewhere".into(),
            },
            ..RunConditions::default()
        };
        assert_eq!(
            rest.compact_badges(),
            [
                "wayland",
                "records-exclusive",
                "sessions-exited=all",
                "sessions-idle=all",
                "stop:a",
                "stop:b",
                "host:elsewhere"
            ]
        );
    }

    #[test]
    fn every_badge_has_a_rank_in_compact_order_and_nothing_else_does() {
        let rest = RunConditions {
            presence: Presence::UserPresent,
            display: DisplayMode::TtyPreferred,
            host_load: HostLoad::Idle,
            records_exclusive: true,
            sessions: Some(SessionConditions {
                exited: Some(HarnessScope::All),
                idle: Some(HarnessScope::Harnesses {
                    harnesses: vec!["codex".into()],
                }),
            }),
            stop_services: vec!["svc".into()],
            host_scope: HostScope::Named { host: "h".into() },
        };
        let ranks: Vec<Option<u8>> = rest
            .compact_badges()
            .iter()
            .map(|badge| badge_rank(badge))
            .collect();
        assert!(ranks.iter().all(Option::is_some), "{ranks:?}");
        assert!(ranks.windows(2).all(|pair| pair[0] <= pair[1]), "{ranks:?}");
        for not_a_badge in [
            "",
            "min",
            "headless",
            "stop:",
            "host:",
            "sessions-idle=",
            "pin",
        ] {
            assert_eq!(badge_rank(not_a_badge), None, "{not_a_badge:?}");
        }
    }
}
