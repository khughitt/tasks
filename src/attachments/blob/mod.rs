//! Content-addressed blob attachment declarations, ownership folding, and revision lookup.
//! See docs/specs/2026-12-01-attachment-blob-tier.md.

pub mod cache;
pub mod reachability;
pub mod remote;

use crate::attachments::{self, Ledger, Problem, Severity};
use crate::error::{Error, Result};
use crate::model::{Task, TaskId};
use crate::multipart::audit::is_member;
use crate::multipart::declaration::parse_declaration_note as parse_multipart_note;
use crate::multipart::git_objects::Revision;
use crate::repo::Project;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fmt;

pub const BLOB_PREFIX: &str = "blob:";
pub const BLOB_VERSION: u64 = 1;

/// Restrict store IDs to lowercase ASCII letters, digits, and hyphens, beginning with a letter.
pub fn validate_store_id(id: &str) -> Result<()> {
    let mut bytes = id.bytes();
    let valid = bytes.next().is_some_and(|first| first.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if valid {
        Ok(())
    } else {
        Err(Error::Validation(format!(
            "blob store id {id:?} must match [a-z][a-z0-9-]*"
        )))
    }
}

/// 64 lowercase ASCII hexadecimal digits.
pub fn valid_sha256(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn is_blob_note(text: &str) -> bool {
    text.starts_with(BLOB_PREFIX)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BlobDeclaration {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    pub store: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

#[allow(dead_code)]
#[derive(Serialize)]
struct WireBlobDeclaration<'a> {
    version: u64,
    name: &'a str,
    bytes: u64,
    sha256: &'a str,
    store: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<&'a str>,
}

impl BlobDeclaration {
    #[allow(dead_code)]
    pub fn note(&self) -> String {
        let wire = WireBlobDeclaration {
            version: BLOB_VERSION,
            name: &self.name,
            bytes: self.bytes,
            sha256: &self.sha256,
            store: &self.store,
            caption: self.caption.as_deref(),
        };
        format!(
            "blob: {}",
            serde_json::to_string(&wire).expect("blob declaration serializes")
        )
    }
}

struct UniqueJson(Value);

impl<'de> Deserialize<'de> for UniqueJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct UniqueVisitor;
        impl<'de> Visitor<'de> for UniqueVisitor {
            type Value = Value;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("valid JSON without duplicate object keys")
            }

            fn visit_bool<E>(self, v: bool) -> std::result::Result<Value, E> {
                Ok(Value::Bool(v))
            }

            fn visit_i64<E>(self, v: i64) -> std::result::Result<Value, E> {
                Ok(Value::Number(v.into()))
            }

            fn visit_u64<E>(self, v: u64) -> std::result::Result<Value, E> {
                Ok(Value::Number(v.into()))
            }

            fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Value, E> {
                serde_json::Number::from_f64(v)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("non-finite JSON number"))
            }

            fn visit_str<E>(self, v: &str) -> std::result::Result<Value, E> {
                Ok(Value::String(v.to_owned()))
            }

            fn visit_string<E>(self, v: String) -> std::result::Result<Value, E> {
                Ok(Value::String(v))
            }

            fn visit_unit<E>(self) -> std::result::Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut out = Vec::new();
                while let Some(item) = seq.next_element::<UniqueJson>()? {
                    out.push(item.0);
                }
                Ok(Value::Array(out))
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut map: A,
            ) -> std::result::Result<Value, A::Error> {
                let mut out = Map::new();
                while let Some((k, v)) = map.next_entry::<String, UniqueJson>()? {
                    if out.insert(k.clone(), v.0).is_some() {
                        return Err(de::Error::custom(format!("duplicate JSON key {k:?}")));
                    }
                }
                Ok(Value::Object(out))
            }
        }
        deserializer.deserialize_any(UniqueVisitor).map(UniqueJson)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBlobDeclaration {
    version: u64,
    name: String,
    bytes: u64,
    sha256: String,
    store: String,
    #[serde(default)]
    caption: Option<String>,
}

/// Strictly parses a `blob: {...}` ledger note.
/// Returns `Ok(None)` when `text` does not start with `blob:`.
/// Returns `Err` for any malformed or unsupported `blob:` declaration.
pub fn parse_declaration_note(text: &str) -> Result<Option<BlobDeclaration>> {
    if !is_blob_note(text) {
        return Ok(None);
    }
    let raw = text.strip_prefix("blob: ").ok_or_else(|| {
        Error::Validation("blob declaration requires a space after 'blob:'".into())
    })?;
    if !raw.starts_with('{') {
        return Err(Error::Validation(
            "blob declaration must be a JSON object".into(),
        ));
    }
    let value = serde_json::from_str::<UniqueJson>(raw)
        .map_err(|e| Error::Validation(format!("invalid blob declaration JSON: {e}")))?
        .0;
    let obj = value
        .as_object()
        .ok_or_else(|| Error::Validation("blob declaration must be a JSON object".into()))?;
    if obj.get("caption").is_some_and(Value::is_null) {
        return Err(Error::Validation(
            "blob declaration caption must be a string when present, not null".into(),
        ));
    }
    let parsed: RawBlobDeclaration = serde_json::from_value(value)
        .map_err(|e| Error::Validation(format!("invalid blob declaration: {e}")))?;
    if parsed.version != BLOB_VERSION {
        return Err(Error::Validation(format!(
            "unsupported blob declaration version {}; expected {BLOB_VERSION}",
            parsed.version
        )));
    }
    attachments::validate_name(&parsed.name)?;
    if !valid_sha256(&parsed.sha256) {
        return Err(Error::Validation(format!(
            "blob declaration sha256 {:?} must be 64 lowercase hex digits",
            parsed.sha256
        )));
    }
    validate_store_id(&parsed.store)?;
    if let Some(caption) = &parsed.caption {
        if caption.trim().is_empty() {
            return Err(Error::Validation(
                "attachment caption must not be blank".into(),
            ));
        }
        crate::format::validate_line("attachment caption", caption)?;
    }
    Ok(Some(BlobDeclaration {
        name: parsed.name,
        bytes: parsed.bytes,
        sha256: parsed.sha256,
        store: parsed.store,
        caption: parsed.caption,
    }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ownership {
    Ordinary,
    Multipart(crate::multipart::declaration::Declaration),
    Blob(BlobDeclaration),
}

impl Ownership {
    fn kind_label(&self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary attachment",
            Self::Multipart(_) => "multipart attachment",
            Self::Blob(_) => "blob attachment",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedLedger {
    pub live: BTreeMap<String, Ownership>,
    pub live_blobs: BTreeMap<String, BlobDeclaration>,
    pub all_blobs: Vec<BlobDeclaration>,
    pub problems: Vec<Problem>,
}

/// Folds ordinary, multipart, blob, and detach events in ledger order across `task.notes`
/// (which includes reconstructed archived notes when loaded via `history::load_logical`).
pub fn fold_ledger(task: &Task) -> FoldedLedger {
    let mut live: BTreeMap<String, Ownership> = BTreeMap::new();
    let mut all_blobs = Vec::new();
    let mut problems = Vec::new();
    let file = format!("tasks/{}.md", task.id);

    for note in &task.notes {
        if is_blob_note(&note.text) {
            match parse_declaration_note(&note.text) {
                Ok(Some(decl)) => {
                    if let Some(existing) = live.get(&decl.name) {
                        problems.push(Problem {
                            severity: Severity::Error,
                            kind: "attachment_ownership_conflict",
                            id: Some(task.id.clone()),
                            file: file.clone(),
                            detail: format!(
                                "{} is already live as {}; cannot declare blob attachment without detaching first",
                                decl.name,
                                existing.kind_label()
                            ),
                        });
                    } else if let Some(mp_name) = live.iter().find_map(|(k, v)| {
                        matches!(v, Ownership::Multipart(_))
                            .then(|| is_member(&decl.name, k).then_some(k.as_str()))
                            .flatten()
                    }) {
                        problems.push(Problem {
                            severity: Severity::Error,
                            kind: "attachment_ownership_conflict",
                            id: Some(task.id.clone()),
                            file: file.clone(),
                            detail: format!(
                                "{} collides with member of live multipart attachment {mp_name}",
                                decl.name
                            ),
                        });
                    } else {
                        live.insert(decl.name.clone(), Ownership::Blob(decl.clone()));
                    }
                    all_blobs.push(decl);
                }
                Ok(None) => {}
                Err(error) => {
                    problems.push(Problem {
                        severity: Severity::Error,
                        kind: "blob_declaration_invalid",
                        id: Some(task.id.clone()),
                        file: file.clone(),
                        detail: error.to_string(),
                    });
                }
            }
            continue;
        }
        if let Some(mp) = parse_multipart_note(&note.text) {
            if let Some(existing @ Ownership::Blob(_)) = live.get(&mp.name) {
                problems.push(Problem {
                    severity: Severity::Error,
                    kind: "attachment_ownership_conflict",
                    id: Some(task.id.clone()),
                    file: file.clone(),
                    detail: format!(
                        "{} is already live as {}; cannot declare multipart attachment without detaching first",
                        mp.name,
                        existing.kind_label()
                    ),
                });
            }
            live.insert(mp.name.clone(), Ownership::Multipart(mp));
            continue;
        }
        if let Some((entry, name)) = attachments::parse_ledger_note(&note.text) {
            match entry {
                Ledger::Attached => {
                    if let Some(existing @ Ownership::Blob(_)) = live.get(name) {
                        problems.push(Problem {
                            severity: Severity::Error,
                            kind: "attachment_ownership_conflict",
                            id: Some(task.id.clone()),
                            file: file.clone(),
                            detail: format!(
                                "{name} is already live as {}; cannot attach ordinary file without detaching first",
                                existing.kind_label()
                            ),
                        });
                    } else if !matches!(live.get(name), Some(Ownership::Multipart(_))) {
                        live.insert(name.to_string(), Ownership::Ordinary);
                    }
                }
                Ledger::Detached => {
                    live.remove(name);
                }
            }
        }
    }

    let live_blobs = live
        .iter()
        .filter_map(|(name, owner)| match owner {
            Ownership::Blob(decl) => Some((name.clone(), decl.clone())),
            _ => None,
        })
        .collect();

    FoldedLedger {
        live,
        live_blobs,
        all_blobs,
        problems,
    }
}

pub fn live_declarations(task: &Task) -> BTreeMap<String, BlobDeclaration> {
    fold_ledger(task).live_blobs
}

/// Downstream interface: returns the effective blob declaration for `(task, name)`.
/// Fails explicitly if the task carries malformed blob declarations or ownership conflicts
/// affecting `name`.
#[allow(dead_code)]
pub fn effective_declaration(task: &Task, name: &str) -> Result<Option<BlobDeclaration>> {
    attachments::validate_name(name)?;
    let folded = fold_ledger(task);
    if let Some(problem) = folded.problems.iter().find(|p| {
        p.kind == "blob_declaration_invalid"
            || (p.kind == "attachment_ownership_conflict"
                && p.detail.starts_with(&format!("{name} ")))
    }) {
        return Err(Error::Validation(format!(
            "{}: [{}] {}",
            problem.file, problem.kind, problem.detail
        )));
    }
    Ok(folded.live_blobs.get(name).cloned())
}

/// Resolves the effective blob declaration for `(project, id, name)` at the working record
/// (`commit == None`) or at a pinned Git commit (`commit == Some(rev)`).
#[allow(dead_code)]
pub fn effective_declaration_at(
    project: &Project,
    id: &TaskId,
    name: &str,
    commit: Option<&str>,
) -> Result<Option<BlobDeclaration>> {
    attachments::validate_name(name)?;
    let task = match commit {
        None => project.read_task(id)?,
        Some(rev) => {
            let revision = Revision::resolve(&project.records, rev)?;
            revision
                .task_at(project, id)?
                .ok_or_else(|| Error::TaskNotFound(format!("{id} at {rev}")))?
        }
    };
    effective_declaration(&task, name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Note, NoteOccurrence};

    fn sample_task(notes: Vec<&str>) -> Task {
        let raw = "---\nid: dot-000001\ntitle: Blob test\nstatus: todo\npriority: 2\ncreated: 2026-12-01T00:00:00Z\nupdated: 2026-12-01T00:00:00Z\ndepends: []\ntags: []\n---\n";
        let mut task = crate::history::fixture(raw, "tasks/dot-000001.md").unwrap();
        task.notes = notes
            .into_iter()
            .map(|text| Note {
                at: "2026-12-01T12:00:00Z".into(),
                by: "fixture".into(),
                text: text.into(),
                provenance: None,
                occurrence: NoteOccurrence::default(),
            })
            .collect();
        task
    }

    #[test]
    fn blob_declaration_round_trip_and_strict_rejections() {
        let decl = BlobDeclaration {
            name: "capture.bin".into(),
            bytes: 3_145_728,
            sha256: "a".repeat(64),
            store: "tasks-private".into(),
            caption: Some("Captured evidence".into()),
        };
        let note = decl.note();
        assert_eq!(parse_declaration_note(&note).unwrap(), Some(decl.clone()));

        let no_caption = BlobDeclaration {
            caption: None,
            ..decl.clone()
        };
        assert_eq!(
            parse_declaration_note(&no_caption.note()).unwrap(),
            Some(no_caption)
        );
        assert_eq!(parse_declaration_note("ordinary note").unwrap(), None);

        let sha = "a".repeat(64);
        for bad in [
            format!(
                r#"blob:{{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s"}}"#
            ),
            format!(
                r#"blob: {{"version":2,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s"}}"#
            ),
            format!(
                r#"blob: {{"version":1,"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s"}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s","unknown":1}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s","caption":null}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"s","caption":"   "}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":".hidden","bytes":1,"sha256":"{sha}","store":"s"}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{}","store":"s"}}"#,
                "A".repeat(64)
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"1bad"}}"#
            ),
            format!(
                r#"blob: {{"version":1,"name":"a.bin","bytes":1,"sha256":"{sha}","store":"Bad"}}"#
            ),
            "blob: []".to_string(),
        ] {
            assert!(parse_declaration_note(&bad).is_err(), "should reject {bad}");
        }
    }

    #[test]
    fn blob_declaration_fold_detach_and_reuse() {
        let first = BlobDeclaration {
            name: "data.bin".into(),
            bytes: 100,
            sha256: "a".repeat(64),
            store: "s1".into(),
            caption: None,
        };
        let second = BlobDeclaration {
            name: "data.bin".into(),
            bytes: 200,
            sha256: "b".repeat(64),
            store: "s2".into(),
            caption: Some("v2".into()),
        };
        let task = sample_task(vec![
            &first.note(),
            "detached: data.bin: old version",
            &second.note(),
        ]);
        let folded = fold_ledger(&task);
        assert!(folded.problems.is_empty(), "{:?}", folded.problems);
        assert_eq!(
            effective_declaration(&task, "data.bin").unwrap(),
            Some(second)
        );
    }
}
