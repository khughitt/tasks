use crate::error::{Error, Result};
use crate::frontmatter::{self, Value};
use crate::model::{
    Complexity, HarnessProvenance, Note, NoteOccurrence, Origin, Process, Ref, Size, Status, Task,
    TaskId,
};

pub const REFS_DELIMITER: &str = "## References";
pub const ENTRIES_DELIMITER: &str = "## Entries";
pub const NOTES_DELIMITER: &str = "## Notes";
/// The longest `tldr`, in display cells.
pub const TLDR_MAX_CELLS: usize = 160;
const KEYS: [&str; 39] = [
    "id",
    "title",
    "status",
    "priority",
    "size",
    "complexity",
    "process",
    "parallel",
    "lane",
    "reviewed",
    "awaiting_user",
    "reviewed_at",
    "needs",
    "every",
    "defer",
    "wake_on",
    "note_archives",
    "owner",
    "created",
    "updated",
    "started",
    "completed",
    "closed",
    "last_done",
    "depends",
    "related",
    "follows",
    "pieces",
    "parent",
    "tags",
    "source",
    "model",
    "agent",
    "origin",
    "spec",
    "plan",
    "step",
    "moved_to",
    "moved_from",
];

fn perr(file: &str, detail: impl Into<String>) -> Error {
    Error::Parse {
        file: file.into(),
        detail: detail.into(),
    }
}

#[derive(Debug)]
pub struct PhysicalTask {
    metadata: Task,
    pub inline_notes: Vec<Note>,
    pub archives: Vec<crate::history::ArchiveDescriptor>,
}

impl PhysicalTask {
    #[allow(dead_code)]
    pub fn format(&self) -> u8 {
        self.metadata.format
    }
    pub fn id(&self) -> &TaskId {
        &self.metadata.id
    }
    pub fn title(&self) -> &str {
        &self.metadata.title
    }

    pub fn status(&self) -> Status {
        self.metadata.status
    }
    pub fn updated(&self) -> &str {
        &self.metadata.updated
    }
    pub fn parent(&self) -> Option<&TaskId> {
        self.metadata.parent.as_ref()
    }
    /// The body as the record stores it: what reading the record back gives.
    pub fn body(&self) -> &str {
        &self.metadata.body
    }

    /// The notes `newer` appends to this record when appending them is its only change
    /// besides `updated`: the same fields and body, the same note archives, and inline
    /// notes that extend these. `None` for any other difference, or none at all.
    pub(crate) fn appended_notes<'a>(&self, newer: &'a PhysicalTask) -> Option<&'a [Note]> {
        if self.archives != newer.archives {
            return None;
        }
        let mut metadata = self.metadata.clone();
        metadata.updated.clone_from(&newer.metadata.updated);
        if metadata != newer.metadata {
            return None;
        }
        let old = &self.inline_notes;
        (newer.inline_notes.len() > old.len() && newer.inline_notes.starts_with(old))
            .then(|| &newer.inline_notes[old.len()..])
    }

    pub(crate) fn assemble(mut self, notes: Vec<Note>) -> Task {
        self.metadata.notes = notes;
        self.metadata.note_archives = self.archives;
        self.metadata
    }

    pub(crate) fn project(task: &Task, inline_notes: Vec<Note>) -> Self {
        let mut metadata = task.clone();
        metadata.notes.clear();
        metadata.note_archives.clear();
        Self {
            metadata,
            inline_notes,
            archives: task.note_archives.clone(),
        }
    }
}

fn split_frontmatter<'a>(text: &'a str, file: &str) -> Result<(&'a str, &'a str)> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or_else(|| perr(file, "missing opening ---"))?;
    rest.split_once("\n---\n")
        .ok_or_else(|| perr(file, "missing closing ---"))
}

/// Read just the relation that could make a forced action a goal. A parent
/// declaration always occupies its own line in the physical grammar. Without
/// one, even an unrelated broken record supplies no incoming edge.
pub(crate) fn declared_parent(text: &str, file: &str) -> Result<Option<TaskId>> {
    if !text.lines().any(|line| line.starts_with("parent:")) {
        return Ok(None);
    }
    let (header, _) = split_frontmatter(text, file)?;
    let fields = parse_numbered_fields(
        header
            .lines()
            .enumerate()
            .filter(|(_, line)| line.starts_with("parent:"))
            .map(|(index, line)| (index + 1, line)),
        file,
    )?;
    match fields.first().map(|(_, value)| value) {
        None => Ok(None),
        Some(Value::Scalar(value)) => TaskId::parse(value)
            .map(Some)
            .map_err(|e| perr(file, e.to_string())),
        Some(_) => Err(perr(file, "parent must be a scalar")),
    }
}

fn parse_fields(text: &str, file: &str) -> Result<Vec<(String, Value)>> {
    parse_numbered_fields(
        text.lines()
            .enumerate()
            .map(|(index, line)| (index + 1, line)),
        file,
    )
}

fn parse_numbered_fields<'a>(
    lines: impl IntoIterator<Item = (usize, &'a str)>,
    file: &str,
) -> Result<Vec<(String, Value)>> {
    frontmatter::parse_lines(lines).map_err(|e| match e {
        Error::Parse { detail, .. } => perr(file, detail),
        other => other,
    })
}

pub fn parse_physical(text: &str, file: &str) -> Result<PhysicalTask> {
    parse_physical_with(text, file, false)
}

/// `parse_physical` that also admits `long_title` and `tldr` below the titles format,
/// for the `$EDITOR` save, which promotes the record before writing it.
pub fn parse_physical_admitting_titles(text: &str, file: &str) -> Result<PhysicalTask> {
    parse_physical_with(text, file, true)
}

fn parse_physical_with(text: &str, file: &str, admit_titles: bool) -> Result<PhysicalTask> {
    let format = match crate::entries::inspect_envelope(text, file)? {
        crate::entries::RecordEnvelope::Format1 => 1u8,
        crate::entries::RecordEnvelope::Current(version) => version,
        crate::entries::RecordEnvelope::Future(future) => return Err(future.refusal()),
    };
    let (fm, after) = split_frontmatter(text, file)?;
    let fm = quote_timestamps(fm);
    let pairs = parse_fields(&fm, file)?;
    for (k, _) in &pairs {
        if format >= 2 && k == "awaiting_user" {
            return Err(perr(
                file,
                "awaiting_user is forbidden in format 2; human waiting is derived from open decisions",
            ));
        }
        let allowed = KEYS.contains(&k.as_str())
            || (format >= 2 && matches!(k.as_str(), "format" | "open_decisions"))
            || ((admit_titles || format >= crate::entries::TITLES_FORMAT)
                && matches!(k.as_str(), "long_title" | "tldr"));
        if !allowed {
            return Err(perr(file, format!("unknown key {k:?}")));
        }
    }
    let scalar = |k: &str| -> Result<Option<String>> {
        match pairs.iter().find(|(key, _)| key == k) {
            None => Ok(None),
            Some((_, Value::Scalar(s))) => Ok(Some(s.clone())),
            Some((_, Value::List(_) | Value::Raw(_))) => {
                Err(perr(file, format!("{k} must be a scalar")))
            }
        }
    };
    let required = |k: &str| -> Result<String> {
        scalar(k)?.ok_or_else(|| perr(file, format!("missing {k}")))
    };
    let list = |k: &str| -> Result<Vec<String>> {
        match pairs.iter().find(|(key, _)| key == k) {
            None => Err(perr(file, format!("missing {k}"))),
            Some((_, Value::List(v))) => Ok(v.clone()),
            Some((_, Value::Scalar(_) | Value::Raw(_))) => {
                Err(perr(file, format!("{k} must be a list")))
            }
        }
    };
    // Absent is false; a value that is neither boolean is an error, never a falsy default.
    let boolean = |k: &str| -> Result<bool> {
        match scalar(k)? {
            None => Ok(false),
            Some(v) if v == "true" => Ok(true),
            Some(v) if v == "false" => Ok(false),
            Some(v) => Err(perr(file, format!("{k} must be true or false, not {v:?}"))),
        }
    };
    // An optional list: absent is empty. `tags` and `depends` stay required.
    let optional_list = |k: &str| -> Result<Vec<String>> {
        match pairs.iter().find(|(key, _)| key == k) {
            None => Ok(Vec::new()),
            Some((_, Value::List(v))) => Ok(v.clone()),
            Some((_, Value::Scalar(_) | Value::Raw(_))) => {
                Err(perr(file, format!("{k} must be a list")))
            }
        }
    };
    let priority: u8 = required("priority")?
        .parse()
        .map_err(|_| perr(file, "priority must be an integer 0-4"))?;
    if priority > 4 {
        return Err(perr(file, "priority must be 0-4"));
    }
    let created = required("created")?;
    let updated = required("updated")?;
    crate::time::parse(&created).map_err(|e| perr(file, e.to_string()))?;
    crate::time::parse(&updated).map_err(|e| perr(file, e.to_string()))?;
    let depends = list("depends")?
        .iter()
        .map(|d| TaskId::parse(d))
        .collect::<Result<Vec<_>>>()
        .map_err(|e| perr(file, e.to_string()))?;
    let (body, refs, entries, notes) = split_body(after, file, format)?;
    let open_decisions = if format >= 2 {
        optional_list("open_decisions")?
    } else {
        Vec::new()
    };
    let archives = optional_list("note_archives")?
        .iter()
        .map(|value| {
            crate::history::ArchiveDescriptor::parse(value)
                .map_err(|error| perr(file, error.to_string()))
        })
        .collect::<Result<Vec<_>>>()?;
    crate::history::validate_descriptors(&archives)
        .map_err(|error| perr(file, error.to_string()))?;
    let mut task = Task {
        format,
        open_decisions,
        entries,
        note_archives: Vec::new(),
        wake_on: optional_list("wake_on")?
            .iter()
            .map(|value| TaskId::parse(value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| perr(file, error.to_string()))?,
        related: optional_list("related")?
            .iter()
            .map(|value| TaskId::parse(value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| perr(file, error.to_string()))?,
        follows: optional_list("follows")?
            .iter()
            .map(|value| TaskId::parse(value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| perr(file, error.to_string()))?,
        pieces: optional_list("pieces")?
            .iter()
            .map(|value| TaskId::parse(value))
            .collect::<Result<Vec<_>>>()
            .map_err(|error| perr(file, error.to_string()))?,
        id: TaskId::parse(&required("id")?).map_err(|e| perr(file, e.to_string()))?,
        title: required("title")?,
        long_title: scalar("long_title")?,
        tldr: scalar("tldr")?,
        status: Status::parse(&required("status")?).map_err(|e| perr(file, e.to_string()))?,
        priority,
        size: scalar("size")?
            .map(|s| Size::parse(&s))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        complexity: scalar("complexity")?
            .map(|s| Complexity::parse(&s))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        process: scalar("process")?
            .map(|s| Process::parse(&s))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        parallel: boolean("parallel")?,
        lane: boolean("lane")?,
        reviewed: boolean("reviewed")?,
        awaiting_user: boolean("awaiting_user")?,
        reviewed_at: scalar("reviewed_at")?,
        needs: optional_list("needs")?,
        every: scalar("every")?
            .map(|value| crate::periodic::Interval::parse(&value))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        defer: scalar("defer")?
            .map(|value| crate::defer::Defer::parse(&value))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        owner: scalar("owner")?,
        created,
        updated,
        started: scalar("started")?,
        completed: scalar("completed")?,
        closed: scalar("closed")?,
        last_done: scalar("last_done")?,
        depends,
        parent: scalar("parent")?
            .map(|p| TaskId::parse(&p))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        tags: list("tags")?,
        source: scalar("source")?,
        model: scalar("model")?,
        agent: scalar("agent")?,
        origin: scalar("origin")?
            .map(|s| Origin::parse(&s))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        spec: scalar("spec")?,
        plan: scalar("plan")?,
        step: scalar("step")?,
        moved_to: scalar("moved_to")?
            .map(|v| TaskId::parse(&v))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        moved_from: scalar("moved_from")?
            .map(|v| TaskId::parse(&v))
            .transpose()
            .map_err(|e| perr(file, e.to_string()))?,
        body,
        refs,
        notes,
    };
    validate_task(&task).map_err(|e| perr(file, e.to_string()))?;
    let inline_notes = std::mem::take(&mut task.notes);
    Ok(PhysicalTask {
        metadata: task,
        inline_notes,
        archives,
    })
}

/// Frontmatter keys holding a timestamp (the one scalar containing `:`). Single source for
/// the parse-time quoting and the rename rewrite's raw write-back, so they cannot drift.
pub const TIMESTAMP_KEYS: [&str; 7] = [
    "created",
    "updated",
    "started",
    "completed",
    "reviewed_at",
    "closed",
    "last_done",
];

/// Timestamps are the one schema scalar containing `:`; quote them for the strict subset
/// parser. Shared with the rename rewrite, which must round-trip a file it did not write.
pub fn quote_timestamps(fm: &str) -> String {
    fm.lines()
        .map(|line| {
            if TIMESTAMP_KEYS
                .iter()
                .any(|k| line.strip_prefix(k).is_some_and(|r| r.starts_with(": ")))
            {
                let (k, v) = line.split_once(':').expect("prefix matched");
                format!("{k}: \"{}\"", v.trim_start())
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

type BodyParts = (String, Vec<Ref>, Vec<crate::entries::Entry>, Vec<Note>);

fn split_body(after: &str, file: &str, format: u8) -> Result<BodyParts> {
    let mut body = Vec::new();
    let mut refs = Vec::new();
    let mut entries = Vec::new();
    let mut in_refs = false;
    let mut in_entries = false;
    let mut notes: Vec<Note> = Vec::new();
    let mut in_notes = false;
    // Whether the current note has already had a `provenance:` continuation line.
    let mut continued = false;
    for line in after.lines() {
        if line == REFS_DELIMITER {
            if in_entries {
                return Err(perr(file, "## References after ## Entries"));
            }
            if in_notes {
                return Err(perr(file, "## References after ## Notes"));
            }
            if in_refs {
                return Err(perr(file, "second ## References heading"));
            }
            in_refs = true;
            continue;
        }
        if format >= 2 && line == ENTRIES_DELIMITER {
            if in_notes {
                return Err(perr(file, "## Entries after ## Notes"));
            }
            if in_entries {
                return Err(perr(file, "second ## Entries heading"));
            }
            in_refs = false;
            in_entries = true;
            continue;
        }
        if line == NOTES_DELIMITER {
            if in_notes {
                return Err(perr(file, "second ## Notes heading"));
            }
            in_refs = false;
            in_entries = false;
            in_notes = true;
            continue;
        }
        if !in_notes && in_refs {
            if !line.trim().is_empty() {
                let text = line
                    .strip_prefix("- ")
                    .ok_or_else(|| perr(file, format!("malformed reference line {line:?}")))?;
                refs.push(
                    crate::refs::parse_entry(text)
                        .map_err(|error| perr(file, error.to_string()))?,
                );
            }
        } else if !in_notes && in_entries {
            if !line.trim().is_empty() {
                entries.push(
                    crate::entries::parse_entry_line(line).map_err(|detail| perr(file, detail))?,
                );
            }
        } else if !in_notes {
            body.push(line);
        } else if let Some(json) = line.strip_prefix("  provenance: ") {
            let note = notes
                .last_mut()
                .ok_or_else(|| perr(file, "orphan provenance line"))?;
            if continued {
                return Err(perr(file, "duplicate provenance line"));
            }
            continued = true;
            // Serde structs also accept positional arrays; the note contract is an object.
            if !json.trim_start().starts_with('{') {
                return Err(perr(file, "note provenance must be a JSON object"));
            }
            let keys: ContinuationKeys = serde_json::from_str(json)
                .map_err(|error| perr(file, format!("invalid note provenance: {error}")))?;
            let (provenance, occurrence) = keys
                .split()
                .map_err(|detail| perr(file, format!("invalid note provenance: {detail}")))?;
            note.provenance = provenance;
            note.occurrence = occurrence;
        } else if !line.trim().is_empty() {
            continued = false;
            notes.push(
                parse_note_line(line)
                    .ok_or_else(|| perr(file, format!("malformed note line {line:?}")))?,
            );
        }
    }
    let body = body.join("\n");
    let body = body
        .strip_prefix('\n')
        .unwrap_or(&body)
        .trim_end()
        .to_string();
    Ok((body, refs, entries, notes))
}

fn validate_notes(notes: &[Note]) -> Result<()> {
    for note in notes {
        crate::time::parse(&note.at)?;
        validate_owner(&note.by)?;
        validate_note_text(&note.text)?;
        validate_note_keys(note.provenance.as_ref(), &note.occurrence)
            .map_err(Error::Validation)?;
    }
    Ok(())
}

pub fn parse_note_section(text: &str, file: &str) -> Result<Vec<Note>> {
    if !text.starts_with("## Notes\n") && !text.starts_with("## Notes\r\n") {
        return Err(perr(file, "archive must begin with ## Notes"));
    }
    let (body, refs, entries, notes) = split_body(text, file, 1)?;
    if !body.is_empty() || !refs.is_empty() || !entries.is_empty() {
        return Err(perr(file, "archive may contain only its note section"));
    }
    validate_notes(&notes).map_err(|error| perr(file, error.to_string()))?;
    Ok(notes)
}

fn parse_note_line(line: &str) -> Option<Note> {
    let rest = line.strip_prefix("- ")?;
    let (at, rest) = rest.split_once(" (")?;
    let (by, text) = rest.split_once("): ")?;
    crate::time::parse(at).ok()?;
    if by.is_empty() || text.is_empty() {
        return None;
    }
    Some(Note {
        at: at.into(),
        by: by.into(),
        text: text.into(),
        provenance: None,
        occurrence: NoteOccurrence::default(),
    })
}

/// The five keys a `provenance:` continuation may hold, in serialization order.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ContinuationKeys {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    harness_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    harness_session_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    root_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin_session: Option<String>,
}

impl ContinuationKeys {
    fn of(note: &Note) -> Self {
        Self {
            harness_session: note.provenance.as_ref().map(|p| p.harness_session.clone()),
            harness_session_source: note
                .provenance
                .as_ref()
                .map(|p| p.harness_session_source.clone()),
            root_session: note.occurrence.root_session.clone(),
            origin: note.occurrence.origin.map(|o| o.as_str().into()),
            origin_session: note.occurrence.origin_session.clone(),
        }
    }

    fn split(self) -> std::result::Result<(Option<HarnessProvenance>, NoteOccurrence), String> {
        let provenance = match (self.harness_session, self.harness_session_source) {
            (Some(harness_session), Some(harness_session_source)) => Some(HarnessProvenance {
                harness_session,
                harness_session_source,
            }),
            (None, None) => None,
            _ => return Err("harness_session and harness_session_source go together".into()),
        };
        let origin = self
            .origin
            .as_deref()
            .map(Origin::parse)
            .transpose()
            .map_err(|e| e.to_string())?;
        let occurrence = NoteOccurrence {
            root_session: self.root_session,
            origin,
            origin_session: self.origin_session,
        };
        if provenance.is_none() && occurrence.is_empty() {
            return Err("empty provenance object".into());
        }
        validate_note_keys(provenance.as_ref(), &occurrence)?;
        Ok((provenance, occurrence))
    }
}

fn validate_note_keys(
    provenance: Option<&HarnessProvenance>,
    occurrence: &NoteOccurrence,
) -> std::result::Result<(), String> {
    if let Some(provenance) = provenance {
        crate::provenance::validate(provenance)?;
    }
    if let Some(key) = &occurrence.origin_session {
        crate::provenance::validate_session_key(key)?;
    }
    if let Some(key) = &occurrence.root_session {
        crate::provenance::validate_session_key(key)?;
        let codex_pair = provenance.is_some_and(|p| p.harness_session_source == "CODEX_THREAD_ID");
        if !key.starts_with("codex:") || !codex_pair {
            return Err(
                "root_session is a codex: key and needs a harness pair whose source is CODEX_THREAD_ID"
                    .into(),
            );
        }
    }
    Ok(())
}

pub fn validate_body(body: &str) -> Result<()> {
    validate_body_for_format(body, 1)
}

pub fn validate_body_for_format(body: &str, format: u8) -> Result<()> {
    if let Some(delimiter) = body.lines().find(|line| {
        matches!(*line, NOTES_DELIMITER | REFS_DELIMITER)
            || (format >= 2 && *line == ENTRIES_DELIMITER)
    }) {
        Err(Error::Validation(format!(
            "body contains reserved {delimiter} delimiter"
        )))
    } else {
        Ok(())
    }
}
pub fn validate_note_text(text: &str) -> Result<()> {
    validate_line("note text", text)
}
/// The text a new note stores: the input, checked whole for line breaks, without its
/// trailing spaces and tabs. Leading and inner whitespace stay; text that is only
/// whitespace is an error.
pub fn normalize_note_text(text: &str) -> Result<&str> {
    validate_note_text(text)?;
    let trimmed = text.trim_end_matches([' ', '\t']);
    if trimmed.is_empty() {
        return Err(Error::Validation("note text must not be blank".into()));
    }
    Ok(trimmed)
}
pub fn validate_line(field: &str, s: &str) -> Result<()> {
    if s.is_empty() {
        return Err(Error::Validation(format!("{field} must not be empty")));
    }
    if s.contains(['\n', '\r']) {
        return Err(Error::Validation(format!("{field} must be a single line")));
    }
    Ok(())
}

pub(crate) const TLDR_MISSING: &str = "Supply --tldr with a one-line description";

pub(crate) fn validate_title_width(title: &str) -> Result<()> {
    let cells = crate::ellipsis::display_cells(title);
    if cells > 48 {
        return Err(Error::TitleTooLong(format!(
            "Title uses {cells} display cells (maximum 48). Shorten it and use --long-title for the full wording and --tldr for a one-line description."
        )));
    }
    Ok(())
}

pub fn validate_owner(o: &str) -> Result<()> {
    validate_line("owner", o)?;
    if !o
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "._/@+-".contains(c))
    {
        return Err(Error::Validation(format!(
            "owner {o:?} has invalid characters"
        )));
    }
    Ok(())
}
pub fn valid_doc_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    matches!(bytes.next(), Some(b'a'..=b'z'))
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// Colons in the first segment reserve external references; later colons are path data.
pub fn external_doc(value: &str) -> Result<Option<(&str, &str)>> {
    if !value.split('/').next().unwrap_or_default().contains(':') {
        return Ok(None);
    }
    let (scheme, rest) = value
        .split_once(':')
        .expect("first segment contains a colon");
    if !valid_doc_scheme(scheme) || rest.is_empty() || value.contains(['\n', '\r', '\0']) {
        return Err(Error::Validation(format!(
            "document {value:?} must be <scheme>:<nonempty reference>, with scheme [a-z][a-z0-9-]*"
        )));
    }
    Ok(Some((scheme, rest)))
}

pub fn normalized_rel(rel: &str) -> bool {
    rel.split('/')
        .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Local document links are normalized `.md` paths; external links have an opaque remainder.
pub fn validate_doc_shape(kind: &str, rel: &str) -> Result<()> {
    validate_line(kind, rel)?;
    if external_doc(rel)?.is_some() {
        return Ok(());
    }
    if !normalized_rel(rel) || !rel.ends_with(".md") {
        return Err(Error::Validation(format!(
            "{kind} {rel:?} must be a normalized repo-relative .md path"
        )));
    }
    Ok(())
}

pub fn validate_doc_path(kind: &str, dirs: &[String], rel: &str) -> Result<()> {
    validate_doc_shape(kind, rel)?;
    if external_doc(rel)?.is_some() {
        return Ok(());
    }
    let under_root = dirs.iter().any(|dir| {
        rel.strip_prefix(dir.as_str())
            .is_some_and(|rest| rest.starts_with('/'))
    });
    if !under_root {
        return Err(Error::Validation(format!(
            "{kind} {rel:?} must be under {}/{}",
            dirs.join("/ or "),
            roots_hint(kind)
        )));
    }
    Ok(())
}

/// Appended to a rejection that lists a kind's roots: where those roots come from, so a
/// project keeping documents elsewhere learns it can say so instead of moving them.
pub fn roots_hint(kind: &str) -> String {
    format!(
        " ({kind}_dirs in {} sets these roots)",
        crate::repo::CONFIG_REL
    )
}

pub fn validate_task(t: &Task) -> Result<()> {
    TaskId::parse(&t.id.to_string())?;
    for dependency in t
        .depends
        .iter()
        .chain(&t.wake_on)
        .chain(&t.related)
        .chain(&t.follows)
        .chain(&t.pieces)
    {
        TaskId::parse(&dependency.to_string())?;
    }
    validate_line("title", &t.title)?;
    if let Some(long_title) = &t.long_title {
        validate_line("long_title", long_title)?;
    }
    if let Some(tldr) = &t.tldr {
        validate_line("tldr", tldr)?;
        let cells = crate::ellipsis::display_cells(tldr);
        if cells > TLDR_MAX_CELLS {
            return Err(Error::Validation(format!(
                "tldr must be at most {TLDR_MAX_CELLS} display cells, got {cells}"
            )));
        }
    }
    if t.priority > 4 {
        return Err(Error::Validation("priority must be 0-4".into()));
    }
    crate::time::parse(&t.created)?;
    crate::time::parse(&t.updated)?;
    if let Some(started) = &t.started {
        crate::time::parse(started)?;
    }
    if let Some(completed) = &t.completed {
        crate::time::parse(completed)?;
    }
    if let Some(reviewed_at) = &t.reviewed_at {
        crate::time::parse(reviewed_at)?;
    }
    if let Some(closed) = &t.closed {
        crate::time::parse(closed)?;
    }
    match (t.every, &t.last_done) {
        (None, Some(_)) => {
            return Err(Error::Validation(
                "last_done requires every; clearing a cadence clears its anchor".into(),
            ));
        }
        (Some(every), Some(anchor)) => {
            let parsed = crate::time::parse(anchor)?;
            if crate::periodic::add(parsed, every).is_none() {
                return Err(Error::Validation(format!(
                    "last_done {anchor} plus every {every} is not a representable timestamp"
                )));
            }
        }
        _ => {}
    }
    if t.step.is_some() && t.plan.is_none() {
        return Err(Error::Validation("step requires plan".into()));
    }
    if let Some(s) = &t.spec {
        validate_doc_shape("spec", s)?;
    }
    if let Some(p) = &t.plan {
        validate_doc_shape("plan", p)?;
    }
    if let Some(st) = &t.step {
        validate_line("step", st)?;
    }
    if let Some(o) = &t.owner {
        validate_owner(o)?;
    }
    for tag in &t.tags {
        validate_line("tag", tag)?;
    }
    for need in &t.needs {
        crate::needs::validate_name(need)?;
    }
    if let Some(source) = &t.source {
        validate_line("source", source)?;
    }
    if let Some(model) = &t.model {
        validate_line("model", model)?;
    }
    if let Some(agent) = &t.agent {
        validate_line("agent", agent)?;
    }
    if t.depends.contains(&t.id) {
        return Err(Error::Validation("task cannot depend on itself".into()));
    }
    if t.format >= 2 && t.awaiting_user {
        return Err(Error::Validation(
            "format 2 records cannot carry awaiting_user; human waiting is derived from open decisions"
                .into(),
        ));
    }
    validate_body_for_format(&t.body, t.format)?;
    crate::entries::validate_entries(t.format, &t.open_decisions, &t.entries)?;
    let mut handles = std::collections::HashSet::new();
    for entry in &t.refs {
        crate::refs::validate_entry(entry)?;
        if !handles.insert(&entry.handle) {
            return Err(Error::Validation(format!(
                "duplicate reference handle {}",
                entry.handle
            )));
        }
    }
    validate_notes(&t.notes)?;
    crate::tombstone::validate(t)?;
    Ok(())
}

pub fn serialize_physical(record: &PhysicalTask) -> String {
    let t = &record.metadata;
    let s = |v: &str| Value::Scalar(v.to_string());
    let mut pairs = Vec::new();
    if t.format >= 2 {
        pairs.push(("format".into(), Value::Raw(t.format.to_string())));
    }
    pairs.extend([
        ("id".into(), s(&t.id.to_string())),
        ("title".into(), s(&t.title)),
    ]);
    if let Some(long_title) = &t.long_title {
        pairs.push(("long_title".into(), s(long_title)));
    }
    if let Some(tldr) = &t.tldr {
        pairs.push(("tldr".into(), s(tldr)));
    }
    pairs.extend([
        ("status".into(), s(t.status.as_str())),
        ("priority".into(), Value::Raw(t.priority.to_string())),
    ]);
    if let Some(z) = t.size {
        pairs.push(("size".into(), s(z.as_str())));
    }
    if let Some(level) = t.complexity {
        pairs.push(("complexity".into(), s(level.as_str())));
    }
    if let Some(process) = t.process {
        pairs.push(("process".into(), s(process.as_str())));
    }
    // Raw, not Scalar: needs_quotes quotes the literal `true`, which would write
    // `parallel: "true"` — readable back, but out of step with every other scalar.
    if t.parallel {
        pairs.push(("parallel".into(), Value::Raw("true".into())));
    }
    // Raw for the same reason as `parallel`: a quoted `"true"` would read back but sit
    // out of step with every other scalar.
    if t.lane {
        pairs.push(("lane".into(), Value::Raw("true".into())));
    }
    // Raw for the same reason as `parallel`.
    if t.reviewed {
        pairs.push(("reviewed".into(), Value::Raw("true".into())));
    }
    // Raw for the same reason as `parallel`.
    if t.format < 2 && t.awaiting_user {
        pairs.push(("awaiting_user".into(), Value::Raw("true".into())));
    }
    if t.format >= 2 && !t.open_decisions.is_empty() {
        pairs.push((
            "open_decisions".into(),
            Value::List(t.open_decisions.clone()),
        ));
    }
    if let Some(reviewed_at) = &t.reviewed_at {
        pairs.push(("reviewed_at".into(), Value::Raw(reviewed_at.clone())));
    }
    if !t.needs.is_empty() {
        pairs.push(("needs".into(), Value::List(t.needs.clone())));
    }
    if let Some(every) = t.every {
        pairs.push(("every".into(), s(&every.to_string())));
    }
    if let Some(defer) = t.defer {
        pairs.push(("defer".into(), Value::Raw(defer.to_string())));
    }
    if !t.wake_on.is_empty() {
        pairs.push((
            "wake_on".into(),
            Value::List(t.wake_on.iter().map(ToString::to_string).collect()),
        ));
    }
    if let Some(o) = &t.owner {
        pairs.push(("owner".into(), s(o)));
    }
    pairs.extend([
        (String::from("created"), Value::Raw(t.created.clone())),
        (String::from("updated"), Value::Raw(t.updated.clone())),
    ]);
    if let Some(started) = &t.started {
        pairs.push((String::from("started"), Value::Raw(started.clone())));
    }
    if let Some(completed) = &t.completed {
        pairs.push((String::from("completed"), Value::Raw(completed.clone())));
    }
    if let Some(closed) = &t.closed {
        pairs.push((String::from("closed"), Value::Raw(closed.clone())));
    }
    if let Some(last_done) = &t.last_done {
        pairs.push((String::from("last_done"), Value::Raw(last_done.clone())));
    }
    pairs.push((
        String::from("depends"),
        Value::List(t.depends.iter().map(ToString::to_string).collect()),
    ));
    if !t.related.is_empty() {
        pairs.push((
            "related".into(),
            Value::List(t.related.iter().map(ToString::to_string).collect()),
        ));
    }
    if !t.follows.is_empty() {
        pairs.push((
            "follows".into(),
            Value::List(t.follows.iter().map(ToString::to_string).collect()),
        ));
    }
    if !t.pieces.is_empty() {
        pairs.push((
            "pieces".into(),
            Value::List(t.pieces.iter().map(ToString::to_string).collect()),
        ));
    }
    if let Some(parent) = &t.parent {
        pairs.push(("parent".into(), s(&parent.to_string())));
    }
    pairs.push((String::from("tags"), Value::List(t.tags.clone())));
    if let Some(v) = &t.source {
        pairs.push(("source".into(), s(v)));
    }
    if let Some(v) = &t.model {
        pairs.push(("model".into(), s(v)));
    }
    if let Some(v) = &t.agent {
        pairs.push(("agent".into(), s(v)));
    }
    if let Some(v) = t.origin {
        pairs.push(("origin".into(), s(v.as_str())));
    }
    if let Some(v) = &t.spec {
        pairs.push(("spec".into(), s(v)));
    }
    if let Some(v) = &t.plan {
        pairs.push(("plan".into(), s(v)));
    }
    if let Some(v) = &t.step {
        pairs.push(("step".into(), s(v)));
    }
    if let Some(id) = &t.moved_to {
        pairs.push(("moved_to".into(), s(&id.to_string())));
    }
    if let Some(id) = &t.moved_from {
        pairs.push(("moved_from".into(), s(&id.to_string())));
    }
    if !record.archives.is_empty() {
        pairs.push((
            "note_archives".into(),
            Value::List(record.archives.iter().map(ToString::to_string).collect()),
        ));
    }
    let mut out = String::from("---\n");
    out.push_str(&frontmatter::serialize(&pairs));
    out.push_str("---\n");
    let body = t.body.trim_end();
    if !body.is_empty() {
        out.push('\n');
        out.push_str(body);
        out.push('\n');
    }
    if !t.refs.is_empty() {
        out.push('\n');
        out.push_str(REFS_DELIMITER);
        out.push_str("\n\n");
        for entry in &t.refs {
            out.push_str("- ");
            out.push_str(&crate::refs::render_entry(entry));
            out.push('\n');
        }
    }
    if t.format >= 2 && !t.entries.is_empty() {
        out.push('\n');
        out.push_str(ENTRIES_DELIMITER);
        out.push_str("\n\n");
        for entry in &t.entries {
            out.push_str(&crate::entries::serialize_entry_line(entry));
            out.push('\n');
        }
    }
    if !record.inline_notes.is_empty() {
        out.push('\n');
        out.push_str(NOTES_DELIMITER);
        out.push_str("\n\n");
        for n in &record.inline_notes {
            out.push_str(&format!("- {} ({}): {}\n", n.at, n.by, n.text));
            if n.provenance.is_some() || !n.occurrence.is_empty() {
                out.push_str("  provenance: ");
                out.push_str(
                    &serde_json::to_string(&ContinuationKeys::of(n))
                        .expect("optional strings and an enum serialize as JSON"),
                );
                out.push('\n');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;
    const WITH_REFS: &str = "---\nid: sci-4f2a9c\ntitle: T\nstatus: todo\npriority: 2\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: []\ntags: []\n---\n\nSee [ref:brief].\n\n## References\n\n- brief (input, required): docs/notes/b.md — the brief\n- out (output): \"docs/a b.md\"\n\n## Notes\n\n- 2026-08-29T15:10:44Z (keith): started\n";

    #[test]
    fn the_references_section_round_trips_between_body_and_notes() {
        let task = crate::history::fixture(WITH_REFS, "t.md").unwrap();
        assert_eq!(task.body, "See [ref:brief].");
        assert_eq!(task.refs.len(), 2);
        assert_eq!(task.refs[1].reference, "docs/a b.md");
        assert_eq!(task.notes.len(), 1);
        assert_eq!(crate::history::fixture_text(&task), WITH_REFS);
    }

    #[test]
    fn references_serialize_decoded_values_and_omit_absent_fields() {
        let mut task = crate::history::fixture(WITH_REFS, "t.md").unwrap();
        let json = serde_json::to_value(&task).unwrap();
        assert_eq!(
            json["refs"],
            serde_json::json!([
                {"handle": "brief", "relation": "input", "required": true,
                 "reference": "docs/notes/b.md", "description": "the brief"},
                {"handle": "out", "relation": "output", "required": false,
                 "reference": "docs/a b.md"}
            ])
        );
        task.refs.clear();
        assert!(serde_json::to_value(&task).unwrap().get("refs").is_none());
    }

    #[test]
    fn references_need_neither_a_body_nor_notes_and_do_not_audit_duplicate_targets() {
        let text = format!(
            "{MINIMAL}\n## References\n\n- first (context): missing.md\n- second (input): missing.md\n"
        );
        let task = crate::history::fixture(&text, "t.md").unwrap();
        assert!(task.body.is_empty());
        assert!(task.notes.is_empty());
        assert_eq!(crate::history::fixture_text(&task), text);
        assert_eq!(
            crate::history::fixture_text(
                &crate::history::fixture(&format!("{MINIMAL}\n## References\n"), "t.md").unwrap()
            ),
            MINIMAL
        );
    }

    #[test]
    fn no_section_is_written_without_entries() {
        let task = crate::history::fixture(FULL, "t.md").unwrap();
        assert_eq!(crate::history::fixture_text(&task), FULL);
        assert!(!crate::history::fixture_text(&task).contains(REFS_DELIMITER));
    }

    #[test]
    fn a_misplaced_or_repeated_section_is_a_parse_error() {
        let notes_at = WITH_REFS.find("## Notes").unwrap();
        let cases = [
            (
                WITH_REFS.replacen("## Notes", "## References\n\n## Notes", 1),
                "second ## References heading",
            ),
            (
                format!("{}\n## References\n", WITH_REFS),
                "## References after ## Notes",
            ),
            (
                format!(
                    "{}not an entry\n\n{}",
                    &WITH_REFS[..notes_at],
                    &WITH_REFS[notes_at..]
                ),
                "malformed reference line",
            ),
            (
                WITH_REFS.replacen("- out (output)", "- brief (output)", 1),
                "duplicate reference handle brief",
            ),
        ];
        for (text, needle) in cases {
            let error = crate::history::fixture(&text, "t.md")
                .unwrap_err()
                .to_string();
            assert!(error.contains(needle), "{needle}: {error}");
        }
    }

    #[test]
    fn the_body_refuses_the_references_heading() {
        let error = validate_body("x\n## References\n").unwrap_err().to_string();
        assert!(error.contains("## References"), "{error}");
    }

    #[test]
    fn citation_text_in_the_body_never_fails_a_read() {
        let text = WITH_REFS.replacen("See [ref:brief].", "See [ref:gone] and [ref:Bad].", 1);
        assert!(crate::history::fixture(&text, "t.md").is_ok());
    }

    const MINIMAL: &str = "---\nid: sci-000001\ntitle: Tiny\nstatus: idea\npriority: 2\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: []\ntags: []\n---\n";
    const FULL: &str = "---\nid: sci-4f2a9c\ntitle: Bank the holdings ledger\nstatus: todo\npriority: 2\nsize: m\nowner: keith\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: [sci-91be03, fam-0c3d7e]\ntags: [world-index, cut-12]\nspec: docs/specs/2026-08-24-holdings-design.md\nplan: docs/plans/2026-08-24-holdings.md\nstep: \"Task 3: emit the ledger row\"\n---\n\nFree-form body.\n\nSecond paragraph.\n\n## Notes\n\n- 2026-08-29T15:10:44Z (keith): started; the spec's §4 assumption no longer holds.\n- 2026-08-29T16:41:02Z (slice-12): split the emitter into sci-a7d1e2.\n";
    #[test]
    fn full_roundtrip() {
        let t = crate::history::fixture(FULL, "x").unwrap();
        assert_eq!(t.title, "Bank the holdings ledger");
        assert_eq!(t.size, Some(Size::M));
        assert_eq!(t.depends.len(), 2);
        assert_eq!(t.step.as_deref(), Some("Task 3: emit the ledger row"));
        assert_eq!(t.body, "Free-form body.\n\nSecond paragraph.");
        assert_eq!(t.notes.len(), 2);
        assert_eq!(crate::history::fixture_text(&t), FULL);
    }
    #[test]
    fn minimal_roundtrip() {
        let t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert_eq!(t.body, "");
        assert!(t.notes.is_empty());
        assert_eq!(crate::history::fixture_text(&t), MINIMAL);
    }

    #[test]
    fn moved_record_round_trips_with_its_pointer() {
        let text = "---\nid: dots-00000a\ntitle: T\nstatus: moved\npriority: 2\n\
    created: 2026-10-01T00:00:00Z\nupdated: 2026-10-02T00:00:00Z\ndepends: []\ntags: []\n\
    moved_to: wali-00000b\n---\n";
        let task = crate::history::fixture(text, "tasks/dots-00000a.md").unwrap();
        assert_eq!(task.status, Status::Moved);
        assert_eq!(task.moved_to.as_ref().unwrap().to_string(), "wali-00000b");
        assert_eq!(crate::history::fixture_text(&task), text);
    }

    #[test]
    fn destination_round_trips_moved_from() {
        let text = "---\nid: wali-00000b\ntitle: T\nstatus: todo\npriority: 2\n\
    created: 2026-10-01T00:00:00Z\nupdated: 2026-10-02T00:00:00Z\ndepends: []\ntags: []\n\
    moved_from: dots-00000a\n---\n";
        let task = crate::history::fixture(text, "tasks/wali-00000b.md").unwrap();
        assert_eq!(task.moved_from.as_ref().unwrap().to_string(), "dots-00000a");
        assert_eq!(crate::history::fixture_text(&task), text);
    }

    #[test]
    fn pointer_fields_are_validated() {
        let base = |status: &str, extra: &str| {
            format!(
                "---\nid: dots-00000a\ntitle: T\nstatus: {status}\npriority: 2\n\
    created: 2026-10-01T00:00:00Z\nupdated: 2026-10-02T00:00:00Z\ndepends: []\ntags: []\n{extra}---\n"
            )
        };
        for (status, extra, why) in [
            ("moved", "", "moved without moved_to"),
            (
                "todo",
                "moved_to: wali-00000b\n",
                "moved_to on a live record",
            ),
            (
                "moved",
                "moved_to: dots-00000b\n",
                "moved_to in the same project",
            ),
        ] {
            assert!(
                crate::history::fixture(&base(status, extra), "tasks/dots-00000a.md").is_err(),
                "{why} must not parse"
            );
        }
    }

    #[test]
    fn provenance_continuation_roundtrips_and_flattens_without_changing_old_notes() {
        let metadata = r#"  provenance: {"harness_session":"codex:opaque : \"id\" \\ tail","harness_session_source":"CODEX_SESSION_ID"}"#;
        let text = format!("{FULL}{metadata}\n");
        let task = crate::history::fixture(&text, "provenance").unwrap();
        let json = serde_json::to_value(&task.notes).unwrap();
        assert!(json[0].get("harness_session").is_none());
        assert!(json[0].get("harness_session_source").is_none());
        assert!(json[1].get("provenance").is_none());
        assert_eq!(json[1]["harness_session"], "codex:opaque : \"id\" \\ tail");
        assert_eq!(json[1]["harness_session_source"], "CODEX_SESSION_ID");
        assert_eq!(json[1]["at"], "2026-08-29T16:41:02Z");
        assert_eq!(json[1]["by"], "slice-12");
        assert_eq!(json[1]["text"], "split the emitter into sci-a7d1e2.");
        assert_eq!(crate::history::fixture_text(&task), text);
        assert_eq!(
            crate::history::fixture(&crate::history::fixture_text(&task), "again").unwrap(),
            task
        );
        let plain = format!("{FULL}- 2026-08-29T17:00:00Z (keith): provenance: just text\n");
        assert_eq!(
            crate::history::fixture_text(&crate::history::fixture(&plain, "plain").unwrap()),
            plain
        );
    }

    #[test]
    fn provenance_rejects_malformed_or_unattached_metadata() {
        for json in [
            "not json",
            "{}",
            "null",
            "[]",
            r#"["codex:a","CODEX_SESSION_ID"]"#,
            r#"{"harness_session":"codex:a"}"#,
            r#"{"harness_session":null,"harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":1,"harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":"codex:a","harness_session_source":null}"#,
            r#"{"harness_session":"codex:a","harness_session_source":1}"#,
            r#"{"harness_session":"codex:a","harness_session_source":"CODEX_SESSION_ID","extra":true}"#,
            r#"{"harness_session":"codex:a","harness_session":"codex:b","harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":"codex:a","harness_session_source":"CODEX_SESSION_ID","harness_session_source":"CODEX_THREAD_ID"}"#,
            r#"{"harness_session":"codex:","harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":"other:a","harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":"claude-code:a","harness_session_source":"CODEX_SESSION_ID"}"#,
            r#"{"harness_session":"codex:a","harness_session_source":"TASKS_SESSION"}"#,
            r#"{"harness_session":"codex:a\nb","harness_session_source":"CODEX_SESSION_ID"}"#,
        ] {
            assert!(
                crate::history::fixture(&format!("{FULL}  provenance: {json}\n"), "bad").is_err(),
                "{json}"
            );
        }
        let metadata = "  provenance: {\"harness_session\":\"codex:a\",\"harness_session_source\":\"CODEX_THREAD_ID\"}\n";
        assert!(
            crate::history::fixture(&format!("{MINIMAL}\n## Notes\n\n{metadata}"), "orphan")
                .is_err()
        );
        assert!(
            crate::history::fixture(&format!("{FULL}{metadata}{metadata}"), "duplicate").is_err()
        );
    }

    #[test]
    fn process_round_trips_and_rejects_invalid_values() {
        assert_eq!(
            crate::history::fixture_text(&crate::history::fixture(MINIMAL, "x").unwrap()),
            MINIMAL
        );
        for process in ["direct", "planned"] {
            let text = MINIMAL.replace(
                "priority: 2\n",
                &format!("priority: 2\nprocess: {process}\n"),
            );
            assert_eq!(
                crate::history::fixture_text(&crate::history::fixture(&text, "x").unwrap()),
                text
            );
        }
        for process in ["auto", "Direct", "\"\"", "[direct]"] {
            let text = MINIMAL.replace(
                "priority: 2\n",
                &format!("priority: 2\nprocess: {process}\n"),
            );
            assert!(crate::history::fixture(&text, "x").is_err());
        }
    }

    #[test]
    fn occurrence_keys_roundtrip_in_fixed_order() {
        let line = r#"  provenance: {"harness_session":"codex:w","harness_session_source":"CODEX_THREAD_ID","root_session":"codex:r","origin":"mixed","origin_session":"claude-code:old"}"#;
        let text = format!("{FULL}- 2026-10-25T12:00:00Z (add): created\n{line}\n");
        let task = crate::history::fixture(&text, "t").unwrap();
        assert_eq!(
            task.notes.last().unwrap().occurrence.origin,
            Some(Origin::Mixed)
        );
        assert_eq!(crate::history::fixture_text(&task), text);
    }

    #[test]
    fn occurrence_keys_may_stand_without_the_pair() {
        let text = format!(
            "{FULL}- 2026-10-25T12:00:00Z (add): created\n  provenance: {{\"origin\":\"user\"}}\n"
        );
        let task = crate::history::fixture(&text, "t").unwrap();
        assert!(task.notes.last().unwrap().provenance.is_none());
        assert_eq!(crate::history::fixture_text(&task), text);
    }

    #[test]
    fn occurrence_keys_reject_bad_forms() {
        for (json, expected) in [
            (r#"{"origin":"maybe"}"#, "unknown origin"),
            (r#"{"origin_session":"slack:abc"}"#, "session key"),
            (r#"{"origin_session":"codex:"}"#, "session key"),
            (
                r#"{"root_session":"codex:r"}"#,
                "root_session is a codex: key and needs a harness pair whose source is CODEX_THREAD_ID",
            ),
            (
                r#"{"harness_session":"claude-code:a","harness_session_source":"CLAUDE_CODE_SESSION_ID","root_session":"codex:r"}"#,
                "root_session is a codex: key and needs a harness pair whose source is CODEX_THREAD_ID",
            ),
            (
                r#"{"harness_session":"codex:w","harness_session_source":"CODEX_THREAD_ID","root_session":"claude-code:r"}"#,
                "root_session is a codex: key and needs a harness pair whose source is CODEX_THREAD_ID",
            ),
            (
                r#"{"harness_session":"codex:w"}"#,
                "harness_session and harness_session_source go together",
            ),
            (r#"{"surprise":1}"#, "unknown field"),
        ] {
            let text =
                format!("{FULL}- 2026-10-25T12:00:00Z (add): created\n  provenance: {json}\n");
            let error = crate::history::fixture(&text, "t").unwrap_err().to_string();
            assert!(error.contains(expected), "{json}: {error}");
        }

        let base = crate::history::fixture(FULL, "t").unwrap();
        for (occurrence, expected) in [
            (
                NoteOccurrence {
                    root_session: None,
                    origin: None,
                    origin_session: Some("slack:abc".into()),
                },
                "session key",
            ),
            (
                NoteOccurrence {
                    root_session: Some("codex:r".into()),
                    origin: None,
                    origin_session: None,
                },
                "root_session is a codex: key",
            ),
        ] {
            let mut bad = base.clone();
            bad.notes[0].occurrence = occurrence;
            let error = validate_task(&bad).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn a_second_continuation_is_refused_even_without_a_pair() {
        let text = format!(
            "{FULL}- 2026-10-25T12:00:00Z (add): created\n  provenance: {{\"origin\":\"user\"}}\n  provenance: {{\"origin\":\"agent\"}}\n"
        );
        let error = crate::history::fixture(&text, "t").unwrap_err().to_string();
        assert!(error.contains("duplicate provenance line"), "{error}");
    }

    #[test]
    fn origin_frontmatter_roundtrips_after_agent_and_rejects_unknown_values() {
        let text = MINIMAL.replace("tags: []\n", "tags: []\nagent: codex/gpt-6\norigin: user\n");
        let task = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(task.origin, Some(Origin::User));
        assert_eq!(crate::history::fixture_text(&task), text);
        let json = serde_json::to_string(&task).unwrap();
        assert!(
            json.contains(r#""agent":"codex/gpt-6","origin":"user""#),
            "{json}"
        );
        let with_notes = crate::history::fixture(FULL, "x").unwrap();
        let note_json = serde_json::to_string(&with_notes.notes[0]).unwrap();
        for key in ["root_session", "origin", "origin_session"] {
            assert!(!note_json.contains(key), "{note_json}");
        }
        let bad = MINIMAL.replace("tags: []\n", "tags: []\norigin: someone\n");
        let error = crate::history::fixture(&bad, "x").unwrap_err().to_string();
        assert!(error.contains("unknown origin"), "{error}");
    }

    #[test]
    fn origin_combine_follows_the_rule() {
        assert_eq!(Origin::User.combine(Origin::User), Origin::User);
        assert_eq!(Origin::Agent.combine(Origin::Mixed), Origin::Mixed);
        assert_eq!(Origin::User.combine(Origin::Agent), Origin::Mixed);
    }

    #[test]
    fn agent_round_trips_after_model_and_rejects_multi_line() {
        let text = MINIMAL.replace(
            "tags: []\n",
            "tags: []\nsource: mind6-1\nmodel: claude-opus-5\nagent: codex/gpt-6\n",
        );
        let task = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(task.agent.as_deref(), Some("codex/gpt-6"));
        assert_eq!(crate::history::fixture_text(&task), text);

        let mut bad = task.clone();
        bad.agent = Some("a\nb".into());
        assert!(validate_task(&bad).is_err());
    }

    #[test]
    fn complexity_round_trips_after_size_and_rejects_unknown_levels() {
        let text = MINIMAL.replace("priority: 2\n", "priority: 2\nsize: m\ncomplexity: mid\n");
        // Through the allowlist first: an unlisted key is rejected before any field parses.
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.complexity, Some(Complexity::Mid));
        assert_eq!(crate::history::fixture_text(&t), text);
        let bad = MINIMAL.replace("priority: 2\n", "priority: 2\ncomplexity: medium\n");
        let error = crate::history::fixture(&bad, "x").unwrap_err().to_string();
        assert!(error.contains("low, mid, high"), "{error}");
    }

    #[test]
    fn cadence_round_trips_in_its_field_positions() {
        let mut task = crate::history::fixture(FULL, "f").unwrap();
        task.every = Some(crate::periodic::Interval::parse("2w").unwrap());
        task.last_done = Some("2026-09-01T08:00:00Z".into());
        let text = crate::history::fixture_text(&task);
        assert!(
            text.contains("size: m\nevery: 2w\n"),
            "every follows the shape fields: {text}"
        );
        assert!(
            text.contains("updated: 2026-08-29T14:02:11Z\nlast_done: 2026-09-01T08:00:00Z\n"),
            "last_done follows updated: {text}"
        );
        let back = crate::history::fixture(&text, "f").unwrap();
        assert_eq!(back.every, task.every);
        assert_eq!(back.last_done, task.last_done);
    }

    #[test]
    fn cadence_is_omitted_when_absent() {
        let task = crate::history::fixture(FULL, "f").unwrap();
        assert_eq!(task.every, None);
        assert_eq!(task.last_done, None);
        let text = crate::history::fixture_text(&task);
        assert!(
            !text.contains("every:") && !text.contains("last_done:"),
            "{text}"
        );
    }

    #[test]
    fn rejects_a_bad_cadence_and_a_bare_anchor() {
        let with = |line: &str| FULL.replace("size: m\n", &format!("size: m\n{line}\n"));
        assert!(crate::history::fixture(&with("every: 30m"), "f").is_err());
        assert!(crate::history::fixture(&with("every: 0d"), "f").is_err());
        assert!(crate::history::fixture(&with("last_done: 2026-09-01T08:00:00Z"), "f").is_err());
        assert!(crate::history::fixture(&with("every: 30d\nlast_done: nonsense"), "f").is_err());
        assert!(
            crate::history::fixture(&with("every: 1d\nlast_done: 9999-12-31T00:00:00Z"), "f")
                .is_err()
        );
    }

    #[test]
    fn defer_round_trips_after_every_and_is_omitted_when_absent() {
        let mut task = crate::history::fixture(FULL, "f").unwrap();
        assert_eq!(task.defer, None);
        assert!(!crate::history::fixture_text(&task).contains("defer:"));
        task.defer = Some(crate::defer::Defer::parse("2026-11-10").unwrap());
        let text = crate::history::fixture_text(&task);
        assert!(
            text.contains("size: m\ndefer: 2026-11-10\n"),
            "defer follows the shape fields: {text}"
        );
        let back = crate::history::fixture(&text, "f").unwrap();
        assert_eq!(back.defer, task.defer);
    }

    #[test]
    fn defer_shape_parses_independently_of_cadence_status() {
        let with = |line: &str| FULL.replace("size: m\n", &format!("size: m\n{line}\n"));
        let t = crate::history::fixture(&with("defer: 2026-11-10"), "f").unwrap();
        assert_eq!(t.defer.unwrap().to_string(), "2026-11-10");
        let t = crate::history::fixture(&with("defer: \"2026-11-10\""), "f").unwrap();
        assert_eq!(t.defer.unwrap().to_string(), "2026-11-10");
        assert!(crate::history::fixture(&with("defer: 2026-11-10T00:00:00Z"), "f").is_err());
        assert!(crate::history::fixture(&with("defer: soon"), "f").is_err());
        let task = crate::history::fixture(&with("every: 30d\ndefer: 2026-11-10"), "f").unwrap();
        let error = crate::defer::validate(&task).unwrap_err().to_string();
        assert!(
            error.contains("defer and every cannot both be set"),
            "{error}"
        );
    }
    #[test]
    fn declared_parent_reads_only_the_relation() {
        let file = "tasks/sci-000001.md";
        let target = TaskId::parse("sci-000002").unwrap();
        for value in ["sci-000002", "\"sci-000002\""] {
            let raw = format!("---\nstatus: broken\nparent: {value}\n---\n");
            assert_eq!(declared_parent(&raw, file).unwrap().as_ref(), Some(&target));
        }
        assert_eq!(
            declared_parent("---\nid: invalid\n---\nparent: sci-000002", file).unwrap(),
            None
        );
        for malformed in [
            "parent: sci-000002",
            "---\nparent: [sci-000002]\n---\n",
            "---\nparent: sci-000002\nparent: sci-000003\n---\n",
        ] {
            assert!(matches!(
                declared_parent(malformed, file),
                Err(Error::Parse { .. })
            ));
        }
    }

    #[test]
    fn declared_parent_reports_late_malformed_header_line() {
        let file = "tasks/sci-000001.md";
        let late_malformed = concat!(
            "---\n",
            "id: sci-000001\n",
            "title: broken\n",
            "status: broken\n",
            "priority: 2\n",
            "created: 2026-11-18T00:00:00Z\n",
            "updated: 2026-11-18T00:00:00Z\n",
            "depends: []\n",
            "tags: []\n",
            "source: notes\n",
            "parent: \"sci-000002\n",
            "---\n",
        );
        assert_eq!(
            declared_parent(late_malformed, file)
                .unwrap_err()
                .to_string(),
            "tasks/sci-000001.md: line 10: unterminated quoted string"
        );
    }

    #[test]
    fn declared_parent_reports_nonadjacent_duplicate_header_line() {
        let file = "tasks/sci-000001.md";
        let nonadjacent_duplicate = concat!(
            "---\n",
            "id: sci-000001\n",
            "status: broken\n",
            "parent: sci-000002\n",
            "priority: 2\n",
            "depends: []\n",
            "tags: []\n",
            "source: notes\n",
            "origin: agent\n",
            "parent: sci-000003\n",
            "---\n",
        );
        assert_eq!(
            declared_parent(nonadjacent_duplicate, file)
                .unwrap_err()
                .to_string(),
            "tasks/sci-000001.md: line 9: duplicate key parent"
        );
    }

    #[test]
    fn parent_roundtrips_after_depends() {
        let with_parent = MINIMAL.replace("depends: []", "depends: []\nparent: sci-000002");
        let t = crate::history::fixture(&with_parent, "x").unwrap();
        assert_eq!(t.parent.as_ref().unwrap().to_string(), "sci-000002");
        assert_eq!(crate::history::fixture_text(&t), with_parent);
        let own = MINIMAL.replace("depends: []", "depends: []\nparent: sci-000001");
        assert!(
            crate::history::fixture(&own, "x").is_ok(),
            "self-parent is a hierarchy rule, not a format rule"
        );
    }
    #[test]
    fn related_roundtrips_after_depends() {
        let with_related = MINIMAL.replace("depends: []", "depends: []\nrelated: [sci-000002]");
        let t = crate::history::fixture(&with_related, "x").unwrap();
        assert_eq!(t.related.len(), 1);
        assert_eq!(t.related[0].to_string(), "sci-000002");
        assert_eq!(crate::history::fixture_text(&t), with_related);
        assert!(
            crate::history::fixture(
                &MINIMAL.replace("depends: []", "depends: []\nrelated: [bad-id]"),
                "x"
            )
            .is_err()
        );
    }
    #[test]
    fn pieces_reader_roundtrips() {
        let with_pieces =
            MINIMAL.replace("depends: []", "depends: [bb-000002]\npieces: [bb-000002]");
        let t = crate::history::fixture(&with_pieces, "x").unwrap();
        assert_eq!(t.pieces.len(), 1);
        assert_eq!(t.pieces[0].to_string(), "bb-000002");
        assert_eq!(crate::history::fixture_text(&t), with_pieces);
        assert!(
            crate::history::fixture(
                &MINIMAL.replace("depends: []", "depends: []\npieces: [bad-id]"),
                "x"
            )
            .is_err()
        );
    }

    #[test]
    fn follows_reader_roundtrips() {
        let with_follows = MINIMAL.replace("depends: []", "depends: []\nfollows: [sci-000002]");
        let t = crate::history::fixture(&with_follows, "x").unwrap();
        assert_eq!(t.follows.len(), 1);
        assert_eq!(t.follows[0].to_string(), "sci-000002");
        assert_eq!(crate::history::fixture_text(&t), with_follows);
        assert!(
            crate::history::fixture(
                &MINIMAL.replace("depends: []", "depends: []\nfollows: [bad-id]"),
                "x"
            )
            .is_err()
        );
    }
    #[test]
    fn rejects_bad_values() {
        assert!(
            crate::history::fixture(&MINIMAL.replace("tags: []", "tags: []\ncolor: red"), "x")
                .is_err()
        );
        assert!(crate::history::fixture(&MINIMAL.replace("priority: 2\n", ""), "x").is_err());
        assert!(
            crate::history::fixture(&MINIMAL.replace("priority: 2", "priority: 7"), "x").is_err()
        );
        assert!(
            crate::history::fixture(&MINIMAL.replace("status: idea", "status: soon"), "x").is_err()
        );
        assert!(
            crate::history::fixture(&MINIMAL.replace("depends: []", "depends: [nope]"), "x")
                .is_err()
        );
        assert!(
            crate::history::fixture(&MINIMAL.replace("tags: []", "tags: []\nstep: only"), "x")
                .is_err()
        );
    }

    #[test]
    fn review_and_close_stamps_round_trip_and_are_omitted_when_unset() {
        let text = "---\nid: sci-000001\ntitle: T\nstatus: idea\npriority: 2\nreviewed: true\n\
                    awaiting_user: true\nreviewed_at: 2026-10-17T09:00:00Z\n\
                    created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                    closed: 2026-10-17T10:00:00Z\ndepends: []\ntags: []\n---\n";
        let task = crate::history::fixture(text, "sci-000001.md").unwrap();
        assert!(task.awaiting_user);
        assert_eq!(task.reviewed_at.as_deref(), Some("2026-10-17T09:00:00Z"));
        assert_eq!(task.closed.as_deref(), Some("2026-10-17T10:00:00Z"));
        let written = crate::history::fixture_text(&task);
        assert!(written.contains("\nawaiting_user: true\n"), "{written}");
        assert!(
            written.contains("\nreviewed_at: 2026-10-17T09:00:00Z\n"),
            "{written}"
        );
        assert!(
            written.contains("\nclosed: 2026-10-17T10:00:00Z\n"),
            "{written}"
        );
        assert_eq!(
            crate::history::fixture(&written, "sci-000001.md").unwrap(),
            task
        );
        let mut cleared = task.clone();
        cleared.awaiting_user = false;
        cleared.reviewed_at = None;
        cleared.closed = None;
        let written = crate::history::fixture_text(&cleared);
        for key in ["awaiting_user", "reviewed_at", "closed"] {
            assert!(
                !written.contains(key),
                "{key} written when unset: {written}"
            );
        }
        assert!(
            crate::history::fixture(&text.replace("2026-10-17T09:00:00Z", "soon"), "f").is_err()
        );
        assert!(
            crate::history::fixture(
                &text.replace("2026-10-17T10:00:00Z", "2026-13-45T00:00:00Z"),
                "f"
            )
            .is_err()
        );
    }

    #[test]
    fn reviewed_is_written_only_when_true_and_round_trips() {
        let text = "---\nid: sci-000001\ntitle: T\nstatus: idea\npriority: 2\nreviewed: true\n\
                    created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                    depends: []\ntags: []\n---\n";
        let task = crate::history::fixture(text, "sci-000001.md").unwrap();
        assert!(task.reviewed);
        assert!(crate::history::fixture_text(&task).contains("\nreviewed: true\n"));
        let mut cleared = task.clone();
        cleared.reviewed = false;
        assert!(!crate::history::fixture_text(&cleared).contains("reviewed"));
        assert!(
            !crate::history::fixture(&crate::history::fixture_text(&cleared), "sci-000001.md")
                .unwrap()
                .reviewed
        );
    }

    #[test]
    fn parsing_accepts_reviewed_on_any_status() {
        // The idea-only rule is the writers' (docs/user-guide.md): a hand-edited record
        // must still parse so `check` can report it and the editor can transition it.
        let text = "---\nid: sci-000001\ntitle: T\nstatus: todo\npriority: 2\nreviewed: true\n\
                    created: 2026-09-09T00:00:00Z\nupdated: 2026-09-09T00:00:00Z\n\
                    depends: []\ntags: []\n---\n";
        let task = crate::history::fixture(text, "sci-000001.md").unwrap();
        assert!(task.reviewed);
        assert!(validate_task(&task).is_ok());
    }

    #[test]
    fn parallel_round_trips_and_is_omitted_when_false() {
        let mut t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert!(!t.parallel, "absent key reads as false");
        assert!(
            !crate::history::fixture_text(&t).contains("parallel"),
            "false is never written"
        );

        t.parallel = true;
        let text = crate::history::fixture_text(&t);
        assert!(
            text.contains("\nparallel: true\n"),
            "emitted unquoted: {text}"
        );
        assert!(crate::history::fixture(&text, "x").unwrap().parallel);
    }

    #[test]
    fn parallel_accepts_both_spellings_and_rejects_anything_else() {
        // frontmatter::parse discards quoting, so the quoted forms are indistinguishable
        // from the bare words by the time parse_physical sees them.
        for (value, expected) in [
            ("true", true),
            ("\"true\"", true),
            ("false", false),
            ("\"false\"", false),
        ] {
            let text = MINIMAL.replace("depends: []", &format!("parallel: {value}\ndepends: []"));
            assert_eq!(
                crate::history::fixture(&text, "x").unwrap().parallel,
                expected,
                "parallel: {value}"
            );
        }
        for bad in ["maybe", "1", "True", "yes"] {
            let text = MINIMAL.replace("depends: []", &format!("parallel: {bad}\ndepends: []"));
            let err = crate::history::fixture(&text, "x").unwrap_err().to_string();
            assert!(
                err.contains("parallel must be true or false"),
                "parallel: {bad} gave {err}"
            );
        }
    }

    #[test]
    fn parallel_false_in_a_file_is_dropped_on_the_next_write() {
        let text = MINIMAL.replace("depends: []", "parallel: false\ndepends: []");
        let t = crate::history::fixture(&text, "x").unwrap();
        assert!(!t.parallel);
        assert!(!crate::history::fixture_text(&t).contains("parallel"));
    }

    #[test]
    fn lane_round_trips_after_parallel_and_is_omitted_when_false() {
        let mut t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert!(!t.lane, "absent key reads as false");
        assert!(
            !crate::history::fixture_text(&t).contains("lane"),
            "false is never written"
        );

        t.parallel = true;
        t.lane = true;
        let text = crate::history::fixture_text(&t);
        assert!(
            text.contains("\nparallel: true\nlane: true\n"),
            "unquoted, right after parallel: {text}"
        );
        assert!(crate::history::fixture(&text, "x").unwrap().lane);

        let bad = MINIMAL.replace("depends: []", "lane: yes\ndepends: []");
        let err = crate::history::fixture(&bad, "x").unwrap_err().to_string();
        assert!(err.contains("lane must be true or false"), "{err}");
    }

    #[test]
    fn needs_round_trip_after_parallel_and_are_omitted_when_empty() {
        let t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert!(t.needs.is_empty(), "absent key reads as empty");
        assert!(!crate::history::fixture_text(&t).contains("needs"));

        let text = MINIMAL.replace(
            "priority: 2\n",
            "priority: 2\nparallel: true\nneeds: [quiet, owner]\n",
        );
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.needs, ["quiet", "owner"]);
        let out = crate::history::fixture_text(&t);
        assert!(
            out.contains("\nparallel: true\nneeds: [quiet, owner]\ncreated: "),
            "written after parallel: {out}"
        );
        assert_eq!(crate::history::fixture(&out, "x").unwrap(), t);
    }

    #[test]
    fn needs_empty_list_is_dropped_and_bad_values_are_refused() {
        let empty = MINIMAL.replace("tags: []", "tags: []\nneeds: []");
        let t = crate::history::fixture(&empty, "x").unwrap();
        assert!(t.needs.is_empty());
        assert!(!crate::history::fixture_text(&t).contains("needs"));

        let upper = MINIMAL.replace("tags: []", "tags: []\nneeds: [Quiet]");
        let err = crate::history::fixture(&upper, "x")
            .unwrap_err()
            .to_string();
        assert!(err.contains("need \"Quiet\""), "{err}");

        let scalar = MINIMAL.replace("tags: []", "tags: []\nneeds: quiet");
        let err = crate::history::fixture(&scalar, "x")
            .unwrap_err()
            .to_string();
        assert!(err.contains("needs must be a list"), "{err}");
    }

    #[test]
    fn rejects_non_utc_timestamp() {
        assert!(
            crate::history::fixture(
                &MINIMAL.replace(
                    "created: 2026-08-29T14:02:11Z",
                    "created: 2026-08-29T14:02:11+02:00"
                ),
                "x"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_invalid_note_owner() {
        assert!(
            crate::history::fixture(
                &format!("{MINIMAL}\n## Notes\n\n- 2026-08-29T15:10:44Z (bad owner): text\n"),
                "x"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_carriage_return_in_note_text() {
        assert!(validate_note_text("a\rb").is_err());
    }

    #[test]
    fn rejects_duplicate_notes_delimiter() {
        assert!(
            crate::history::fixture(
                &format!("{MINIMAL}\n## Notes\n\n- 2026-08-29T15:10:44Z (k): a\n\n## Notes\n"),
                "x"
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_non_normalized_doc_paths() {
        for path in ["/docs/specs/x.md", "docs/specs/./x.md", "docs/specs//x.md"] {
            assert!(
                crate::history::fixture(
                    &MINIMAL.replace("tags: []", &format!("tags: []\nspec: {path}")),
                    "x"
                )
                .is_err(),
                "accepted {path}"
            );
        }
    }

    #[test]
    fn external_doc_shape_is_host_independent() {
        for value in [
            "x:y",
            "mindful:thought:abc",
            "x:/item",
            "x:folder/item",
            "x:a ' b:$()",
        ] {
            assert!(validate_doc_shape("plan", value).is_ok(), "{value}");
            assert!(validate_doc_path("plan", &["docs/plans".into()], value).is_ok());
        }
        for value in [
            ":y",
            "x:",
            "Docs:plan.md",
            "9x:y",
            "x:a\0b",
            "x:a\nb",
            "x:a\rb",
        ] {
            assert!(validate_doc_shape("plan", value).is_err(), "{value:?}");
        }
        assert!(validate_doc_shape("plan", "docs/plans/x:y.md").is_ok());
    }

    #[test]
    fn rejects_body_notes_paths() {
        assert!(
            crate::history::fixture(
                &format!("{MINIMAL}\nbody\n\n## Notes\n\nnot a bullet\n"),
                "x"
            )
            .is_err()
        );
        assert!(
            crate::history::fixture(&format!("{MINIMAL}\n## Notes\n\n- bad line\n"), "x").is_err()
        );
        assert!(validate_body("x\n## Notes\ny").is_err());
        assert!(validate_body("x\n### Notes\ny").is_ok());
        assert!(validate_note_text("a\nb").is_err());
        assert!(validate_note_text("").is_err());
        assert!(
            crate::history::fixture(
                &MINIMAL.replace("tags: []", "tags: []\nspec: docs/specs/../plans/x.md"),
                "x"
            )
            .is_err()
        );
        assert!(
            crate::history::fixture(
                &MINIMAL.replace("tags: []", "tags: []\nspec: docs/specs/sub/x.md"),
                "x"
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_invalid_task_and_dependency_ids() {
        let mut task = crate::history::fixture(MINIMAL, "x").unwrap();
        task.id.hex = "bad".into();
        assert!(validate_task(&task).is_err());

        let mut task = crate::history::fixture(MINIMAL, "x").unwrap();
        task.depends.push(TaskId {
            prefix: "b".into(),
            hex: "000001".into(),
        });
        assert!(validate_task(&task).is_err());
    }

    #[test]
    fn stamps_round_trip_between_updated_and_last_done() {
        let mut task = crate::history::fixture(FULL, "f").unwrap();
        task.every = Some(crate::periodic::Interval::parse("2w").unwrap());
        task.last_done = Some("2026-09-01T08:00:00Z".into());
        task.started = Some("2026-08-30T09:00:00Z".into());
        task.completed = Some("2026-09-01T08:00:00Z".into());
        let text = crate::history::fixture_text(&task);
        assert!(
            text.contains(
                "updated: 2026-08-29T14:02:11Z\nstarted: 2026-08-30T09:00:00Z\n\
                 completed: 2026-09-01T08:00:00Z\nlast_done: 2026-09-01T08:00:00Z\n"
            ),
            "stamps follow updated and precede last_done: {text}"
        );
        let back = crate::history::fixture(&text, "f").unwrap();
        assert_eq!(back.started, task.started);
        assert_eq!(back.completed, task.completed);
    }

    #[test]
    fn stamps_are_omitted_when_absent() {
        let task = crate::history::fixture(FULL, "f").unwrap();
        assert_eq!(task.started, None);
        assert_eq!(task.completed, None);
        let text = crate::history::fixture_text(&task);
        assert!(
            !text.contains("started:") && !text.contains("completed:"),
            "{text}"
        );
    }

    #[test]
    fn rejects_an_unparsable_stamp() {
        let with = |line: &str| FULL.replace("size: m\n", &format!("size: m\n{line}\n"));
        assert!(crate::history::fixture(&with("started: yesterday"), "f").is_err());
        assert!(crate::history::fixture(&with("completed: 2026-13-45T00:00:00Z"), "f").is_err());
    }

    #[test]
    fn completed_on_an_open_record_parses() {
        let text = FULL.replace("size: m\n", "size: m\ncompleted: 2026-09-01T08:00:00Z\n");
        let task = crate::history::fixture(&text, "f").unwrap();
        assert_eq!(task.status, Status::Todo);
        assert_eq!(task.completed.as_deref(), Some("2026-09-01T08:00:00Z"));
    }

    #[test]
    fn source_round_trips_bare_and_sits_after_tags() {
        let text = MINIMAL.replace("tags: []", "tags: []\nsource: keep-note-42");
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.source.as_deref(), Some("keep-note-42"));
        let out = crate::history::fixture_text(&t);
        assert!(
            out.contains("tags: []\nsource: keep-note-42\n---\n"),
            "{out}"
        );
        assert_eq!(crate::history::fixture(&out, "x").unwrap(), t);
    }

    #[test]
    fn source_with_a_colon_is_quoted_on_write_and_unquoted_on_read() {
        let text = FULL.replace(
            "tags: [world-index, cut-12]",
            "tags: [world-index, cut-12]\nsource: \"mail:<42@example.org>\"",
        );
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.source.as_deref(), Some("mail:<42@example.org>"));
        let out = crate::history::fixture_text(&t);
        // written after tags, before spec, quoted because of the colon
        assert!(
            out.contains(
                "tags: [world-index, cut-12]\nsource: \"mail:<42@example.org>\"\nspec: docs/specs/"
            ),
            "{out}"
        );
        assert_eq!(crate::history::fixture(&out, "x").unwrap(), t);
    }

    #[test]
    fn source_is_omitted_when_absent() {
        let t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert_eq!(t.source, None);
        assert!(!crate::history::fixture_text(&t).contains("source:"));
    }

    #[test]
    fn rejects_empty_or_multiline_source() {
        let err =
            crate::history::fixture(&MINIMAL.replace("tags: []", "tags: []\nsource: \"\""), "x")
                .unwrap_err();
        assert!(
            err.to_string().contains("source must not be empty"),
            "{err}"
        );

        let mut t = crate::history::fixture(MINIMAL, "x").unwrap();
        t.source = Some("a\nb".into());
        let err = validate_task(&t).unwrap_err();
        assert!(
            err.to_string().contains("source must be a single line"),
            "{err}"
        );
        t.source = Some(String::new());
        let err = validate_task(&t).unwrap_err();
        assert!(
            err.to_string().contains("source must not be empty"),
            "{err}"
        );
    }

    #[test]
    fn model_round_trips_bare_and_sits_between_source_and_spec() {
        let text = MINIMAL.replace(
            "tags: []",
            "tags: []\nsource: keep-note-42\nmodel: claude-fable-5-1\nspec: docs/specs/x.md",
        );
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.model.as_deref(), Some("claude-fable-5-1"));
        let out = crate::history::fixture_text(&t);
        assert!(
            out.contains("source: keep-note-42\nmodel: claude-fable-5-1\nspec: docs/specs/x.md\n"),
            "{out}"
        );
    }

    #[test]
    fn model_with_a_colon_is_quoted_on_write_and_unquoted_on_read() {
        let text = MINIMAL.replace("tags: []", "tags: []\nmodel: \"urn:x:y\"");
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(t.model.as_deref(), Some("urn:x:y"));
        let out = crate::history::fixture_text(&t);
        assert!(out.contains("model: \"urn:x:y\"\n"), "{out}");
    }

    #[test]
    fn model_is_omitted_when_absent() {
        let t = crate::history::fixture(MINIMAL, "x").unwrap();
        assert_eq!(t.model, None);
        assert!(!crate::history::fixture_text(&t).contains("model:"));
    }

    #[test]
    fn rejects_empty_or_multiline_model() {
        let err =
            crate::history::fixture(&MINIMAL.replace("tags: []", "tags: []\nmodel: \"\""), "x")
                .unwrap_err();
        assert!(err.to_string().contains("model must not be empty"), "{err}");

        let mut t = crate::history::fixture(MINIMAL, "x").unwrap();
        t.model = Some("a\nb".into());
        let err = validate_task(&t).unwrap_err();
        assert!(
            err.to_string().contains("model must be a single line"),
            "{err}"
        );
        t.model = Some(String::new());
        let err = validate_task(&t).unwrap_err();
        assert!(err.to_string().contains("model must not be empty"), "{err}");
    }

    fn titles_record(format_line: &str) -> String {
        format!(
            "---\n{format_line}id: sci-000009\ntitle: Goal headings\nlong_title: Make goals stand out in pretty output\ntldr: Scaled headings and concise titles\nstatus: todo\npriority: 2\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: []\ntags: []\n---\n"
        )
    }

    #[test]
    fn titles_keys_round_trip_at_titles_format() {
        let text = titles_record(&format!("format: {}\n", crate::entries::TITLES_FORMAT));
        let t = crate::history::fixture(&text, "x").unwrap();
        assert_eq!(
            t.long_title.as_deref(),
            Some("Make goals stand out in pretty output")
        );
        assert_eq!(
            t.tldr.as_deref(),
            Some("Scaled headings and concise titles")
        );
        let written = crate::history::fixture_text(&t);
        assert_eq!(written, text);
        let again = crate::history::fixture(&written, "x").unwrap();
        assert_eq!(crate::history::fixture_text(&again), text);
    }

    #[test]
    fn titles_keys_refused_below_titles_format() {
        for header in ["format: 2\n", ""] {
            let err = crate::history::fixture(&titles_record(header), "x").unwrap_err();
            assert!(
                err.to_string().contains("unknown key \"long_title\""),
                "{err}"
            );
            let only_tldr = titles_record(header)
                .replace("long_title: Make goals stand out in pretty output\n", "");
            let err = crate::history::fixture(&only_tldr, "x").unwrap_err();
            assert!(err.to_string().contains("unknown key \"tldr\""), "{err}");
        }
    }

    #[test]
    fn tldr_over_160_cells_refused() {
        let text = titles_record(&format!("format: {}\n", crate::entries::TITLES_FORMAT));
        let mut t = crate::history::fixture(&text, "x").unwrap();
        t.tldr = Some("a".repeat(161));
        let err = validate_task(&t).unwrap_err();
        assert!(err.to_string().contains("tldr"), "{err}");
        t.tldr = Some("漢".repeat(80));
        validate_task(&t).unwrap();
        t.tldr = Some("漢".repeat(81));
        assert!(validate_task(&t).is_err());
        t.tldr = Some("two\nlines".into());
        let err = validate_task(&t).unwrap_err();
        assert!(err.to_string().contains("tldr"), "{err}");
        t.tldr = Some("ok".into());
        t.long_title = Some("two\nlines".into());
        let err = validate_task(&t).unwrap_err();
        assert!(err.to_string().contains("long_title"), "{err}");
    }
}
