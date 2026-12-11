//! The record transformation a decay applies: no context, no clock (§3 of the task
//! lifetimes design).

use super::select::Due;
use crate::decayed::Receipt;
use crate::error::Result;
use crate::model::{HarnessProvenance, Note, Status, Task};
use crate::registry::Registry;

/// Applies the drop effects, adds the tag and appends the receipt note, with `closed` and
/// the note's `at` both equal to `now`.
pub(crate) fn mark_decayed(
    registry: &Registry,
    task: &mut Task,
    due: &Due,
    by: &str,
    provenance: Option<HarnessProvenance>,
    now: &str,
) -> Result<()> {
    let receipt = Receipt {
        was: task.status,
        class: due.class,
        lifetime_days: due.lifetime_days,
        last_attention: due.last_attention.to_offset(time::UtcOffset::UTC).date(),
    };
    crate::lifecycle::apply_status_effects(registry, task, Status::Dropped, now, None)?;
    if !task.tags.iter().any(|tag| tag == crate::decayed::TAG) {
        task.tags.push(crate::decayed::TAG.to_string());
    }
    task.notes.push(Note {
        at: now.to_string(),
        by: by.to_string(),
        text: receipt.render(),
        provenance,
        occurrence: Default::default(),
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decay::fixture::*;
    use crate::decayed::Class;

    #[test]
    fn mark_decayed_stamps_the_receipt_with_closed() {
        let mut task = record(
            "aa-000001",
            "blocked",
            "defer: 2026-01-02\nreviewed: true\nreviewed_at: 2026-01-01T00:00:00Z\n",
            &[],
        );
        assert!(task.defer.is_some() && task.reviewed && task.reviewed_at.is_some());
        let now = crate::time::format(
            time::OffsetDateTime::now_utc()
                .replace_nanosecond(0)
                .unwrap()
                + time::Duration::hours(1),
        );
        let due = Due {
            class: Class::User,
            last_attention: at(OLD),
            age_days: 334,
            lifetime_days: 90,
        };
        mark_decayed(&Registry::default(), &mut task, &due, "aa", None, &now).unwrap();

        assert_eq!(task.status, Status::Dropped);
        assert!(crate::decayed::is_decayed(&task));
        assert_eq!(task.closed.as_deref(), Some(now.as_str()));
        let receipt = task.notes.last().unwrap();
        assert_eq!(receipt.at, now);
        assert_eq!(receipt.by, "aa");
        assert_eq!(
            Receipt::parse(&receipt.text),
            Some(Receipt {
                was: Status::Blocked,
                class: Class::User,
                lifetime_days: 90,
                last_attention: at(OLD).date(),
            })
        );
        assert!(task.notes.iter().all(|note| note.text != "dropped"));
        assert_eq!(task.defer, None);
        assert!(!task.reviewed);
        assert_eq!(task.reviewed_at, None);
    }

    #[test]
    fn mark_decayed_keeps_one_decayed_tag() {
        let mut task = record("aa-000001", "todo", "tags: [x]\n", &[]);
        let due = Due {
            class: Class::Default,
            last_attention: at(OLD),
            age_days: 334,
            lifetime_days: 30,
        };
        mark_decayed(&Registry::default(), &mut task, &due, "aa", None, NOW).unwrap();
        assert_eq!(task.tags, ["x", "decayed"]);
    }
}
