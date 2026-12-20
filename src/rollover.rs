//! Local calendar days through the real command path. The viewer's zone must be in place
//! before the process starts (the C library reads `TZ` once), so the test reruns this test
//! binary as a child with `TZ` set; the child runs `init` and `show` through [`super::run`]
//! with the case's reference instant as the render clock (the published calendar cases in
//! docs/task-colours.json).

use crate::palette::Palette;
use crate::recipe;
use std::ffi::OsString;
use std::path::Path;

/// Names the child test and carries `<event> <reference> <defer>` to it.
const CHILD: &str = "TASKS_ROLLOVER_CHILD";
const CHILD_TEST: &str = "rollover::child_renders_show_at_the_reference_instant";
/// Days from the reference's local day to the case's date-only deferral: near enough
/// that the deferred row is shaded mid-scale rather than saturated, and computed from
/// each case's fixed reference instant so the wall clock never moves it.
const DEFER_AHEAD: i64 = 3;
const MARK: &str = "=== ";

fn builtin_palette_text(palette: &Palette) -> String {
    let hex = |c: crate::palette::Rgb| format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    format!(
        "fg={} bg={} cyan={} magenta={}",
        hex(palette.fg),
        hex(palette.bg),
        hex(palette.cyan),
        hex(palette.magenta.expect("the built-in palette has magenta"))
    )
}

fn write_out(text: &str) {
    super::write_to(std::io::stdout().lock(), text).expect("child stdout");
}

/// The child half: inert unless the parent named a case.
#[test]
fn child_renders_show_at_the_reference_instant() {
    let Some(case) = std::env::var(CHILD).ok() else {
        return;
    };
    let mut words = case.split(' ');
    let (Some(event), Some(reference), Some(defer), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        panic!("<event> <reference> <defer>: {case}");
    };
    let reference = crate::time::parse(reference).expect("a UTC reference instant");
    let clock = move || reference;
    let args = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    super::run(&args(&["tasks", "init", "--prefix", "rt"]), &clock);
    std::fs::write(
        "tasks/rt-000001.md",
        format!(
            "---\nid: rt-000001\ntitle: Rollover\nstatus: todo\npriority: 2\n\
             created: {event}\nupdated: {event}\ndefer: {defer}\ndepends: []\ntags: []\n---\n\n\
             ## Notes\n\n- {event} (main): event note\n"
        ),
    )
    .expect("write the fixture record");
    for color in ["never", "always"] {
        write_out(&format!("{MARK}{color}\n"));
        super::run(
            &args(&["tasks", "--pretty", "--color", color, "show", "rt-000001"]),
            &clock,
        );
    }
    write_out(&format!("{MARK}end\n"));
}

struct Calendar {
    event: String,
    reference: String,
    local_date: String,
    distance: u64,
}

impl Calendar {
    /// The event's local wall-clock time in `America/New_York`, for the note header.
    fn local_time(&self) -> &'static str {
        match self.event.as_str() {
            "2026-11-30T23:30:00Z" => "18:30",
            "2026-03-08T05:30:00Z" => "00:30",
            "2026-11-01T04:05:00Z" => "00:05",
            other => panic!("no local time recorded for {other}"),
        }
    }

    /// The date-only deferral `DEFER_AHEAD` days after the reference's local day.
    fn defer(&self) -> String {
        let today = day(&self.local_date) + ::time::Duration::days(self.distance as i64);
        (today + ::time::Duration::days(DEFER_AHEAD)).to_string()
    }
}

fn calendar_cases() -> Vec<Calendar> {
    let document: serde_json::Value = serde_json::from_str(recipe::DOCUMENT).unwrap();
    document["calendar_cases"]
        .as_array()
        .expect("calendar_cases")
        .iter()
        .map(|case| {
            assert_eq!(case["zone"], "America/New_York");
            Calendar {
                event: case["event"].as_str().unwrap().into(),
                reference: case["reference"].as_str().unwrap().into(),
                local_date: case["local_date"].as_str().unwrap().into(),
                distance: case["distance"].as_u64().unwrap(),
            }
        })
        .collect()
}

fn run_child(case: &Calendar, home: &Path, project: &Path) -> String {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env_clear()
        .current_dir(project)
        .env("PATH", std::env::var_os("PATH").expect("PATH"))
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("USER", "tester")
        .env("LC_ALL", "C")
        .env("COLUMNS", "100")
        .env("TZ", "America/New_York")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("TASKS_PALETTE", builtin_palette_text(&Palette::builtin()))
        .env(
            CHILD,
            format!("{} {} {}", case.event, case.reference, case.defer()),
        );
    for key in ["GIT_CEILING_DIRECTORIES", "TMPDIR", "RUST_MIN_STACK"] {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    let out = command.output().unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success(),
        "child failed: {stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

fn section<'a>(stdout: &'a str, name: &str) -> &'a str {
    let start = stdout
        .find(&format!("{MARK}{name}\n"))
        .unwrap_or_else(|| panic!("no {name} section: {stdout}"))
        + MARK.len()
        + name.len()
        + 1;
    let end = start + stdout[start..].find(MARK).expect("a following mark");
    &stdout[start..end]
}

fn row<'a>(text: &'a str, label: &str) -> &'a str {
    text.lines()
        .find(|line| strip(line).starts_with(&format!("{label}:")))
        .unwrap_or_else(|| panic!("no {label} row: {text}"))
}

/// `text` without its SGR sequences.
fn strip(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("\x1b[") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 2..];
        let end = tail.find('m').expect("an SGR sequence ends in m");
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn shade(distance: u64) -> String {
    let palette = Palette::builtin();
    let color = palette
        .cyan
        .mix(palette.old(), crate::style::fade(distance));
    format!("\x1b[38;2;{};{};{}m", color.r, color.g, color.b)
}

fn day(text: &str) -> ::time::Date {
    crate::time::calendar_day(text).unwrap()
}

#[test]
fn local_days_label_and_shade_dates_through_show() {
    let cases = calendar_cases();
    assert_eq!(cases.len(), 4, "the four published rollover rows");
    for case in cases {
        let home = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let project = project.path().canonicalize().unwrap();
        let stdout = run_child(&case, home.path(), &project);
        let context = format!("{} at {}", case.event, case.reference);

        let plain = section(&stdout, "never");
        assert_eq!(
            row(plain, "created"),
            format!("created:  {}", case.local_date),
            "{context}"
        );
        assert_eq!(
            row(plain, "updated"),
            format!("updated:  {}", case.event),
            "the exact stamp keeps its spelling: {context}"
        );
        let defer = case.defer();
        // `(due)` may follow: show judges due against the wall clock, not the render clock.
        assert!(
            row(plain, "deferred").starts_with(&format!("deferred: until {defer}")),
            "a date-only value is a calendar day already: {context}: {plain}"
        );
        assert!(
            plain.contains(&format!(
                "\n{} {}  main\n    event note\n",
                case.local_date,
                case.local_time()
            )),
            "a note header names one local moment: {context}: {plain}"
        );
        assert!(!plain.contains('\x1b'), "{plain:?}");

        let painted = section(&stdout, "always");
        let expected = shade(case.distance);
        assert!(
            row(painted, "created").contains(&format!("{expected}{}\x1b[0m", case.local_date)),
            "created at distance {}: {context}: {painted:?}",
            case.distance
        );
        assert!(
            row(painted, "updated").contains(&format!("{expected}{}\x1b[0m", case.event)),
            "the stamp is shaded by its local day: {context}: {painted:?}"
        );
        assert!(
            row(painted, "deferred")
                .contains(&format!("{}{defer}\x1b[0m", shade(DEFER_AHEAD as u64))),
            "{context}: {painted:?}"
        );
    }
}
