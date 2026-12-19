//! Render the selected subgraph. Evidence is grouped by address, never by quote.
use super::{
    Address, Failure, Passage, Result, Source,
    capture::Gap,
    index::{Index, Set, handle},
    statement::Link,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

fn evidence(p: &Passage, hash: &str, author: &str, sources: &[Source], disagree: bool) -> Value {
    let a = &p.address;
    let supplied = sources.iter().find(|s| s.of == a.of && s.path == a.path);
    let check = match supplied {
        _ if p.withheld.is_some() => "withheld",
        None => "unverified",
        Some(s)
            if super::digest(s.text.as_bytes()) == a.exact
                && s.project(a.range).is_ok_and(|v| v.quote == p.quote) =>
        {
            "verified"
        }
        Some(_) => "mismatch",
    };
    let mut row = json!({"statement_hash":hash,"author":author,"speaker":p.speaker,
        "marks_pastes":p.marks_pastes,"speaker_check":"unchecked","byte_check":check,
        "claim_disagreement":disagree||supplied.is_some_and(|s|s.speaker!=p.speaker||s.marks_pastes!=p.marks_pastes)});
    if let Some(q) = &p.quote {
        row["quote"] = json!(q)
    }
    if let Some(w) = &p.withheld {
        row["withheld"] = json!(w)
    }
    row
}

#[derive(Default)]
struct Group<'a> {
    evidence: BTreeMap<&'a str, &'a Passage>,
    uses: Vec<Value>,
}
impl Group<'_> {
    fn render(self, i: &mut Index<'_>, a: &Address, sources: &[Source]) -> Result<Value> {
        let id = a.id()?;
        i.splits(a, &id);
        let claims: BTreeSet<_> = self
            .evidence
            .values()
            .map(|p| (&p.speaker, &p.marks_pastes))
            .collect();
        let mut variants = vec![];
        for (h, p) in self.evidence {
            if p.withheld.is_some() {
                i.gaps.insert(Gap {
                    kind: "withheld",
                    hash: Some(h.into()),
                    passage_id: Some(id.clone()),
                    ..Default::default()
                });
            }
            variants.push(evidence(
                p,
                h,
                &i.data.facts[h].statement.author,
                sources,
                claims.len() > 1,
            ));
        }
        Ok(json!({"id":id,"address":a,"evidence":variants,"uses":self.uses}))
    }
}

#[derive(Default)]
pub(super) struct Reading {
    pub query: Value,
    pub primary: Set,
    pub reassess: Set,
    pub statements: Set,
    pub entries: Vec<Value>,
    pub requested: Option<String>,
    pub supplied: Vec<Source>,
    pub abbreviated: bool,
}

impl Reading {
    pub fn render(mut i: Index<'_>, out: Self, as_of: &str) -> Result<Value> {
        let data = i.data;
        let mut pinned: Set = out.requested.into_iter().collect();
        let mut groups: BTreeMap<&Address, Group<'_>> = BTreeMap::new();
        let mut works = vec![];
        let mut statements = vec![];
        let mut changes = vec![];
        let mut keys = BTreeSet::new();
        let mut reassess = BTreeSet::new();
        let mut hashes: Vec<_> = out.statements.iter().collect();
        hashes.sort_by_key(|h| {
            let f = &data.facts[*h];
            (&f.owner, &f.statement.subject.target, *h)
        });
        for h in hashes {
            let f = &data.facts[h];
            let s = &f.statement;
            let key = (&f.owner, &s.subject.target);
            pinned.insert(f.owner.clone());
            if out.primary.contains(h) {
                keys.insert(key);
                works.push(json!({"key":{"task":key.0,"target":key.1},"subject":s.subject,"statement_hash":h,"state":f.state}));
            }
            if out.reassess.contains(h) {
                reassess.insert(key);
            }
            statements.push(json!({"hash":h,"value":s}));
            for p in s.passages() {
                groups.entry(&p.address).or_default().evidence.insert(h, p);
            }
            for e in &s.cites {
                if let Link::Direct(p) = &e.to {
                    groups
                        .entry(&p.address)
                        .or_default()
                        .uses
                        .push(json!({"statement_hash":h,"role":e.role,"kinds":e.kinds}));
                }
            }
            for c in &s.changes {
                changes.push(json!({"statement_hash":h,"relation":c.relation,"earlier_id":c.earlier.address.id()?,"later_id":c.later.address.id()?}));
            }
        }
        let reassess = reassess
            .into_iter()
            .map(|(t, e)| json!({"task":t,"target":e}))
            .collect::<Vec<_>>();
        let mut sorted = BTreeMap::new();
        for (a, g) in groups {
            sorted.insert(a.bytes()?, g.render(&mut i, a, &out.supplied)?);
        }
        let mut passages: Vec<_> = sorted.into_values().collect();
        let complete = i.gaps.is_empty();
        if complete {
            for p in &mut passages {
                p["handle"] = json!(handle(&i.ids, p["id"].as_str().ok_or(Failure::Corrupt)?));
            }
        } else if out.abbreviated {
            return Err(Failure::Incomplete);
        }
        pinned.extend(i.gaps.iter().filter_map(|g| g.task.clone()));
        let mut requested: Set = data.projects.keys().cloned().collect();
        requested.extend(i.gaps.iter().filter_map(|g| g.project.clone()));
        let mut scanned = vec![];
        for project in data.projects.values() {
            let mut pins = project
                .pins
                .iter()
                .filter(|p| pinned.contains(&p.task) || pinned.contains(&p.physical_id))
                .collect::<Vec<_>>();
            pins.sort_by_key(|p| (&p.task, &p.physical_id));
            let mut value = json!({"prefix":project.prefix,"captured_at":project.captured_at,"record_count":project.record_count,"digest":project.digest,"pins":pins});
            if let Some(commit) = &project.commit {
                value["commit"] = json!(commit)
            }
            scanned.push(value);
        }
        Ok(json!({"version":1,"query":out.query,"as_of":as_of,
            "coverage":{"requested":requested,"scanned":scanned,"complete":complete,"gaps":i.gaps},
            "works":works,"work_count":keys.len(),"statements":statements,"passages":passages,"changes":changes,
            "reassess":reassess,"reassess_count":reassess.len(),"entries":out.entries,"warnings":i.warnings}))
    }
}
