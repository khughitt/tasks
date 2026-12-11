//! The weekly decay trend (§8 of the task lifetimes design): eight UTC weeks of
//! created, closed, decayed and revived counts and the open total at each week's end.

use serde::Serialize;
use time::{Duration, OffsetDateTime, Time};

use crate::decayed::{self, Events, Standing};
use crate::model::{Status, Task};

const WEEKS: i64 = 8;

/// One UTC week, Monday to Sunday, named by its Monday.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct TrendRow {
    pub(crate) week: String,
    pub(crate) created: usize,
    pub(crate) closed: usize,
    pub(crate) decayed: usize,
    pub(crate) revived: usize,
    pub(crate) open: usize,
}

fn instant(stamp: &str) -> OffsetDateTime {
    crate::time::parse(stamp).expect("record timestamps are validated at parse")
}

/// Eight UTC weeks (Monday to Sunday), oldest first; the last contains `now`.
pub(crate) fn trend(scan: &[Task], now: OffsetDateTime) -> Vec<TrendRow> {
    let today = now.to_offset(time::UtcOffset::UTC).date();
    let monday = today - Duration::days(today.weekday().number_days_from_monday().into());
    let starts: Vec<OffsetDateTime> = (0..WEEKS)
        .rev()
        .map(|back| {
            (monday - Duration::weeks(back))
                .with_time(Time::MIDNIGHT)
                .assume_utc()
        })
        .collect();
    let ends: Vec<OffsetDateTime> = starts
        .iter()
        .map(|&start| start + Duration::weeks(1))
        .collect();
    let mut rows: Vec<TrendRow> = starts
        .iter()
        .map(|start| {
            let day = start.date();
            TrendRow {
                week: format!(
                    "{:04}-{:02}-{:02}",
                    day.year(),
                    u8::from(day.month()),
                    day.day()
                ),
                created: 0,
                closed: 0,
                decayed: 0,
                revived: 0,
                open: 0,
            }
        })
        .collect();
    let week_of = |stamp: &str| {
        let at = instant(stamp);
        (0..starts.len()).find(|&i| starts[i] <= at && at < ends[i])
    };

    for task in scan.iter().filter(|task| task.status != Status::Moved) {
        let events = decayed::events(task);
        let standing = match &events.standing {
            Standing::None => None,
            Standing::One { note, .. } => Some(note.at.as_str()),
            // One closure, however many receipts share its stamp.
            Standing::Ambiguous(notes) => Some(notes[0].at.as_str()),
        };
        if let Some(i) = week_of(&task.created) {
            rows[i].created += 1;
        }
        for ended in &events.ended {
            if let Some(i) = week_of(&ended.receipt.at) {
                rows[i].decayed += 1;
            }
            if ended.ended_by.text == decayed::REVIVED
                && let Some(i) = week_of(&ended.ended_by.at)
            {
                rows[i].revived += 1;
            }
        }
        if let Some(i) = standing.and_then(week_of) {
            rows[i].decayed += 1;
        }
        if standing.is_none()
            && let Some(i) = task.closed.as_deref().and_then(week_of)
        {
            rows[i].closed += 1;
        }
        let created = instant(&task.created);
        for (row, &end) in rows.iter_mut().zip(&ends) {
            if created < end && !closed_at(task, &events, end) {
                row.open += 1;
            }
        }
    }
    rows
}

/// Reads as closed at the instant `end`, the start of the next week: closed before it,
/// or away in a decay that began before it and ended at or after it.
fn closed_at(task: &Task, events: &Events<'_>, end: OffsetDateTime) -> bool {
    task.closed
        .as_deref()
        .is_some_and(|closed| instant(closed) < end)
        || events
            .ended
            .iter()
            .any(|ended| instant(&ended.receipt.at) < end && instant(&ended.ended_by.at) >= end)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Wednesday: the weeks run from Monday 2026-10-19 to Monday 2026-12-07.
    const NOW: &str = "2026-12-09T12:00:00Z";
    const CREATED: &str = "2026-10-20T09:00:00Z";
    const DECAYED_AT: &str = "2026-11-04T10:00:00Z";
    const RECEIPT: &str =
        "decayed: was todo; class default; lifetime 30d; last attention 2026-10-05";

    fn record(status: &str, frontmatter: &str, notes: &[(&str, &str)]) -> Task {
        record_created(CREATED, status, frontmatter, notes)
    }

    fn record_created(
        created: &str,
        status: &str,
        frontmatter: &str,
        notes: &[(&str, &str)],
    ) -> Task {
        let tags = if frontmatter.contains("tags:") {
            ""
        } else {
            "tags: []\n"
        };
        let mut text = format!(
            "---\nid: sci-000001\ntitle: T\nstatus: {status}\npriority: 2\n\
             created: {created}\nupdated: {created}\ndepends: []\n{tags}{frontmatter}---\n\n\
             ## Notes\n\n- {created} (add): created\n"
        );
        for (at, body) in notes {
            text.push_str(&format!("- {at} (test): {body}\n"));
        }
        crate::history::fixture(&text, "tasks/sci-000001.md").unwrap()
    }

    fn rows(scan: &[Task]) -> Vec<TrendRow> {
        trend(scan, crate::time::parse(NOW).unwrap())
    }

    fn column(scan: &[Task], pick: fn(&TrendRow) -> usize) -> Vec<usize> {
        rows(scan).iter().map(pick).collect()
    }

    #[test]
    fn weeks_run_monday_to_sunday_and_the_last_holds_now() {
        let sunday = record_created("2026-11-29T23:59:59Z", "todo", "", &[]);
        let monday = record_created("2026-11-30T00:00:00Z", "todo", "", &[]);
        let scan = [sunday, monday];
        let weeks: Vec<String> = rows(&scan).into_iter().map(|row| row.week).collect();
        assert_eq!(
            weeks,
            [
                "2026-10-19",
                "2026-10-26",
                "2026-11-02",
                "2026-11-09",
                "2026-11-16",
                "2026-11-23",
                "2026-11-30",
                "2026-12-07"
            ]
        );
        assert_eq!(column(&scan, |r| r.created), [0, 0, 0, 0, 0, 1, 1, 0]);
        assert_eq!(column(&scan, |r| r.open), [0, 0, 0, 0, 0, 1, 2, 2]);
    }

    #[test]
    fn a_later_revive_keeps_the_decay_week_and_leaves_open_only_while_away() {
        let standing = record(
            "dropped",
            &format!("tags: [decayed]\nclosed: {DECAYED_AT}\n"),
            &[(DECAYED_AT, RECEIPT)],
        );
        let revived = record(
            "todo",
            "",
            &[(DECAYED_AT, RECEIPT), ("2026-11-18T08:00:00Z", "revived")],
        );
        let decay_week = [0, 0, 1, 0, 0, 0, 0, 0];
        assert_eq!(column(&[standing], |r| r.decayed), decay_week);
        assert_eq!(
            column(std::slice::from_ref(&revived), |r| r.decayed),
            decay_week
        );
        assert_eq!(
            column(std::slice::from_ref(&revived), |r| r.revived),
            [0, 0, 0, 0, 1, 0, 0, 0]
        );
        assert_eq!(column(std::slice::from_ref(&revived), |r| r.closed), [0; 8]);
        assert_eq!(column(&[revived], |r| r.open), [1, 1, 0, 0, 1, 1, 1, 1]);
    }

    #[test]
    fn a_confirmed_drop_stays_decayed_and_a_deliberate_drop_is_closed() {
        let confirmed = record(
            "dropped",
            &format!("closed: {DECAYED_AT}\n"),
            &[
                (DECAYED_AT, RECEIPT),
                ("2026-11-10T08:00:00Z", "decay confirmed"),
            ],
        );
        assert_eq!(
            column(std::slice::from_ref(&confirmed), |r| r.decayed),
            [0, 0, 1, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            column(std::slice::from_ref(&confirmed), |r| r.closed),
            [0; 8]
        );
        assert_eq!(column(&[confirmed], |r| r.open), [1, 1, 0, 0, 0, 0, 0, 0]);

        let dropped = record(
            "dropped",
            &format!("closed: {DECAYED_AT}\n"),
            &[(DECAYED_AT, "dropped")],
        );
        assert_eq!(
            column(std::slice::from_ref(&dropped), |r| r.closed),
            [0, 0, 1, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            column(std::slice::from_ref(&dropped), |r| r.decayed),
            [0; 8]
        );
        assert_eq!(column(&[dropped], |r| r.open), [1, 1, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_reopen_after_a_confirmed_drop_ends_the_absence_without_a_revival() {
        let reopened = record(
            "todo",
            "",
            &[
                (DECAYED_AT, RECEIPT),
                ("2026-11-10T08:00:00Z", "decay confirmed"),
                ("2026-11-18T08:00:00Z", "reopened"),
            ],
        );
        assert_eq!(
            column(std::slice::from_ref(&reopened), |r| r.decayed),
            [0, 0, 1, 0, 0, 0, 0, 0]
        );
        assert_eq!(
            column(std::slice::from_ref(&reopened), |r| r.revived),
            [0; 8]
        );
        assert_eq!(column(&[reopened], |r| r.open), [1, 1, 0, 0, 1, 1, 1, 1]);
    }

    #[test]
    fn prose_revived_note_changes_no_row() {
        let plain = record("todo", "", &[]);
        let prose = record(
            "todo",
            "",
            &[
                ("2026-11-04T10:00:00Z", "revived"),
                ("2026-11-05T10:00:00Z", "decayed: the old parser, mostly"),
            ],
        );
        assert_eq!(rows(&[prose]), rows(&[plain]));
    }

    #[test]
    fn same_second_decay_revive_drop_counts_one_decay_one_revival_one_closure() {
        let task = record(
            "dropped",
            &format!("closed: {DECAYED_AT}\n"),
            &[
                (DECAYED_AT, RECEIPT),
                (DECAYED_AT, "revived"),
                (DECAYED_AT, "dropped"),
            ],
        );
        let week = [0, 0, 1, 0, 0, 0, 0, 0];
        assert_eq!(column(std::slice::from_ref(&task), |r| r.decayed), week);
        assert_eq!(column(std::slice::from_ref(&task), |r| r.revived), week);
        assert_eq!(column(&[task], |r| r.closed), week);
    }

    #[test]
    fn an_ambiguous_standing_set_counts_one_decay() {
        let task = record(
            "dropped",
            &format!("tags: [decayed]\nclosed: {DECAYED_AT}\n"),
            &[(DECAYED_AT, RECEIPT), (DECAYED_AT, RECEIPT)],
        );
        assert_eq!(column(&[task], |r| r.decayed), [0, 0, 1, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_moved_tombstone_counts_nowhere() {
        let moved = record(
            "moved",
            &format!("moved_to: ext-000002\nclosed: {DECAYED_AT}\n"),
            &[],
        );
        let empty = rows(&[]);
        assert_eq!(rows(&[moved]), empty);
        assert!(empty.iter().all(|row| row.created + row.open == 0));
    }
}
