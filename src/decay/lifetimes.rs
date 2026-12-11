//! Lifetimes by class (§5 of the task lifetimes design): built in, then the host file's
//! `[decay]` table, then `--lifetime <class>=<interval>` on the command line.

use crate::config::HostConfig;
use crate::decayed::Class;
use crate::error::{Error, Result};
use crate::model::{Origin, Task};
use crate::periodic::Interval;

/// One lifetime per class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Lifetimes {
    pub(crate) feedback: Interval,
    pub(crate) default: Interval,
    pub(crate) user: Interval,
}

impl Lifetimes {
    /// 14 days for feedback, 30 for default, 45 for user.
    pub(crate) fn built_in() -> Lifetimes {
        let days = |text| Interval::parse(text).expect("a built-in lifetime is valid");
        Lifetimes {
            feedback: days("14d"),
            default: days("30d"),
            user: days("45d"),
        }
    }

    /// The built-in lifetimes with the host file's `[decay]` values over them.
    pub(crate) fn from_host(host: &HostConfig) -> Lifetimes {
        let built = Lifetimes::built_in();
        Lifetimes {
            feedback: host.decay.feedback.unwrap_or(built.feedback),
            default: host.decay.default.unwrap_or(built.default),
            user: host.decay.user.unwrap_or(built.user),
        }
    }

    /// `--lifetime <class>=<Nd|Nw>`; a class named twice is an error.
    pub(crate) fn with_overrides(mut self, overrides: &[String]) -> Result<Lifetimes> {
        let mut seen = Vec::new();
        for flag in overrides {
            let refuse =
                |detail: String| Error::Validation(format!("--lifetime {flag:?}: {detail}"));
            let (name, value) = flag
                .split_once('=')
                .ok_or_else(|| refuse("expected <class>=<interval>, such as user=60d".into()))?;
            let class = Class::parse(name).ok_or_else(|| {
                refuse(format!(
                    "unknown class {name:?}; the classes are feedback, default and user"
                ))
            })?;
            if seen.contains(&class) {
                return Err(refuse(format!("class {name} is given more than once")));
            }
            seen.push(class);
            let interval = Interval::parse(value).map_err(|error| refuse(error.to_string()))?;
            *self.slot(class) = interval;
        }
        Ok(self)
    }

    pub(crate) fn of(&self, class: Class) -> Interval {
        match class {
            Class::Feedback => self.feedback,
            Class::Default => self.default,
            Class::User => self.user,
        }
    }

    fn slot(&mut self, class: Class) -> &mut Interval {
        match class {
            Class::Feedback => &mut self.feedback,
            Class::Default => &mut self.default,
            Class::User => &mut self.user,
        }
    }
}

/// `feedback` when tagged `feedback` and of agent or unset origin; `user` when of user
/// or mixed origin; `default` otherwise.
pub(crate) fn class_of(task: &Task) -> Class {
    match task.origin {
        Some(Origin::User | Origin::Mixed) => Class::User,
        Some(Origin::Agent) | None if task.tags.iter().any(|tag| tag == "feedback") => {
            Class::Feedback
        }
        Some(Origin::Agent) | None => Class::Default,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::DecayLifetimes;

    fn interval(text: &str) -> Interval {
        Interval::parse(text).unwrap()
    }

    fn task(tags: &[&str], origin: Option<Origin>) -> Task {
        let mut task = crate::history::fixture(
            "---\nid: sci-000001\ntitle: T\nstatus: todo\npriority: 2\n\
             created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\ndepends: []\ntags: []\n---\n",
            "tasks/sci-000001.md",
        )
        .unwrap();
        task.tags = tags.iter().map(|tag| tag.to_string()).collect();
        task.origin = origin;
        task
    }

    #[test]
    fn the_class_table() {
        for (tags, origin, class) in [
            (&["feedback"][..], None, Class::Feedback),
            (&["feedback"][..], Some(Origin::Agent), Class::Feedback),
            (&["feedback"][..], Some(Origin::Mixed), Class::User),
            (&["feedback"][..], Some(Origin::User), Class::User),
            (&[][..], Some(Origin::User), Class::User),
            (&[][..], Some(Origin::Mixed), Class::User),
            (&[][..], Some(Origin::Agent), Class::Default),
            (&[][..], None, Class::Default),
            (&["science"][..], None, Class::Default),
        ] {
            assert_eq!(class_of(&task(tags, origin)), class, "{tags:?} {origin:?}");
        }
    }

    #[test]
    fn lifetimes_resolve_built_in_then_host_then_flag() {
        let built = Lifetimes::built_in();
        assert_eq!(
            [Class::Feedback, Class::Default, Class::User].map(|class| built.of(class)),
            [interval("14d"), interval("30d"), interval("45d")]
        );
        let host = HostConfig {
            decay: DecayLifetimes {
                feedback: Some(interval("1w")),
                default: None,
                user: Some(interval("60d")),
            },
            ..HostConfig::default()
        };
        let hosted = Lifetimes::from_host(&host);
        assert_eq!(
            hosted,
            Lifetimes {
                feedback: interval("1w"),
                default: interval("30d"),
                user: interval("60d"),
            }
        );
        let flagged = hosted
            .with_overrides(&["user=90d".into(), "default=3w".into()])
            .unwrap();
        assert_eq!(
            flagged,
            Lifetimes {
                feedback: interval("1w"),
                default: interval("3w"),
                user: interval("90d"),
            }
        );
    }

    #[test]
    fn lifetime_flags_refuse_bad_input() {
        for (flags, needle) in [
            (&["urgent=7d"][..], "urgent"),
            (&["user=7x"][..], "7x"),
            (&["user"][..], "user"),
            (&["user=7d", "user=9d"][..], "user"),
        ] {
            let flags: Vec<String> = flags.iter().map(|flag| flag.to_string()).collect();
            let error = Lifetimes::built_in().with_overrides(&flags).unwrap_err();
            assert_eq!(error.kind(), "validation", "{flags:?}");
            assert!(error.to_string().contains(needle), "{flags:?}: {error}");
        }
    }
}
