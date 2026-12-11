//! Decayed records planted as files: no command creates one until `tasks decay` lands,
//! and the readers under test need the exact shape a decay writes (§3 of the task
//! lifetimes design): `status: dropped`, the `decayed` tag, and one receipt note whose
//! stamp equals `closed`.

use std::path::Path;

/// The stamp a planted decay carries, on both `closed` and its receipt.
pub const DECAYED_AT: &str = "2026-11-01T00:00:00Z";

/// The receipt a decay from `was` writes.
pub fn receipt(was: &str) -> String {
    format!("decayed: was {was}; class default; lifetime 30d; last attention 2026-09-01")
}

/// Writes `<dir>/tasks/<id>.md` as a record decayed from `was` at `DECAYED_AT`.
/// `frontmatter` holds extra header lines (`parent: …\n`, `depends: [...]\n`); a
/// `depends:` line there replaces the empty default.
pub fn plant_decayed(dir: &Path, id: &str, was: &str, frontmatter: &str) {
    plant(
        dir,
        id,
        "dropped",
        &["decayed"],
        frontmatter,
        &[(DECAYED_AT, &receipt(was))],
    );
}

/// Writes `<dir>/tasks/<id>.md` with the given status, tags, extra header lines and
/// notes after `created`. A closed status gets `closed: DECAYED_AT`.
pub fn plant(
    dir: &Path,
    id: &str,
    status: &str,
    tags: &[&str],
    frontmatter: &str,
    notes: &[(&str, &str)],
) {
    let closed = if matches!(status, "done" | "dropped") {
        format!("closed: {DECAYED_AT}\n")
    } else {
        String::new()
    };
    let depends = if frontmatter.contains("depends:") {
        ""
    } else {
        "depends: []\n"
    };
    let mut text = format!(
        "---\nid: {id}\ntitle: Planted {id}\nstatus: {status}\npriority: 2\n\
created: 2026-09-01T00:00:00Z\nupdated: {DECAYED_AT}\n{closed}{depends}tags: [{}]\n{frontmatter}---\n\n\
## Notes\n\n- 2026-09-01T00:00:00Z (add): created\n",
        tags.join(", ")
    );
    for (at, body) in notes {
        text.push_str(&format!("- {at} (decay): {body}\n"));
    }
    std::fs::write(dir.join(format!("tasks/{id}.md")), text).unwrap();
}

/// Rewrites the existing open record `<dir>/tasks/<id>.md` as decayed at `DECAYED_AT`,
/// keeping its links: the status becomes `dropped`, `closed` and the `decayed` tag are
/// added, and the receipt names the status it had.
pub fn decay_record(dir: &Path, id: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let status_line = text
        .lines()
        .find(|line| line.starts_with("status: "))
        .unwrap()
        .to_string();
    let was = status_line.trim_start_matches("status: ").to_string();
    assert!(
        matches!(was.as_str(), "idea" | "todo" | "blocked"),
        "{id} is {was}; only an idea, todo or blocked task decays"
    );
    let tags_line = text
        .lines()
        .find(|line| line.starts_with("tags: ["))
        .unwrap()
        .to_string();
    let tags = tags_line
        .trim_start_matches("tags: [")
        .trim_end_matches(']');
    let new_tags = if tags.is_empty() {
        "tags: [decayed]".to_string()
    } else {
        format!("tags: [decayed, {tags}]")
    };
    let mut text = text
        .replacen(&status_line, "status: dropped", 1)
        .replacen(&tags_line, &new_tags, 1)
        .replacen(
            "\ndepends:",
            &format!("\nclosed: {DECAYED_AT}\ndepends:"),
            1,
        );
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("- {DECAYED_AT} (decay): {}\n", receipt(&was)));
    std::fs::write(path, text).unwrap();
}
