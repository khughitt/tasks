//! Work edges and interval lookups have different traversal rules.
use super::{
    Address, Failure, Result,
    capture::{Gap, Resolved},
    passage::Occurrence,
    statement::Link,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Set = BTreeSet<String>;
pub(super) type Ids<'a> = BTreeMap<String, &'a Address>;
type Edges = BTreeMap<String, Vec<String>>;

#[derive(Default)]
pub(super) struct Field<'a> {
    uses: Vec<(&'a Address, &'a str)>,
    earlier: Vec<(&'a Address, &'a Address, &'a str)>,
    later: Vec<(&'a Address, &'a Address, &'a str)>,
    ids: Set,
}
pub(super) struct Index<'a> {
    pub data: &'a Resolved,
    pub ids: Ids<'a>,
    // The occurrence variant fixes the only legal field path.
    fields: BTreeMap<&'a Occurrence, BTreeMap<&'a str, Field<'a>>>,
    outgoing: Edges,
    incoming: Edges,
    pub entries: BTreeMap<(&'a str, &'a str), Set>,
    pub gaps: BTreeSet<Gap>,
    pub warnings: Set,
}
impl<'a> Index<'a> {
    pub fn new(data: &'a Resolved) -> Result<Self> {
        let mut i = Self {
            data,
            ids: Ids::new(),
            fields: BTreeMap::new(),
            outgoing: Edges::new(),
            incoming: Edges::new(),
            entries: BTreeMap::new(),
            gaps: data.gaps.clone(),
            warnings: data.warnings.iter().cloned().collect(),
        };
        for (h, f) in &data.facts {
            let s = &f.statement;
            i.entries
                .entry((&f.owner, &s.subject.target))
                .or_default()
                .insert(h.clone());
            for p in s.passages() {
                let a = &p.address;
                let id = a.id()?;
                i.ids.insert(id.clone(), a);
                i.field_mut(a).ids.insert(id);
            }
            for e in &s.cites {
                match &e.to {
                    Link::Direct(p) => i.field_mut(&p.address).uses.push((&p.address, h)),
                    Link::Hash { statement: t } if data.facts.contains_key(t) => {
                        i.outgoing.entry(h.clone()).or_default().push(t.clone());
                        i.incoming.entry(t.clone()).or_default().push(h.clone());
                    }
                    Link::Hash { statement: t } => {
                        i.gaps.insert(Gap {
                            kind: if data.limited {
                                "out_of_scope"
                            } else {
                                "missing_statement"
                            },
                            task: Some(f.owner.clone()),
                            hash: Some(t.clone()),
                            ..Default::default()
                        });
                    }
                }
            }
            for c in &s.changes {
                let (a, b) = (&c.earlier.address, &c.later.address);
                i.field_mut(a).earlier.push((a, b, h));
                if c.relation == "supersedes" {
                    i.field_mut(b).later.push((b, a, h));
                }
            }
        }
        Ok(i)
    }
    fn field_mut(&mut self, a: &'a Address) -> &mut Field<'a> {
        self.fields
            .entry(&a.of)
            .or_default()
            .entry(&a.exact)
            .or_default()
    }
    fn field(&self, a: &Address) -> Option<&Field<'a>> {
        self.fields.get(&a.of)?.get(a.exact.as_str())
    }
    pub fn splits(&mut self, a: &Address, id: &str) {
        if let Some(fields) = self.fields.get(&a.of) {
            for (exact, field) in fields {
                if *exact != a.exact {
                    for other in &field.ids {
                        self.warnings.insert(format!("possible split {id} {other}"));
                    }
                }
            }
        }
    }
    pub fn starts(&self, task: &str, target: &str) -> Set {
        self.entries
            .get(&(task, target))
            .cloned()
            .unwrap_or_default()
    }
    pub fn uses(&self, a: &Address) -> Set {
        self.field(a)
            .into_iter()
            .flat_map(|f| &f.uses)
            .filter(|(p, _)| p.overlaps(a))
            .map(|(_, h)| h.to_string())
            .collect()
    }
    // An explicit exit event distinguishes a back edge from a diamond without recursion.
    pub fn walk(&mut self, seeds: Set, behind: bool) -> Set {
        let edges = if behind {
            &self.outgoing
        } else {
            &self.incoming
        };
        let mut stack: Vec<_> = seeds.into_iter().map(|h| (h, false)).collect();
        let mut seen = Set::new();
        let mut active = Set::new();
        while let Some((h, exit)) = stack.pop() {
            if exit {
                active.remove(&h);
                continue;
            }
            if active.contains(&h) {
                self.warnings.insert(format!("citation cycle {h}"));
                continue;
            }
            if !seen.insert(h.clone()) {
                continue;
            }
            active.insert(h.clone());
            let next = edges.get(&h);
            stack.push((h, true));
            if let Some(next) = next {
                stack.extend(next.iter().map(|t| (t.clone(), false)))
            }
        }
        seen
    }
    pub fn changes<'b>(&'b self, roots: Vec<&'b Address>, prior: bool, reports: &mut Set) -> Set {
        let mut pending = roots;
        let mut seen = BTreeSet::new();
        let mut seeds = Set::new();
        while let Some(a) = pending.pop() {
            if !seen.insert(a) {
                continue;
            }
            let Some(field) = self.field(a) else { continue };
            let links = if prior { &field.later } else { &field.earlier };
            for (p, other, h) in links {
                if p.overlaps(a) {
                    // A new report exposes all its direct intent, including
                    // passages unrelated to this edge. Only follow those for
                    // corrections, never for the earlier-work reassessment.
                    if reports.insert(h.to_string()) && !prior {
                        pending.extend(self.data.facts[*h].statement.direct().map(|p| &p.address));
                    }
                    pending.push(other);
                    if prior {
                        seeds.extend(self.uses(other))
                    }
                }
            }
        }
        seeds
    }
}
pub(super) fn lookup<'a>(ids: &Ids<'a>, id: &str) -> Result<&'a Address> {
    let Some(s) = id.strip_prefix("p-") else {
        return ids.get(id).copied().ok_or(Failure::Reference);
    };
    let prefix = format!("sha256:{s}");
    let mut matches = ids
        .range(prefix.clone()..)
        .take_while(|(h, _)| h.starts_with(&prefix));
    let (_, a) = matches.next().ok_or(Failure::Reference)?;
    if matches.next().is_some() {
        return Err(Failure::Ambiguous);
    }
    Ok(a)
}
pub(super) fn handle(ids: &Ids<'_>, id: &str) -> String {
    for end in 23..id.len() {
        let name = format!("p-{}", &id[7..end]);
        if lookup(ids, &name).is_ok() {
            return name;
        }
    }
    format!("p-{}", &id[7..])
}
