// Match whole historical markers. Unknown park options stay searchable
// as authored text, even when newer tracker versions write them.
pub(super) fn prose(text: &str) -> Option<&str> {
    const PREFIXES: [&str; 7] = [
        "retained: ",
        "retention operation: ",
        "retention checkpoint: ",
        "retention resolution: ",
        "archived-notes: ",
        "multipart: ",
        "blob: ",
    ];
    if matches!(text, "created" | "started" | "resumed" | "done" | "dropped")
        || PREFIXES.iter().any(|p| text.starts_with(p))
        || text
            .strip_prefix("completed; next due ")
            .is_some_and(crate::repo::is_iso_date)
        || crate::attachments::parse_ledger_note(text).is_some()
    {
        return None;
    }
    Some(park_step(text).unwrap_or(text))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn park_step(text: &str) -> Option<&str> {
    let (options, step) = text
        .strip_prefix("parked (waiting on ")?
        .split_once("): ")?;
    let mut options = options;
    if let Some((head, id)) = options.rsplit_once(", decision ") {
        if id.len() != 36
            || !id
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f' | b'-'))
        {
            return None;
        }
        options = head;
    }
    if let Some((head, condition)) = options.split_once("; ") {
        if !matches!(condition, "idle" | "headless") {
            let minutes = condition
                .strip_prefix("idle, ")
                .or_else(|| condition.strip_prefix("headless, "))
                .unwrap_or(condition);
            if !digits(minutes.strip_suffix(" min")?) {
                return None;
            }
        }
        options = head;
    }
    if let Some((who, reason)) = options.split_once(", ") {
        if !matches!(
            reason,
            "review"
                | "decision"
                | "approval"
                | "environment"
                | "dependency"
                | "session"
                | "capability"
                | "quiet"
        ) {
            return None;
        }
        options = who;
    }
    (matches!(options, "agent" | "user") && !step.is_empty()).then_some(step)
}

#[test]
fn omit_only_whole_markers() {
    for text in [
        "created",
        "started",
        "resumed",
        "done",
        "dropped",
        "completed; next due 2024-02-29",
        "retained: x",
        "retention operation: x",
        "retention resolution: x",
        "retention checkpoint: x",
        "archived-notes: x",
        "multipart: x",
        "blob: x",
    ] {
        assert_eq!(prose(text), None, "{text}");
    }
    for text in [
        "Done with tests",
        "created branch",
        "completed; next due 2023-02-29",
        "completed; next due 0000-01-01",
        "retained:idea",
    ] {
        assert_eq!(prose(text), Some(text));
    }
}

#[test]
fn ledger_events_stay_out_of_search() {
    let longest = "a".repeat(128);
    let attach = "attached: _-a.b (123 bytes): caption: (3 bytes)\nsecond line";
    for text in [
        "attached: a (0 bytes)",
        "attached: _-a.b (123 bytes): caption",
        "detached: x.txt: reason",
        attach,
        "detached: _-a.b: replaced:\nwrong file",
        attach,
        &format!("attached: {longest} (1 bytes)"),
    ] {
        assert!(
            crate::attachments::parse_ledger_note(text).is_some(),
            "{text}"
        );
        assert_eq!(prose(text), None, "{text}");
    }
}

#[test]
fn ledger_lookalikes_stay_searchable() {
    for text in [
        "attached: .file (1 bytes)",
        "attached: a/b (2 bytes)",
        &format!("attached: {} (1 bytes)", "a".repeat(129)),
        "attached: a ( bytes)",
        "attached: a (２ bytes)",
        "attached: a (1 bytes) please",
        "detached: x: ",
        "detached: x",
    ] {
        assert!(
            crate::attachments::parse_ledger_note(text).is_none(),
            "{text}"
        );
        assert_eq!(prose(text), Some(text));
    }
}

#[test]
fn only_frozen_park_grammar_strips_the_envelope() {
    for options in [
        "user",
        "agent, quiet; headless",
        "user, review; idle, 90 min",
        "agent; 3 min",
        "user, decision, decision 01234567-0123-0123-0123-0123456789ab",
    ] {
        let text = format!("parked (waiting on {options}): next): step");
        assert_eq!(prose(&text), Some("next): step"));
    }
    for options in [
        "user; tty",
        "agent; user-present",
        "agent; pin main",
        "agent; open deps: x",
        "user; on decision accept",
        "user; idle, 3 min, decision bad",
    ] {
        let text = format!("parked (waiting on {options}): next");
        assert_eq!(prose(&text), Some(text.as_str()));
    }
}
