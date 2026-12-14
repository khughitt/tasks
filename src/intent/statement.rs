//! Replace transient selection coordinates with attributed evidence and bind the target.
use super::{
    Address, Failure, Passage, Result, Source, canonical, digest,
    encoding::{self, valid_hash},
    passage::validate_sources,
};
use crate::{
    entries,
    model::{Task, TaskId},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Subject {
    pub task: String,
    pub target: String,
    pub fingerprint: String,
    pub repo: String,
    pub commit: String,
    pub path: String,
}
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Link<P> {
    Hash { statement: String },
    Direct(P),
}
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Edge<P> {
    pub role: String,
    pub to: Link<P>,
    pub kinds: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change<P> {
    pub relation: String,
    pub earlier: P,
    pub later: P,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Statement {
    pub version: u8,
    pub subject: Subject,
    pub author: String,
    pub at: String,
    pub basis: String,
    pub cites: Vec<Edge<Passage>>,
    pub context: Vec<Passage>,
    pub changes: Vec<Change<Passage>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    source: usize,
    range: [usize; 2],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    version: u8,
    target: String,
    author: String,
    at: String,
    basis: String,
    cites: Vec<Edge<Selection>>,
    context: Vec<Selection>,
    changes: Vec<Change<Selection>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reading: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordRequest {
    statement: Draft,
    sources: Vec<Source>,
}
impl RecordRequest {
    pub(crate) fn needs_references(&self) -> bool {
        self.statement
            .cites
            .iter()
            .any(|e| matches!(e.to, Link::Hash { .. }))
    }
    pub(crate) fn target(&self) -> &str {
        &self.statement.target
    }
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self> {
        let request: Self = encoding::parse(bytes)?;
        validate_sources(&request.sources)?;
        Ok(request)
    }
    pub(crate) fn resolve(self, subject: Subject) -> Result<Statement> {
        let s = self.statement;
        if s.target != subject.target {
            return Err(Failure::Subject);
        }
        let mut used = BTreeSet::new();
        // Repeated short references may each expand to a whole source field.
        let mut remaining = encoding::MAX;
        let mut project = |sel: Selection| -> Result<Passage> {
            used.insert(sel.source);
            let passage = self
                .sources
                .get(sel.source)
                .ok_or(Failure::Source)?
                .project(sel.range)?;
            remaining = remaining
                .checked_sub(canonical(&json!(passage))?.len())
                .ok_or(Failure::Input)?;
            Ok(passage)
        };
        let mut cites = Vec::new();
        for e in s.cites {
            let to = match e.to {
                Link::Hash { statement } => Link::Hash { statement },
                Link::Direct(sel) => Link::Direct(project(sel)?),
            };
            cites.push(Edge {
                role: e.role,
                kinds: e.kinds,
                to,
            });
        }
        let context = s
            .context
            .into_iter()
            .map(&mut project)
            .collect::<Result<Vec<_>>>()?;
        let mut changes = Vec::new();
        for c in s.changes {
            changes.push(Change {
                relation: c.relation,
                earlier: project(c.earlier)?,
                later: project(c.later)?,
            });
        }
        if used.len() != self.sources.len() {
            return Err(Failure::Source);
        }
        let value = Statement {
            subject,
            version: s.version,
            author: s.author,
            at: s.at,
            basis: s.basis,
            reading: s.reading,
            cites,
            changes,
            context,
        };
        value.validate()?;
        Ok(value)
    }
}
fn distinct<T: Serialize>(values: &[T]) -> bool {
    let mut seen = BTreeSet::new();
    values
        .iter()
        .all(|x| serde_json::to_vec(x).is_ok_and(|v| seen.insert(v)))
}
impl Statement {
    pub(super) fn direct(&self) -> impl Iterator<Item = &Passage> {
        self.cites.iter().filter_map(|e| match &e.to {
            Link::Direct(p) => Some(p),
            _ => None,
        })
    }
    pub(crate) fn passages(&self) -> impl Iterator<Item = &Passage> {
        self.direct()
            .chain(&self.context)
            .chain(self.changes.iter().flat_map(|c| [&c.earlier, &c.later]))
    }
    fn validate(&self) -> Result<()> {
        let subject = &self.subject;
        let id = TaskId::parse(&subject.task).map_err(|_| Failure::Subject)?;
        if subject.repo != id.prefix
            || !valid_hash(&subject.fingerprint, "sha256:")
            || !entries::is_git_commit_hex(&subject.commit)
            || !crate::format::normalized_rel(&subject.path)
            || subject.path.starts_with('/')
            || subject.path.chars().any(char::is_control)
            || (subject.target != "formulation" && !entries::is_valid_uuidv4(&subject.target))
        {
            return Err(Failure::Subject);
        }
        if self.version != 1
            || self.cites.is_empty()
            || !matches!(self.basis.as_str(), "claimed" | "inferred")
            || crate::provenance::validate_session_key(&self.author).is_err()
            || self.at.len() != 20
            || !self.at.ends_with('Z')
            || !self.at.contains('T')
            || time::OffsetDateTime::parse(&self.at, &time::format_description::well_known::Rfc3339)
                .is_err()
            || self
                .reading
                .as_ref()
                .is_some_and(|s| s.trim().is_empty() || s.chars().any(char::is_control))
            || (self.basis == "inferred" && self.reading.is_none())
            || !distinct(&self.cites)
            || !distinct(&self.context)
            || !distinct(&self.changes)
        {
            return Err(Failure::Input);
        }
        for e in &self.cites {
            if !matches!(e.role.as_str(), "shaped_by" | "serves" | "interprets")
                || !e.kinds.windows(2).all(|k| k[0] < k[1])
                || e.kinds.iter().any(|k| {
                    !matches!(
                        k.as_str(),
                        "constraint" | "goal" | "preference" | "priority"
                    )
                })
            {
                return Err(Failure::Input);
            }
            match &e.to {
                Link::Direct(p) if p.speaker != "person" => return Err(Failure::Source),
                Link::Hash { statement }
                    if !valid_hash(statement, "sha256:") || !e.kinds.is_empty() =>
                {
                    return Err(Failure::Input);
                }
                _ => (),
            }
        }
        for c in &self.changes {
            if !matches!(
                (c.relation.as_str(), self.basis.as_str()),
                ("supersedes", "claimed") | ("conflicts_with", "inferred")
            ) || !self
                .cites
                .iter()
                .any(|e| matches!(&e.to,Link::Direct(p) if *p==c.later))
            {
                return Err(Failure::Input);
            }
            if c.earlier.speaker != "person" || c.later.speaker != "person" {
                return Err(Failure::Source);
            }
        }
        let mut claims = BTreeMap::new();
        let mut evidence = BTreeMap::<&Address, &Passage>::new();
        for p in self.passages() {
            let a = &p.address;
            let v = (&a.exact, &p.speaker, &p.marks_pastes);
            if !p.valid()
                || claims
                    .insert((&a.of, &a.path), v)
                    .is_some_and(|old| old != v)
                || evidence.insert(a, p).is_some_and(|old| old != p)
            {
                return Err(Failure::Source);
            }
        }
        Ok(())
    }
}
pub(crate) fn encode(s: &Statement) -> Result<Vec<u8>> {
    s.validate()?;
    canonical(&serde_json::to_value(s).map_err(|_| Failure::Input)?)
}
pub(super) fn decode(raw: &[u8]) -> Result<Statement> {
    if raw.len() > encoding::MAX {
        return Err(Failure::Corrupt);
    }
    let s = encoding::parse(raw).map_err(|_| Failure::Corrupt)?;
    if encode(&s).map_err(|_| Failure::Corrupt)? != raw {
        return Err(Failure::Corrupt);
    }
    Ok(s)
}
pub(super) fn entry_object(entry: &entries::Entry) -> Result<Value> {
    let line = entries::serialize_entry_line(entry);
    let (_, json) = line.split_once(' ').ok_or(Failure::Subject)?;
    let mut obj = serde_json::from_str(json).map_err(|_| Failure::Subject)?;
    remove_nulls(&mut obj);
    Ok(obj)
}
fn remove_nulls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            map.values_mut().for_each(remove_nulls);
        }
        Value::Array(a) => a.iter_mut().for_each(remove_nulls),
        _ => (),
    }
}
pub(super) fn fingerprint(task: &Task, target: &str) -> Result<String> {
    let v = if target == "formulation" {
        json!([
            task.title,
            task.long_title.as_deref().unwrap_or_default(),
            task.tldr.as_deref().unwrap_or_default(),
            task.body
        ])
    } else {
        let entry = task
            .entries
            .iter()
            .find(|e| e.id == target)
            .ok_or(Failure::Subject)?;
        json!([target, entry_object(entry)?])
    };
    Ok(digest(&canonical(&v).map_err(|_| Failure::Subject)?))
}
