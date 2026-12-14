//! Bind a draft only to individually admitted strings on its pinned subject.
use super::{
    Failure, RecordRequest, Result, Subject, capture::Resolved, digest, encode, entry_object,
    fingerprint, history::Pin, statement::Link,
};
use crate::model::Task;
use serde_json::{Value, json};

pub(crate) struct Prepared {
    pub subject: Subject,
    pub hash: String,
    pub file: String,
    pub bytes: Vec<u8>,
}
fn contains(value: &Value, quote: &str) -> bool {
    match value {
        Value::String(s) => s.contains(quote),
        Value::Array(a) => a.iter().any(|v| contains(v, quote)),
        Value::Object(o) => o.values().any(|v| contains(v, quote)),
        _ => false,
    }
}
fn selection(t: &Task, target: &str) -> Result<Value> {
    if target == "formulation" {
        return Ok(json!([t.title, t.long_title, t.tldr, t.body]));
    }
    let entry = t
        .entries
        .iter()
        .find(|e| e.id == target)
        .ok_or(Failure::Subject)?;
    entry_object(entry)?
        .get("data")
        .cloned()
        .ok_or(Failure::Subject)
}
pub(crate) fn prepare(
    request: RecordRequest,
    t: &Task,
    pin: Pin,
    author: &str,
    refs: &Resolved,
) -> Result<Prepared> {
    let target = request.target().to_string();
    let subject = Subject {
        task: t.id.to_string(),
        repo: t.id.prefix.clone(),
        path: pin.path,
        commit: pin.commit,
        fingerprint: fingerprint(t, &target)?,
        target,
    };
    let s = request.resolve(subject)?;
    if s.author != author {
        return Err(Failure::Author);
    }
    let selected = selection(t, &s.subject.target)?;
    for p in s.passages() {
        if !p.quote.as_deref().is_some_and(|q| contains(&selected, q)) {
            return Err(Failure::Source);
        }
    }
    for edge in &s.cites {
        if let Link::Hash { statement: h } = &edge.to
            && refs.facts.get(h).is_none_or(|f| f.state != "current")
        {
            return Err(Failure::Reference);
        }
    }
    let bytes = encode(&s)?;
    let hash = digest(&bytes);
    let file = format!("intent-v1-{}.json", &hash[7..]);
    Ok(Prepared {
        bytes,
        hash,
        file,
        subject: s.subject,
    })
}
