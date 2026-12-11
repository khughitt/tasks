//! The decayed state: a dropped record tagged `decayed`, and the decay events its notes
//! record, read in recorded note order. See docs/task-model.md.

use crate::model::{Note, Status, Task};

/// The tag only `tasks decay` adds (§3 of the task lifetimes design).
pub(crate) const TAG: &str = "decayed";
/// The note `tasks revive` appends; it ends a decay event.
pub(crate) const REVIVED: &str = "revived";
/// The note `tasks edit <id> --rm-tag decayed` appends: the drop stands as deliberate.
pub(crate) const CONFIRMED: &str = "decay confirmed";
/// The marker every reopen of a closed task writes; it also ends a decay event.
pub(crate) const REOPENED: &str = "reopened";
pub(crate) const RECEIPT_PREFIX: &str = "decayed:";

/// `status: dropped` and tagged `decayed`. The tag on any other status means nothing.
pub(crate) fn is_decayed(task: &Task) -> bool {
    task.status == Status::Dropped && task.tags.iter().any(|tag| tag == TAG)
}

/// Closed and not decayed: the one "settled" predicate every satisfaction reader shares.
pub(crate) fn is_settled(task: &Task) -> bool {
    !task.status.is_open() && !is_decayed(task)
}

/// The two ways to settle a decayed task: restore it, or confirm the drop.
pub(crate) fn remedy(id: &impl std::fmt::Display) -> String {
    format!("tasks revive {id}, or tasks edit {id} --rm-tag decayed")
}

/// A prerequisite or member named in a refusal, marked when it is decayed.
pub(crate) fn marked(named: &crate::model::TaskId, found: Option<&Task>) -> String {
    match found.filter(|task| is_decayed(task)) {
        Some(task) => format!("{named} (decayed: {})", remedy(&task.id)),
        None => named.to_string(),
    }
}

/// A task's decay class, which picks its lifetime. The rule that assigns it lives with
/// the lifetimes; the receipt names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Class {
    Feedback,
    Default,
    User,
}

impl Class {
    pub(crate) const ALL: [Class; 3] = [Class::Feedback, Class::Default, Class::User];

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Class::Feedback => "feedback",
            Class::Default => "default",
            Class::User => "user",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|class| class.as_str() == text)
    }
}

/// The receipt a decay writes in place of the `dropped` lifecycle note:
/// `decayed: was <idea|todo|blocked>; class <class>; lifetime <N>d; last attention <YYYY-MM-DD>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub was: Status,
    pub class: Class,
    pub lifetime_days: i64,
    pub last_attention: time::Date,
}

impl Receipt {
    /// The grammar in full, else `None`: a text that does not render back byte for byte
    /// (leading zeros, extra spaces, trailing text) is not a receipt.
    pub(crate) fn parse(text: &str) -> Option<Receipt> {
        let rest = text.strip_prefix("decayed: was ")?;
        let (was, rest) = rest.split_once("; class ")?;
        let (class, rest) = rest.split_once("; lifetime ")?;
        let (lifetime, rest) = rest.split_once("d; last attention ")?;
        let was = match was {
            "idea" => Status::Idea,
            "todo" => Status::Todo,
            "blocked" => Status::Blocked,
            _ => return None,
        };
        if lifetime.is_empty() || !lifetime.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let receipt = Receipt {
            was,
            class: Class::parse(class)?,
            lifetime_days: lifetime.parse().ok()?,
            last_attention: crate::time::calendar_day(rest).ok()?,
        };
        (receipt.render() == text).then_some(receipt)
    }

    pub(crate) fn render(&self) -> String {
        let day = self.last_attention;
        format!(
            "decayed: was {}; class {}; lifetime {}d; last attention {:04}-{:02}-{:02}",
            self.was.as_str(),
            self.class.as_str(),
            self.lifetime_days,
            day.year(),
            u8::from(day.month()),
            day.day()
        )
    }
}

/// True for a stored note text a caller may not write: one that begins `decayed:`, or is
/// exactly `revived`, `decay confirmed` or `reopened`.
pub(crate) fn is_reserved_note(stored: &str) -> bool {
    stored.starts_with(RECEIPT_PREFIX) || [REVIVED, CONFIRMED, REOPENED].contains(&stored)
}

/// A decay that ended: the last receipt before a return, and that return.
#[derive(Debug)]
pub(crate) struct Ended<'a> {
    pub receipt: &'a Note,
    pub ended_by: &'a Note,
}

/// The receipt of the closure the record is in now, if that closure was a decay.
#[derive(Debug)]
pub(crate) enum Standing<'a> {
    None,
    One {
        note: &'a Note,
        receipt: Receipt,
        /// The first `decay confirmed` note after the receipt.
        confirmed: Option<&'a Note>,
    },
    /// More than one receipt carries the `closed` stamp after the last return.
    Ambiguous(Vec<&'a Note>),
}

#[derive(Debug)]
pub(crate) struct Events<'a> {
    pub ended: Vec<Ended<'a>>,
    pub standing: Standing<'a>,
}

/// The decay events of `task`, read from its logical note sequence (archived segments
/// first) in recorded order, never by timestamp: stamps have one-second precision.
/// The `decayed` tag is not read, so a confirmed drop keeps its standing receipt.
pub(crate) fn events(task: &Task) -> Events<'_> {
    let mut ended = Vec::new();
    let mut since_return: Vec<(usize, &Note, Receipt)> = Vec::new();
    for (index, note) in task.notes.iter().enumerate() {
        if let Some(receipt) = Receipt::parse(&note.text) {
            since_return.push((index, note, receipt));
        } else if note.text == REVIVED || note.text == REOPENED {
            if let Some(&(_, receipt_note, _)) = since_return.last() {
                ended.push(Ended {
                    receipt: receipt_note,
                    ended_by: note,
                });
            }
            since_return.clear();
        }
    }
    let standing = match (task.status, task.closed.as_deref()) {
        (Status::Dropped, Some(closed)) => {
            let at_closed: Vec<_> = since_return
                .into_iter()
                .filter(|(_, note, _)| note.at == closed)
                .collect();
            match at_closed.as_slice() {
                [] => Standing::None,
                [(index, note, receipt)] => Standing::One {
                    note,
                    receipt: *receipt,
                    confirmed: task.notes[index + 1..]
                        .iter()
                        .find(|later| later.text == CONFIRMED),
                },
                many => Standing::Ambiguous(many.iter().map(|(_, note, _)| *note).collect()),
            }
        }
        _ => Standing::None,
    };
    Events { ended, standing }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Status, Task};

    fn day(year: i32, month: u8, day: u8) -> time::Date {
        time::Date::from_calendar_date(year, time::Month::try_from(month).unwrap(), day).unwrap()
    }

    const RECEIPT: &str =
        "decayed: was todo; class default; lifetime 30d; last attention 2026-10-01";

    fn record(status: &str, extra: &str, notes: &[(&str, &str)]) -> Task {
        let mut text = format!(
            "---\nid: sci-a00001\ntitle: T\nstatus: {status}\npriority: 2\n\
created: 2026-09-01T00:00:00Z\nupdated: 2026-09-01T00:00:00Z\ndepends: []\n{extra}---\n"
        );
        if !notes.is_empty() {
            text.push_str("\n## Notes\n\n");
            for (at, body) in notes {
                text.push_str(&format!("- {at} (fixture): {body}\n"));
            }
        }
        crate::history::fixture(&text, "tasks/sci-a00001.md").unwrap()
    }

    const T1: &str = "2026-11-01T00:00:00Z";
    const T2: &str = "2026-11-02T00:00:00Z";
    const T3: &str = "2026-11-03T00:00:00Z";

    fn decayed(closed: &str, notes: &[(&str, &str)]) -> Task {
        record(
            "dropped",
            &format!("tags: [decayed]\nclosed: {closed}\n"),
            notes,
        )
    }

    #[test]
    fn receipt_grammar_round_trips_and_rejects_near_misses() {
        let parsed = Receipt::parse(RECEIPT).unwrap();
        assert_eq!(parsed.was, Status::Todo);
        assert_eq!(parsed.class, Class::Default);
        assert_eq!(parsed.lifetime_days, 30);
        assert_eq!(parsed.last_attention, day(2026, 10, 1));
        assert_eq!(parsed.render(), RECEIPT);
        for (was, class) in [
            (Status::Idea, Class::Feedback),
            (Status::Blocked, Class::User),
        ] {
            let receipt = Receipt {
                was,
                class,
                lifetime_days: 14,
                last_attention: day(2026, 1, 31),
            };
            assert_eq!(Receipt::parse(&receipt.render()), Some(receipt));
        }
        for text in [
            "decayed: was done; class default; lifetime 30d; last attention 2026-10-01",
            "decayed: was doing; class default; lifetime 30d; last attention 2026-10-01",
            "decayed: was todo; class other; lifetime 30d; last attention 2026-10-01",
            "decayed: was todo; lifetime 30d; last attention 2026-10-01",
            "decayed: was todo; class default; lifetime 30d",
            "decayed: was todo; class default; lifetime 30d; last attention 2026-10-01 extra",
            "decayed: was todo; class default; lifetime 30d; last attention 2026-10-01;",
            "decayed: was todo; class default; lifetime 030d; last attention 2026-10-01",
            "decayed: was todo; class default; lifetime -30d; last attention 2026-10-01",
            "decayed: was todo; class default; lifetime 30w; last attention 2026-10-01",
            "decayed: was todo; class default; lifetime 30d; last attention 2026-13-01",
            "decayed:  was todo; class default; lifetime 30d; last attention 2026-10-01",
            " decayed: was todo; class default; lifetime 30d; last attention 2026-10-01",
            "Decayed: was todo; class default; lifetime 30d; last attention 2026-10-01",
        ] {
            assert_eq!(Receipt::parse(text), None, "{text}");
        }
    }

    #[test]
    fn reserved_note_texts_are_the_four_forms_only() {
        for text in [
            RECEIPT,
            "decayed:",
            "decayed: anything",
            REVIVED,
            CONFIRMED,
            REOPENED,
        ] {
            assert!(is_reserved_note(text), "{text}");
        }
        for text in [
            "revived.",
            "Decayed: was todo",
            " reopened",
            "reopened the discussion",
            "decay confirmed by the user",
            "Revived",
            "decayed",
        ] {
            assert!(!is_reserved_note(text), "{text}");
        }
    }

    #[test]
    fn decayed_predicate_reads_status_and_tag_together() {
        let plain = decayed(T1, &[(T1, RECEIPT)]);
        assert!(is_decayed(&plain));
        assert!(!is_settled(&plain));
        let dropped = record("dropped", &format!("tags: []\nclosed: {T1}\n"), &[]);
        assert!(!is_decayed(&dropped));
        assert!(is_settled(&dropped));
        let done = record("done", &format!("tags: [decayed]\nclosed: {T1}\n"), &[]);
        assert!(!is_decayed(&done));
        assert!(is_settled(&done));
        let open = record("todo", "tags: [decayed]\n", &[]);
        assert!(!is_decayed(&open));
        assert!(!is_settled(&open));
    }

    #[test]
    fn plain_decayed_record_has_one_standing_receipt() {
        let task = decayed(T1, &[(T1, RECEIPT)]);
        let events = events(&task);
        assert!(events.ended.is_empty());
        let Standing::One {
            note,
            receipt,
            confirmed,
        } = events.standing
        else {
            panic!("expected one standing receipt");
        };
        assert_eq!(note.text, RECEIPT);
        assert_eq!(receipt.was, Status::Todo);
        assert!(confirmed.is_none());
    }

    #[test]
    fn decay_then_revive_is_one_ended_event_and_no_standing_receipt() {
        let task = record("todo", "tags: []\n", &[(T1, RECEIPT), (T2, REVIVED)]);
        let events = events(&task);
        assert_eq!(events.ended.len(), 1);
        assert_eq!(events.ended[0].receipt.at, T1);
        assert_eq!(events.ended[0].ended_by.at, T2);
        assert_eq!(
            Receipt::parse(&events.ended[0].receipt.text).unwrap().was,
            Status::Todo
        );
        assert!(matches!(events.standing, Standing::None));
    }

    #[test]
    fn decay_confirm_reopen_is_ended_by_reopened() {
        let task = record(
            "todo",
            "tags: []\n",
            &[(T1, RECEIPT), (T2, CONFIRMED), (T3, REOPENED)],
        );
        let events = events(&task);
        assert_eq!(events.ended.len(), 1);
        assert_eq!(events.ended[0].ended_by.text, REOPENED);
        assert!(matches!(events.standing, Standing::None));
    }

    #[test]
    fn confirmed_drop_keeps_its_standing_receipt_and_names_the_confirmation() {
        let task = record(
            "dropped",
            &format!("tags: []\nclosed: {T1}\n"),
            &[(T1, RECEIPT), (T2, CONFIRMED), (T3, CONFIRMED)],
        );
        let Standing::One { confirmed, .. } = events(&task).standing else {
            panic!("a confirmed drop keeps its standing receipt");
        };
        assert_eq!(confirmed.unwrap().at, T2);
    }

    #[test]
    fn same_second_decay_revive_drop_reads_as_one_ended_event_and_no_standing_receipt() {
        let task = record(
            "dropped",
            &format!("tags: []\nclosed: {T1}\n"),
            &[(T1, RECEIPT), (T1, REVIVED), (T1, "dropped")],
        );
        let events = events(&task);
        assert_eq!(events.ended.len(), 1);
        assert!(matches!(events.standing, Standing::None));
    }

    #[test]
    fn two_standing_receipts_with_different_statuses_are_ambiguous() {
        let other = "decayed: was blocked; class default; lifetime 30d; last attention 2026-10-01";
        let task = decayed(T1, &[(T1, RECEIPT), (T1, other)]);
        let Standing::Ambiguous(notes) = events(&task).standing else {
            panic!("expected ambiguity");
        };
        assert_eq!(
            notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
            [RECEIPT, other]
        );
    }

    #[test]
    fn receipt_with_another_stamp_is_not_standing() {
        let blocked =
            "decayed: was blocked; class default; lifetime 30d; last attention 2026-10-01";
        let task = decayed(T1, &[(T1, blocked), (T2, RECEIPT)]);
        let Standing::One { receipt, .. } = events(&task).standing else {
            panic!("the receipt stamped at closed stands");
        };
        assert_eq!(receipt.was, Status::Blocked);
    }

    #[test]
    fn standing_needs_a_dropped_record() {
        let task = record(
            "done",
            &format!("tags: [decayed]\nclosed: {T1}\n"),
            &[(T1, RECEIPT)],
        );
        assert!(matches!(events(&task).standing, Standing::None));
    }

    #[test]
    fn prose_and_early_returns_form_no_event() {
        let prose = record("todo", "tags: []\n", &[(T1, REVIVED)]);
        let events_of = events(&prose);
        assert!(events_of.ended.is_empty());
        assert!(matches!(events_of.standing, Standing::None));
        let early = decayed(T2, &[(T1, REOPENED), (T2, RECEIPT)]);
        let events_of = events(&early);
        assert!(events_of.ended.is_empty());
        assert!(matches!(events_of.standing, Standing::One { .. }));
        // A confirmation with no standing receipt before it is an ordinary note.
        let stray = decayed(T2, &[(T1, CONFIRMED), (T2, RECEIPT)]);
        let Standing::One { confirmed, .. } = events(&stray).standing else {
            panic!("expected one standing receipt");
        };
        assert!(confirmed.is_none());
    }

    #[test]
    fn receipt_in_an_archived_segment_is_read_in_sequence() {
        use sha2::Digest;
        let blocked =
            "decayed: was blocked; class default; lifetime 30d; last attention 2026-10-01";
        let archived = format!("## Notes\n\n- {T1} (fixture): {blocked}\n");
        let bytes = archived.as_bytes();
        let sha = format!("{:x}", sha2::Sha256::digest(bytes));
        let raw = format!(
            "---\nid: sci-a00001\ntitle: T\nstatus: dropped\npriority: 2\n\
created: 2026-09-01T00:00:00Z\nupdated: 2026-09-01T00:00:00Z\ndepends: []\n\
tags: [decayed]\nclosed: {T3}\nnote_archives: [\"v1:{sha}:1\"]\n---\n\n## Notes\n\n\
- {T2} (fixture): attached: notes-{sha}.notes ({} bytes)\n\
- {T2} (fixture): {REVIVED}\n\
- {T3} (fixture): {RECEIPT}\n",
            bytes.len()
        );
        let physical = crate::format::parse_physical(&raw, "tasks/sci-a00001.md").unwrap();
        let task = crate::history::load_logical(physical, |_| Ok(bytes.to_vec())).unwrap();
        let events = events(&task);
        assert_eq!(events.ended.len(), 1);
        assert_eq!(
            Receipt::parse(&events.ended[0].receipt.text).unwrap().was,
            Status::Blocked
        );
        let Standing::One { receipt, .. } = events.standing else {
            panic!("the inline receipt stands");
        };
        assert_eq!(receipt.was, Status::Todo);
    }
}
