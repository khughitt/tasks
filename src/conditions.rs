//! Run conditions a quiet park declares for its queued run: who must be present, which
//! display session, how quiet the host, record exclusivity, other agent sessions, services
//! to stop and which hosts the run covers. Tasks declares and displays them; enforcement
//! stays with the host tooling. Every enum is tagged so TOML and JSON round-trip alike.
//! See records docs/specs/2026-12-06-park-run-conditions-design.md §5.1; `--require` and
//! `quiet --require` read the closed grammar of §5.3 through one token parser.

use crate::error::{Error, Result};
use std::collections::BTreeSet;

/// The harness names `--require sessions-*=` accepts, as ops `cli.toml` declares them.
pub const HARNESSES: [&str; 5] = ["claude-code", "codex", "opencode", "agy", "pi"];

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

    /// Whether the run may be queued overnight: an unattended runner can carry it out on
    /// `current_host`. A person present, a desktop session, or every harness session
    /// closed (which closes the runner itself) rule it out; a scoped exit or quiescent
    /// sessions do not.
    pub fn is_overnight_eligible(&self, park_host: &str, current_host: &str) -> bool {
        self.presence == Presence::Unattended
            && self.display != DisplayMode::Wayland
            && !self
                .sessions
                .as_ref()
                .is_some_and(|sessions| sessions.exited == Some(HarnessScope::All))
            && self.matches_host(park_host, current_host)
    }

    /// Whether the run covers `host`; `Current` is the host the park was written on.
    pub fn matches_host(&self, park_host: &str, host: &str) -> bool {
        match &self.host_scope {
            HostScope::All => true,
            HostScope::Named { host: named } => named == host,
            HostScope::Current => park_host == host,
        }
    }

    /// Whether every term of `filter` holds.
    pub fn matches_filter(&self, filter: &RequireFilter) -> bool {
        filter.0.iter().all(|term| term.matches(self))
    }
}

/// What `tasks quiet --require` selects on: the park grammar, every term of which must
/// hold (all-of). A bare `sessions-idle` or `sessions-exited` matches any such requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireFilter(Vec<Term>);

impl RequireFilter {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One `--require` token, parsed. `None` in a sessions term is the bare token.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    Idle,
    Presence(Presence),
    Display(DisplayMode),
    RecordsExclusive,
    SessionsExited(Option<HarnessScope>),
    SessionsIdle(Option<HarnessScope>),
    StopServices(Vec<String>),
    Host(HostScope),
}

impl Term {
    fn matches(&self, conditions: &RunConditions) -> bool {
        let sessions = conditions.sessions.as_ref();
        match self {
            Term::Idle => conditions.host_load == HostLoad::Idle,
            Term::Presence(presence) => conditions.presence == *presence,
            Term::Display(display) => conditions.display == *display,
            Term::RecordsExclusive => conditions.records_exclusive,
            Term::SessionsExited(wanted) => covers(
                sessions.and_then(|sessions| sessions.exited.as_ref()),
                wanted,
            ),
            Term::SessionsIdle(wanted) => {
                covers(sessions.and_then(|sessions| sessions.idle.as_ref()), wanted)
            }
            Term::StopServices(names) => names
                .iter()
                .all(|name| conditions.stop_services.contains(name)),
            Term::Host(scope) => conditions.host_scope == *scope,
        }
    }
}

/// Whether a declared sessions requirement meets the wanted one: any requirement for the
/// bare token, exactly everything for `all`, and every named harness for a list.
fn covers(declared: Option<&HarnessScope>, wanted: &Option<HarnessScope>) -> bool {
    match (declared, wanted) {
        (None, _) => false,
        (Some(_), None) => true,
        (Some(declared), Some(HarnessScope::All)) => *declared == HarnessScope::All,
        (Some(HarnessScope::All), Some(HarnessScope::Harnesses { .. })) => true,
        (
            Some(HarnessScope::Harnesses {
                harnesses: declared,
            }),
            Some(HarnessScope::Harnesses { harnesses: wanted }),
        ) => wanted.iter().all(|name| declared.contains(name)),
    }
}

const ACCEPTED: &str = "idle, unattended, user-present, tty, tty-preferred, wayland, \
    records-exclusive, sessions-idle[=all|<harness>,...], sessions-exited[=all|<harness>,...], \
    stop-service=<name>,..., host=current|all|<name>";

fn refuse(detail: String) -> Error {
    Error::Validation(format!("--require {detail}"))
}

fn parse_term(token: &str) -> Result<Term> {
    let unknown = || {
        refuse(format!(
            "{token:?} is not a condition; accepted: {ACCEPTED}"
        ))
    };
    let (key, value) = match token.split_once('=') {
        Some((key, value)) => (key, Some(value)),
        None => (token, None),
    };
    match (key, value) {
        ("idle", None) => Ok(Term::Idle),
        ("unattended", None) => Ok(Term::Presence(Presence::Unattended)),
        ("user-present", None) => Ok(Term::Presence(Presence::UserPresent)),
        ("tty", None) => Ok(Term::Display(DisplayMode::Tty)),
        ("tty-preferred", None) => Ok(Term::Display(DisplayMode::TtyPreferred)),
        ("wayland", None) => Ok(Term::Display(DisplayMode::Wayland)),
        ("records-exclusive", None) => Ok(Term::RecordsExclusive),
        ("sessions-idle", value) => Ok(Term::SessionsIdle(parse_scope(token, value)?)),
        ("sessions-exited", value) => Ok(Term::SessionsExited(parse_scope(token, value)?)),
        ("stop-service", Some(names)) => {
            let names = split_names(token, names, is_service_name)?;
            Ok(Term::StopServices(names))
        }
        ("host", Some("current")) => Ok(Term::Host(HostScope::Current)),
        ("host", Some("all")) => Ok(Term::Host(HostScope::All)),
        ("host", Some(name)) => {
            if !is_host_name(name) {
                return Err(refuse(format!(
                    "{token:?}: a host name starts with a letter or digit and holds only \
                     letters, digits, '.', '_' and '-'"
                )));
            }
            Ok(Term::Host(HostScope::Named { host: name.into() }))
        }
        _ => Err(unknown()),
    }
}

/// The scope of a `sessions-*` token: `None` bare, `all`, or the named harnesses sorted.
fn parse_scope(token: &str, value: Option<&str>) -> Result<Option<HarnessScope>> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value == "all" {
        return Ok(Some(HarnessScope::All));
    }
    let harnesses = split_names(token, value, |name| HARNESSES.contains(&name)).map_err(|_| {
        refuse(format!(
            "{token:?}: harnesses are all or a comma list of {}",
            HARNESSES.join(", ")
        ))
    })?;
    Ok(Some(HarnessScope::Harnesses { harnesses }))
}

/// A comma list of names that each pass `valid`, sorted and deduplicated.
fn split_names(token: &str, list: &str, valid: impl Fn(&str) -> bool) -> Result<Vec<String>> {
    let names: BTreeSet<&str> = list.split(',').collect();
    match names.iter().find(|name| !valid(name)) {
        Some(bad) => Err(refuse(format!("{token:?}: {bad:?} is not a valid name"))),
        None => Ok(names.into_iter().map(String::from).collect()),
    }
}

fn is_service_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '@' | '-')
        })
}

fn is_host_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// What `park --reason quiet --require ...` declares. Without any token the run is the
/// ordinary unattended one needing an idle host; with tokens, every axis not named takes
/// its neutral value, so a records-only window is not silently made compute-bound.
pub fn parse_requires(tokens: &[String]) -> Result<RunConditions> {
    if tokens.is_empty() {
        return Ok(RunConditions {
            host_load: HostLoad::Idle,
            ..RunConditions::default()
        });
    }
    let mut conditions = RunConditions::default();
    let mut presence: Option<(Presence, &str)> = None;
    let mut display: Option<(DisplayMode, &str)> = None;
    let mut host: Option<(HostScope, &str)> = None;
    let mut sessions = Sessions::default();
    let mut services = BTreeSet::new();
    for token in tokens {
        match parse_term(token)? {
            Term::Idle => conditions.host_load = HostLoad::Idle,
            Term::RecordsExclusive => conditions.records_exclusive = true,
            Term::Presence(value) => choose(&mut presence, value, token)?,
            Term::Display(value) => choose(&mut display, value, token)?,
            Term::Host(value) => choose(&mut host, value, token)?,
            Term::StopServices(names) => services.extend(names),
            Term::SessionsExited(scope) => sessions
                .exited
                .add(scope.unwrap_or(HarnessScope::All), token),
            Term::SessionsIdle(scope) => {
                sessions.idle.add(scope.unwrap_or(HarnessScope::All), token)
            }
        }
    }
    conditions.presence = presence.map_or(Presence::Unattended, |(value, _)| value);
    conditions.display = display.map_or(DisplayMode::Any, |(value, _)| value);
    conditions.host_scope = host.map_or(HostScope::Current, |(value, _)| value);
    conditions.stop_services = services.into_iter().collect();
    conditions.sessions = sessions.resolve()?;
    Ok(conditions)
}

/// Records the value an axis takes, refusing a second, different one.
fn choose<'a, T: PartialEq>(
    slot: &mut Option<(T, &'a str)>,
    value: T,
    token: &'a str,
) -> Result<()> {
    match slot {
        Some((held, first)) if *held != value => {
            Err(refuse(format!("{token} conflicts with --require {first}")))
        }
        Some(_) => Ok(()),
        None => {
            *slot = Some((value, token));
            Ok(())
        }
    }
}

/// The `all` and named-harness requirements one sessions key collected, with the token
/// that gave each, so a conflict can name both sides.
#[derive(Default)]
struct Requirement<'a> {
    all: Option<&'a str>,
    named: BTreeSet<String>,
    named_token: Option<&'a str>,
}

impl<'a> Requirement<'a> {
    fn add(&mut self, scope: HarnessScope, token: &'a str) {
        match scope {
            HarnessScope::All => self.all = Some(token),
            HarnessScope::Harnesses { harnesses } => {
                self.named.extend(harnesses);
                self.named_token = Some(token);
            }
        }
    }

    fn any(&self) -> Option<&'a str> {
        self.all.or(self.named_token)
    }

    /// `all` and a list on the same key would say two things about one set of sessions.
    fn check_exclusive(&self) -> Result<()> {
        match (self.all, self.named_token) {
            (Some(all), Some(named)) => {
                Err(refuse(format!("{all} conflicts with --require {named}")))
            }
            _ => Ok(()),
        }
    }

    fn scope(self) -> Option<HarnessScope> {
        if self.all.is_some() {
            Some(HarnessScope::All)
        } else if self.named.is_empty() {
            None
        } else {
            Some(HarnessScope::Harnesses {
                harnesses: self.named.into_iter().collect(),
            })
        }
    }
}

#[derive(Default)]
struct Sessions<'a> {
    exited: Requirement<'a>,
    idle: Requirement<'a>,
}

impl Sessions<'_> {
    /// The sessions that may stay open only if none must be closed: closing every session
    /// leaves nothing to be quiescent, and a harness cannot be both closed and quiescent.
    fn resolve(self) -> Result<Option<SessionConditions>> {
        self.exited.check_exclusive()?;
        self.idle.check_exclusive()?;
        if let (Some(all), Some(idle)) = (self.exited.all, self.idle.any()) {
            return Err(refuse(format!("{all} conflicts with --require {idle}")));
        }
        if let (Some(exited), Some(idle)) = (self.exited.named_token, self.idle.named_token)
            && self
                .exited
                .named
                .intersection(&self.idle.named)
                .next()
                .is_some()
        {
            return Err(refuse(format!(
                "{exited} overlaps --require {idle}: a harness cannot be both exited and idle"
            )));
        }
        let (exited, idle) = (self.exited.scope(), self.idle.scope());
        Ok((exited.is_some() || idle.is_some()).then_some(SessionConditions { exited, idle }))
    }
}

/// The terms of `quiet --require`, which take the same tokens as `park --require`.
pub fn parse_require_filter(tokens: &[String]) -> Result<RequireFilter> {
    tokens
        .iter()
        .map(|token| parse_term(token))
        .collect::<Result<Vec<_>>>()
        .map(RequireFilter)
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

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn requires(list: &[&str]) -> RunConditions {
        parse_requires(&tokens(list)).unwrap()
    }

    fn refused(list: &[&str]) -> String {
        match parse_requires(&tokens(list)) {
            Err(crate::error::Error::Validation(detail)) => detail,
            other => panic!("expected a validation error for {list:?}, got {other:?}"),
        }
    }

    fn harnesses(names: &[&str]) -> HarnessScope {
        HarnessScope::Harnesses {
            harnesses: names.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn bare_quiet_defaults_to_idle_unattended() {
        let bare = requires(&[]);
        assert_eq!(
            bare,
            RunConditions {
                host_load: HostLoad::Idle,
                ..RunConditions::default()
            }
        );
        assert_eq!(bare.presence, Presence::Unattended);
        assert_eq!(bare.display, DisplayMode::Any);
        assert_eq!(bare.host_scope, HostScope::Current);
    }

    #[test]
    fn explicit_require_leaves_unset_host_load_any() {
        for (token, check) in [
            ("records-exclusive", "records"),
            ("wayland", "display"),
            ("user-present", "presence"),
            ("stop-service=dropbox", "services"),
            ("sessions-idle", "sessions"),
            ("host=all", "host"),
        ] {
            let conditions = requires(&[token]);
            assert_eq!(conditions.host_load, HostLoad::Any, "{token} ({check})");
        }
        assert_eq!(requires(&["idle"]).host_load, HostLoad::Idle);
        let wayland = requires(&["wayland", "user-present"]);
        assert_eq!(wayland.display, DisplayMode::Wayland);
        assert_eq!(wayland.presence, Presence::UserPresent);
        assert_eq!(requires(&["unattended"]).presence, Presence::Unattended);
        assert!(requires(&["records-exclusive"]).records_exclusive);
        for repeated in [
            ["idle", "idle"],
            ["records-exclusive", "records-exclusive"],
            ["host=all", "host=all"],
        ] {
            assert_eq!(
                requires(&repeated),
                requires(&repeated[..1]),
                "{repeated:?}"
            );
        }
        for display in [["tty", "tty"], ["tty-preferred", "tty-preferred"]] {
            assert_eq!(requires(&display), requires(&display[..1]));
        }
    }

    #[test]
    fn axis_conflicts_are_refused_naming_both_tokens() {
        for pair in [
            ["unattended", "user-present"],
            ["tty", "tty-preferred"],
            ["tty", "wayland"],
            ["tty-preferred", "wayland"],
            ["host=all", "host=current"],
            ["host=alpha", "host=all"],
            ["host=alpha", "host=beta"],
        ] {
            let detail = refused(&pair);
            assert!(
                detail.contains(pair[0]) && detail.contains(pair[1]),
                "{pair:?}: {detail}"
            );
            let mut reversed = pair;
            reversed.reverse();
            refused(&reversed);
        }
    }

    #[test]
    fn sessions_unions_conflicts_and_compatible_mix() {
        let exited = requires(&[
            "sessions-exited=codex",
            "sessions-exited=pi,claude-code",
            "sessions-exited=codex",
        ])
        .sessions
        .unwrap();
        assert_eq!(
            exited.exited,
            Some(harnesses(&["claude-code", "codex", "pi"]))
        );
        assert_eq!(exited.idle, None);
        assert_eq!(
            requires(&["sessions-idle"]).sessions.unwrap().idle,
            Some(HarnessScope::All)
        );
        assert_eq!(
            requires(&["sessions-idle=all"]),
            requires(&["sessions-idle"])
        );
        assert_eq!(
            requires(&["sessions-exited"]).sessions.unwrap().exited,
            Some(HarnessScope::All)
        );
        // Idle everywhere else while a subset is closed is the one allowed mix.
        let mix = requires(&["sessions-idle=all", "sessions-exited=codex"])
            .sessions
            .unwrap();
        assert_eq!(mix.idle, Some(HarnessScope::All));
        assert_eq!(mix.exited, Some(harnesses(&["codex"])));
        let split = requires(&["sessions-idle=pi", "sessions-exited=codex"])
            .sessions
            .unwrap();
        assert_eq!(split.idle, Some(harnesses(&["pi"])));
        assert_eq!(split.exited, Some(harnesses(&["codex"])));
        for conflict in [
            vec!["sessions-idle=all", "sessions-idle=codex"],
            vec!["sessions-exited=all", "sessions-exited=codex"],
            vec!["sessions-exited=all", "sessions-idle=all"],
            vec!["sessions-exited=all", "sessions-idle=codex"],
            vec!["sessions-exited", "sessions-idle"],
            vec!["sessions-idle=codex", "sessions-exited=codex,pi"],
            vec!["sessions-exited=codex", "sessions-idle=claude-code,codex"],
        ] {
            let detail = refused(&conflict);
            assert!(detail.contains("sessions-"), "{conflict:?}: {detail}");
            let mut reversed = conflict.clone();
            reversed.reverse();
            refused(&reversed);
        }
    }

    #[test]
    fn stop_services_and_host_names_are_validated() {
        assert_eq!(
            requires(&["stop-service=obs-index,dropbox", "stop-service=a.b@c_d"]).stop_services,
            ["a.b@c_d", "dropbox", "obs-index"].map(String::from)
        );
        assert_eq!(
            requires(&["host=alpha"]).host_scope,
            HostScope::Named {
                host: "alpha".into()
            }
        );
        assert_eq!(requires(&["host=current"]).host_scope, HostScope::Current);
        for bad in [
            "stop-service=",
            "stop-service=Upper",
            "stop-service=-x",
            "stop-service=a,,b",
            "host=",
            "host=-x",
            "host=a b",
            "sessions-idle=",
            "sessions-idle=bogus",
            "sessions-exited=codex,bogus",
            "sessions-exited=codex,,pi",
            "headless",
            "idle=yes",
            "",
            "tty=1",
            "Idle",
        ] {
            let detail = refused(&[bad]);
            assert!(detail.contains("--require"), "{bad:?}: {detail}");
        }
        assert!(
            refused(&["bogus"]).contains("idle"),
            "lists the accepted keys"
        );
        assert!(refused(&["sessions-idle=bogus"]).contains("claude-code"));
    }

    fn conditions_with(f: impl FnOnce(&mut RunConditions)) -> RunConditions {
        let mut conditions = RunConditions::default();
        f(&mut conditions);
        conditions
    }

    fn filter(list: &[&str]) -> RequireFilter {
        parse_require_filter(&tokens(list)).unwrap()
    }

    #[test]
    fn overnight_and_host_and_filter_matching() {
        let idle = requires(&[]);
        assert!(idle.is_overnight_eligible("alpha", "alpha"));
        assert!(
            !idle.is_overnight_eligible("beta", "alpha"),
            "written elsewhere"
        );
        assert!(requires(&["host=all"]).is_overnight_eligible("beta", "alpha"));
        assert!(requires(&["host=alpha"]).is_overnight_eligible("beta", "alpha"));
        assert!(!requires(&["host=beta"]).is_overnight_eligible("alpha", "alpha"));
        assert!(!requires(&["idle", "user-present"]).is_overnight_eligible("alpha", "alpha"));
        assert!(!requires(&["wayland"]).is_overnight_eligible("alpha", "alpha"));
        assert!(requires(&["tty"]).is_overnight_eligible("alpha", "alpha"));
        assert!(requires(&["tty-preferred"]).is_overnight_eligible("alpha", "alpha"));
        // A bare zero-session requirement rules out the unattended runner itself.
        assert!(
            !requires(&["idle", "sessions-exited=all"]).is_overnight_eligible("alpha", "alpha")
        );
        assert!(!requires(&["idle", "sessions-exited"]).is_overnight_eligible("alpha", "alpha"));
        assert!(
            requires(&["idle", "sessions-exited=codex"]).is_overnight_eligible("alpha", "alpha")
        );
        assert!(requires(&["idle", "sessions-idle=all"]).is_overnight_eligible("alpha", "alpha"));
        assert!(
            requires(&["idle", "sessions-idle=all", "sessions-exited=codex"])
                .is_overnight_eligible("alpha", "alpha")
        );

        assert!(requires(&[]).matches_host("alpha", "alpha"));
        assert!(!requires(&[]).matches_host("alpha", "beta"));
        assert!(requires(&["host=all"]).matches_host("alpha", "beta"));
        assert!(requires(&["host=beta"]).matches_host("alpha", "beta"));
        assert!(!requires(&["host=beta"]).matches_host("alpha", "alpha"));

        let rich = requires(&[
            "idle",
            "user-present",
            "tty",
            "records-exclusive",
            "sessions-exited=claude-code,codex",
            "sessions-idle=pi",
            "stop-service=dropbox,obs-index",
            "host=all",
        ]);
        for hit in [
            vec!["idle"],
            vec!["user-present"],
            vec!["tty"],
            vec!["records-exclusive"],
            vec!["sessions-exited"],
            vec!["sessions-exited=codex"],
            vec!["sessions-exited=codex,claude-code"],
            vec!["sessions-idle"],
            vec!["sessions-idle=pi"],
            vec!["stop-service=dropbox"],
            vec!["stop-service=obs-index,dropbox"],
            vec!["host=all"],
            vec!["idle", "tty", "sessions-exited=codex", "host=all"],
        ] {
            assert!(rich.matches_filter(&filter(&hit)), "{hit:?}");
        }
        for miss in [
            vec!["unattended"],
            vec!["tty-preferred"],
            vec!["wayland"],
            vec!["sessions-exited=all"],
            vec!["sessions-exited=pi"],
            vec!["sessions-idle=all"],
            vec!["sessions-idle=codex"],
            vec!["stop-service=other"],
            vec!["stop-service=dropbox,other"],
            vec!["host=current"],
            vec!["host=alpha"],
            vec!["idle", "wayland"],
        ] {
            assert!(!rich.matches_filter(&filter(&miss)), "{miss:?}");
        }

        let all = conditions_with(|c| {
            c.sessions = Some(SessionConditions {
                exited: Some(HarnessScope::All),
                idle: None,
            });
        });
        assert!(all.matches_filter(&filter(&["sessions-exited=all"])));
        assert!(all.matches_filter(&filter(&["sessions-exited=codex,pi"])));
        assert!(all.matches_filter(&filter(&["sessions-exited"])));
        assert!(!all.matches_filter(&filter(&["sessions-idle"])));
        let current = RunConditions::default();
        assert!(current.matches_filter(&filter(&["host=current"])));
        assert!(
            current.matches_filter(&filter(&[])),
            "no terms match everything"
        );
        assert!(!current.matches_filter(&filter(&["idle"])));
        let named = requires(&["host=alpha"]);
        assert!(named.matches_filter(&filter(&["host=alpha"])));
        assert!(!named.matches_filter(&filter(&["host=beta"])));
    }

    #[test]
    fn filter_tokens_use_the_same_grammar() {
        for bad in [
            "bogus",
            "sessions-idle=bogus",
            "stop-service=Bad",
            "host=-x",
        ] {
            match parse_require_filter(&tokens(&[bad])) {
                Err(crate::error::Error::Validation(detail)) => {
                    assert!(detail.contains("--require"), "{bad:?}: {detail}")
                }
                other => panic!("expected a validation error for {bad:?}, got {other:?}"),
            }
        }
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
