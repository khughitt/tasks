//! Parse and normalize selectors without retaining supplied text in the result.
use super::{
    Address, Failure, Result, Source,
    capture::Resolved,
    encoding,
    index::{Index, lookup},
    passage::validate_sources,
    reading::Reading,
    statement::Link,
};
use serde::Deserialize;
use serde_json::{Value, json};
#[derive(serde::Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Request {
    Id {
        id: String,
    },
    Address(Address),
    Local {
        sources: Vec<Source>,
        source: usize,
        range: [usize; 2],
    },
}
pub(crate) enum Query {
    Behind { task: String, entry: Option<String> },
    Affected(Address),
    Id(String),
    Inspect { hash: String, sources: Vec<Source> },
}
impl Query {
    pub(crate) fn affected(raw: &[u8]) -> Result<Self> {
        match encoding::parse::<Request>(raw)? {
            Request::Id { id }
                if encoding::valid_hash(&id, "sha256:")
                    || id.strip_prefix("p-").is_some_and(|s| {
                        (16..=64).contains(&s.len())
                            && s.bytes()
                                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    }) =>
            {
                Ok(Self::Id(id))
            }
            Request::Address(a) if a.valid() => Ok(Self::Affected(a)),
            Request::Local {
                sources,
                source: 0,
                range,
            } if sources.len() == 1 => Ok(Self::Affected(sources[0].project(range)?.address)),
            _ => Err(Failure::Input),
        }
    }
    pub(crate) fn inspect(hash: String, raw: &[u8]) -> Result<Self> {
        #[derive(serde::Serialize, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Supplied {
            sources: Vec<Source>,
        }
        if !encoding::valid_hash(&hash, "sha256:") {
            return Err(Failure::Input);
        }
        let sources = if raw.is_empty() {
            vec![]
        } else {
            encoding::parse::<Supplied>(raw)?.sources
        };
        validate_sources(&sources)?;
        Ok(Self::Inspect { hash, sources })
    }
}

pub(crate) fn read(data: &Resolved, q: Query, as_of: &str) -> Result<Value> {
    let mut i = Index::new(data)?;
    let mut out = Reading::default();
    let q = if let Query::Id(id) = q {
        out.abbreviated = id.starts_with("p-");
        if out.abbreviated && !i.gaps.is_empty() {
            return Err(Failure::Incomplete);
        }
        Query::Affected(lookup(&i.ids, &id)?.clone())
    } else {
        q
    };
    match q {
        Query::Id(_) => return Err(Failure::Input),
        Query::Behind { task, entry } => {
            let task = data.owners.get(&task).cloned().unwrap_or(task);
            let entries = data.entries.get(&task).ok_or(Failure::Reference)?;
            if let Some(id) = &entry {
                if !entries.contains(id) {
                    return Err(Failure::Reference);
                }
            } else {
                for e in entries {
                    out.entries.push(
                        json!({"task":task,"target":e,"citation_count":i.starts(&task,e).len()}),
                    );
                }
            }
            let target = entry.as_deref().unwrap_or("formulation");
            out.query = json!({"operation":"behind","selector":{"task":task,"target":target}});
            out.primary = i.walk(i.starts(&task, target), true);
            out.requested = Some(task);
        }
        Query::Affected(a) => {
            out.query = json!({"operation":"affected","selector":a});
            i.splits(&a, &a.id()?);
            out.primary = i.walk(i.uses(&a), false);
            let old = i.changes(vec![&a], true, &mut out.statements);
            out.reassess = i.walk(old, false);
            i.changes(vec![&a], false, &mut out.statements);
        }
        Query::Inspect { hash, sources } => {
            if !data.facts.contains_key(&hash) {
                return Err(Failure::Reference);
            }
            out.query = json!({"operation":"inspect","selector":{"hash":hash}});
            out.primary.insert(hash.clone());
            out.statements.insert(hash);
            out.supplied = sources;
            return Reading::render(i, out, as_of);
        }
    }
    out.statements
        .extend(out.primary.union(&out.reassess).cloned());
    let roots = out
        .statements
        .iter()
        .flat_map(|h| &data.facts[h].statement.cites)
        .filter_map(|e| match &e.to {
            Link::Direct(p) => Some(&p.address),
            _ => None,
        })
        .collect();
    i.changes(roots, false, &mut out.statements);
    Reading::render(i, out, as_of)
}
