use super::{
    capture::{Fact, Gap, Resolved},
    query::{Query, read},
    statement::{Change, Edge, Link},
    tests::{self, D, P, sample},
    *,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const S: &str = "0a000000-0000-4000-8000-000000000001";
const AT: &str = "2026-12-14T00:00:00Z";
const PI: &str = "sha256:2e128e2c0160359932b08395dc2cf94cfc79f86b3d3d1c35e2ca15e5c518091e";
const FI: &str = "sha256:6bf5fedcaf2af2b751458d8e82f97ddaad19c5b4ac40e319128799d55b49a12d";
const QI: &str = "sha256:130bb4bd5ee72cbc1cc7f053fda6e54478c8ab1acca201f557420cbc20f75900";
const RI: &str = "sha256:0547154684ddd3f12cc511489139e6208668d23fff986e5ad6a88031c1aa04b6";
const SHORT: &str = "p-2e128e2c01603599";

fn task(n: usize) -> String {
    format!("demo-{n:06x}")
}
fn passage(n: usize, text: &str, range: [usize; 2]) -> Passage {
    let mut v = sample()["sources"][0].clone();
    v["of"][3] = json!(n);
    v["text"] = json!(text);
    serde_json::from_value::<Source>(v)
        .unwrap()
        .project(range)
        .unwrap()
}
fn direct(p: Passage) -> Edge<Passage> {
    Edge {
        role: "shaped_by".into(),
        to: Link::Direct(p),
        kinds: vec![],
    }
}
fn link(h: &str, role: &str) -> Edge<Passage> {
    Edge {
        role: role.into(),
        to: Link::Hash {
            statement: h.into(),
        },
        kinds: vec![],
    }
}
fn assertion(n: usize) -> Statement {
    let mut s = tests::statement(sample()).unwrap();
    s.subject.task = task(n);
    s.subject.path = format!("demo/tasks/{}.md", task(n));
    s
}
fn add(r: &mut Resolved, s: Statement) -> String {
    let h = digest(&encode(&s).unwrap());
    let owner = s.subject.task.clone();
    let entries = r.entries.entry(owner.clone()).or_default();
    if s.subject.target != "formulation" {
        entries.insert(s.subject.target.clone());
    }
    r.facts.insert(
        h.clone(),
        Fact {
            owner,
            statement: s,
            state: "current",
        },
    );
    h
}
fn graph() -> (Resolved, BTreeMap<char, String>) {
    let mut r = Resolved::default();
    let a = add(&mut r, assertion(1));
    let mut b = assertion(2);
    b.author = "codex:second".into();
    let mut q = direct(passage(1, "Include stable IDs.", [0, 19]));
    q.kinds.push("constraint".into());
    b.cites.push(q);
    let b = add(&mut r, b);
    r.entries.insert(task(3), BTreeSet::new());
    let mut d = assertion(4);
    d.subject.target = D.into();
    d.cites = vec![link(&a, "serves"), link(&b, "serves")];
    let d = add(&mut r, d);
    let mut s = assertion(5);
    s.subject.target = S.into();
    let later = passage(2, "Write JSON instead of CSV.", [0, 26]);
    s.cites = vec![direct(later.clone())];
    s.changes.push(Change {
        relation: "supersedes".into(),
        earlier: passage(0, P, [28, 37]),
        later,
    });
    let s = add(&mut r, s);
    let mut t = assertion(6);
    t.cites = vec![link(&d, "shaped_by")];
    let t = add(&mut r, t);
    (
        r,
        BTreeMap::from([('A', a), ('B', b), ('D', d), ('S', s), ('T', t)]),
    )
}
fn affected(v: Value) -> Query {
    Query::affected(v.to_string().as_bytes()).unwrap()
}
fn behind(n: usize, entry: Option<&str>) -> Query {
    Query::Behind {
        task: task(n),
        entry: entry.map(String::from),
    }
}
fn rows<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().unwrap()
}
#[test]
fn intent_walk_correction() {
    let (r, h) = graph();
    let key = |c| {
        let f = &r.facts[&h[&c]];
        json!({"task":f.owner,"target":f.statement.subject.target})
    };
    let keys = |cs: &str| cs.chars().map(key).collect::<Vec<_>>();
    for (query, works, statements, passages, recheck) in [
        (behind(6, None), "ABDT", "ABDST", "PQFR", ""),
        (affected(json!({"id":PI})), "ABDT", "ABDST", "PQFR", ""),
        (affected(json!({"id":QI})), "BDT", "BDST", "PQFR", ""),
        (affected(json!({"id":RI})), "S", "ABDST", "PQFR", "ABDT"),
        (behind(4, Some(D)), "ABD", "ABDS", "PQFR", ""),
        (behind(4, None), "", "", "", ""),
        (behind(3, None), "", "", "", ""),
        (
            Query::inspect(h[&'A'].clone(), b"").unwrap(),
            "A",
            "A",
            "P",
            "",
        ),
    ] {
        let v = read(&r, query, AT).unwrap();
        assert_eq!(
            rows(&v, "works")
                .iter()
                .map(|x| x["key"].clone())
                .collect::<Vec<_>>(),
            keys(works)
        );
        assert_eq!(v["work_count"], works.len());
        assert_eq!(rows(&v, "reassess"), keys(recheck));
        assert_eq!(v["reassess_count"], recheck.len());
        let changes = if statements.contains('S') {
            json!([{"statement_hash":h[&'S'],"relation":"supersedes","earlier_id":FI,"later_id":RI}])
        } else {
            json!([])
        };
        assert_eq!(v["changes"], changes);
        let expected = statements
            .chars()
            .map(|c| json!({"hash":h[&c],"value":r.facts[&h[&c]].statement}))
            .collect::<Vec<_>>();
        assert_eq!(rows(&v, "statements"), expected);
        assert_eq!(rows(&v, "passages").len(), passages.len());
        for (label, id, text) in [
            ('P', PI, P),
            ('Q', QI, "Include stable IDs."),
            ('F', FI, "write CSV"),
            ('R', RI, "Write JSON instead of CSV."),
        ] {
            if !passages.contains(label) {
                continue;
            }
            let p = rows(&v, "passages").iter().find(|p| p["id"] == id).unwrap();
            let reporters = statements
                .chars()
                .filter(|c| {
                    r.facts[&h[c]]
                        .statement
                        .passages()
                        .any(|p| p.quote.as_deref() == Some(text))
                })
                .map(|c| h[&c].clone())
                .collect::<BTreeSet<_>>();
            assert_eq!(
                rows(p, "evidence")
                    .iter()
                    .map(|x| x["statement_hash"].as_str().unwrap().to_owned())
                    .collect::<BTreeSet<_>>(),
                reporters
            );
            assert_eq!(rows(p, "evidence").len(), reporters.len());
            for e in rows(p, "evidence") {
                assert_eq!(e["quote"], text);
                assert_eq!(e["speaker_check"], "unchecked");
                assert_eq!(e["byte_check"], "unverified");
            }
            assert_eq!(
                rows(p, "uses").len(),
                if label == 'F' { 0 } else { reporters.len() }
            );
        }
        assert_eq!(v["coverage"]["complete"], true);
        assert_eq!(v["warnings"], json!([]));
    }
    assert_eq!(
        read(&r, behind(4, None), AT).unwrap()["entries"],
        json!([{"task":task(4),"target":D,"citation_count":1}])
    );
    let mut simple = r;
    let mut s = simple.facts.remove(&h[&'S']).unwrap().statement;
    s.changes.clear();
    add(&mut simple, s);
    let v = read(&simple, affected(json!({"id":RI})), AT).unwrap();
    assert_eq!(v["work_count"], 1);
    assert_eq!(v["works"][0]["key"], json!({"task":task(5),"target":S}));
    assert_eq!(v["changes"], json!([]));
    assert_eq!(v["reassess"], json!([]));
    assert_eq!(v["reassess_count"], 0);
}

#[test]
fn intent_walk_selectors() {
    let (mut r, h) = graph();
    let address = passage(0, P, [0, 38]).address;
    let all = read(&r, affected(json!({"id":PI})), AT).unwrap();
    for v in [
        json!({"id":SHORT}),
        json!(address),
        json!({"sources":sample()["sources"],"source":0,"range":[0,38]}),
    ] {
        assert_eq!(read(&r, affected(v), AT).unwrap(), all);
    }
    assert!(rows(&all, "passages").iter().any(|p| p["handle"] == SHORT));
    for v in [
        json!({"id":"p-2"}),
        json!({"id":PI,"of":[]}),
        json!({"sources":sample()["sources"],"source":1,"range":[0,2]}),
    ] {
        assert!(Query::affected(v.to_string().as_bytes()).is_err());
    }
    assert!(matches!(
        read(&r, affected(json!({"id":digest(b"absent")})), AT),
        Err(Failure::Reference)
    ));
    assert!(matches!(
        read(&r, behind(4, Some(S)), AT),
        Err(Failure::Reference)
    ));
    let mut other = passage(0, P, [0, 1]).address;
    let mut ids = BTreeMap::from([
        (PI.to_owned(), &address),
        (format!("{}f{}", &PI[..23], "0".repeat(47)), &other),
    ]);
    assert!(matches!(
        index::lookup(&ids, SHORT),
        Err(Failure::Ambiguous)
    ));
    assert_eq!(index::handle(&ids, PI), format!("{SHORT}3"));
    ids.clear();
    other.range = [38, 42];
    assert_eq!(
        read(&r, affected(json!(other)), AT).unwrap()["work_count"],
        0
    );
    other.range = [37, 42];
    assert_eq!(
        read(&r, affected(json!(other)), AT).unwrap()["work_count"],
        4
    );
    let mut x = assertion(7);
    x.cites = vec![direct(passage(3, P, [0, 38]))];
    x.context = vec![passage(0, P, [0, 38])];
    add(&mut r, x);
    assert_eq!(
        read(&r, affected(json!({"id":PI})), AT).unwrap()["work_count"],
        4
    );
    r.gaps.insert(Gap {
        kind: "project_unavailable",
        project: Some("other".into()),
        ..Default::default()
    });
    assert!(matches!(
        read(&r, affected(json!({"id":SHORT})), AT),
        Err(Failure::Incomplete)
    ));
    let partial = read(&r, affected(json!({"id":PI})), AT).unwrap();
    assert_eq!(partial["coverage"]["complete"], false);
    assert!(
        rows(&partial, "passages")
            .iter()
            .all(|x| x.get("handle").is_none())
    );
    r.facts.remove(&h[&'D']);
    let broken = read(&r, behind(6, None), AT).unwrap();
    assert!(
        rows(&broken["coverage"], "gaps")
            .iter()
            .any(|x| x["kind"] == "missing_statement")
    );
}
#[test]
fn intent_walk_checks_and_splits() {
    let (mut r, h) = graph();
    let mut other = assertion(7);
    other.cites = vec![direct(passage(0, &format!("{P}!"), [0, 38]))];
    add(&mut r, other);
    for (text, marks, check, disagree) in [
        (P, "unknown", "verified", false),
        (P, "yes", "verified", true),
        ("not a match", "unknown", "mismatch", false),
    ] {
        let mut supplied = json!({"sources":sample()["sources"]});
        supplied["sources"][0]["text"] = json!(text);
        supplied["sources"][0]["marks_pastes"] = json!(marks);
        let q = Query::inspect(h[&'A'].clone(), supplied.to_string().as_bytes()).unwrap();
        let v = read(&r, q, AT).unwrap();
        assert_eq!(rows(&v, "passages").len(), 1);
        assert!(
            v["warnings"][0]
                .as_str()
                .unwrap()
                .starts_with("possible split ")
        );
        let e = &v["passages"][0]["evidence"][0];
        assert_eq!(e["byte_check"], check);
        assert_eq!(e["speaker_check"], "unchecked");
        assert_eq!(e["claim_disagreement"], disagree);
        assert!(!v.to_string().contains("not a match"));
    }
    let mut w = assertion(8);
    let mut p = passage(9, P, [0, 38]);
    p.address.exact = format!("hmac-{}", digest(b"one"));
    p.quote = None;
    p.withheld = Some(format!("hmac-{}", digest(b"two")));
    w.cites = vec![direct(p)];
    let hash = add(&mut r, w);
    let v = read(&r, Query::inspect(hash, b"").unwrap(), AT).unwrap();
    assert_eq!(v["coverage"]["gaps"][0]["kind"], "withheld");
    assert_eq!(v["passages"][0]["evidence"][0]["byte_check"], "withheld");
    assert!(!v.to_string().contains(P));
}
#[test]
fn intent_walk_history_and_cycle() {
    let (mut r, h) = graph();
    let mut old = assertion(1);
    old.subject.commit = "2".repeat(40);
    let old = add(&mut r, old);
    r.facts.get_mut(&old).unwrap().state = "changed";
    let mut foreign = assertion(7);
    foreign.subject.task = "far-111111".into();
    foreign.subject.repo = "far".into();
    foreign.subject.path = "far/tasks/far-111111.md".into();
    foreign.subject.target = S.into();
    add(&mut r, foreign);
    let mut resolution = assertion(4);
    resolution.subject.target = S.into();
    add(&mut r, resolution);
    let v = read(&r, affected(json!({"id":PI})), AT).unwrap();
    assert_eq!(v["work_count"], 6);
    assert_eq!(rows(&v, "works").len(), 7);
    assert!(rows(&v, "works").iter().any(|w| w["state"] == "changed"));
    assert_eq!(
        rows(&read(&r, behind(4, None), AT).unwrap(), "entries").len(),
        2
    );
    // A cycle cannot be created with genuine content hashes.
    r.facts
        .get_mut(&h[&'A'])
        .unwrap()
        .statement
        .cites
        .push(link(&h[&'T'], "serves"));
    let v = read(&r, behind(6, None), AT).unwrap();
    assert_eq!(v["work_count"], 4);
    assert!(v["warnings"].to_string().contains("cycle"));
}

// Synthetic isomorphism of the pinned model graph. Group disjoint intervals by
// occurrence, compress gaps to one code point, preserve every selection length.
#[test]
fn intent_walk_model_parity() {
    let mut r = Resolved::default();
    let mut roots = vec![];
    let mut nodes = vec![];
    for (turn, lengths) in [
        vec![186, 155],
        vec![79, 208, 58, 5, 28, 25, 194],
        vec![8, 59, 110, 98, 32, 56],
    ]
    .iter()
    .enumerate()
    {
        let field = "x".repeat(lengths.iter().sum::<usize>() + lengths.len());
        let mut start = 0;
        for &n in lengths {
            let p = passage(turn, &field, [start, start + n]);
            let mut s = assertion(nodes.len() + 1);
            s.cites = vec![direct(p.clone())];
            nodes.push(add(&mut r, s));
            roots.push(p);
            start += n + 1;
        }
    }
    for (n, deps) in [
        (16, (0..15).collect::<Vec<_>>()),
        (17, vec![8, 11]),
        (18, vec![12, 13, 14, 16]),
    ] {
        let mut s = assertion(n);
        s.cites = deps
            .iter()
            .map(|&d| link(&nodes[d], if d == 16 { "serves" } else { "shaped_by" }))
            .collect();
        nodes.push(add(&mut r, s));
    }
    let mut old = roots[12].clone();
    let a = old.address.range[0];
    old.address.range = [a + 14, a + 27];
    old.quote = Some("x".repeat(13));
    let next = passage(3, &"y".repeat(68), [0, 68]);
    let mut report = assertion(19);
    report.cites = vec![direct(next.clone())];
    report.changes.push(Change {
        relation: "supersedes".into(),
        earlier: old.clone(),
        later: next.clone(),
    });
    nodes.push(add(&mut r, report));
    roots.push(next);
    for (source, expected) in [
        (0, vec![0, 15]),
        (8, vec![8, 15, 16, 17]),
        (11, vec![11, 15, 16, 17]),
        (12, vec![12, 15, 17]),
        (15, vec![18]),
    ] {
        let v = read(&r, affected(json!(roots[source].address)), AT).unwrap();
        let actual = rows(&v, "works")
            .iter()
            .map(|w| w["statement_hash"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            actual,
            expected.iter().map(|&d| nodes[d].as_str()).collect()
        );
        if source == 12 {
            assert_eq!(v["changes"][0]["earlier_id"], old.address.id().unwrap());
        }
    }
    for (n, expected) in [
        (16, (0..15).collect::<Vec<_>>()),
        (17, vec![8, 11]),
        (18, vec![8, 11, 12, 13, 14]),
    ] {
        let v = read(&r, behind(n, None), AT).unwrap();
        let work: BTreeSet<_> = rows(&v, "works")
            .iter()
            .map(|w| w["statement_hash"].as_str().unwrap())
            .collect();
        let actual = rows(&v, "passages")
            .iter()
            .filter(|p| {
                rows(p, "uses")
                    .iter()
                    .any(|u| work.contains(u["statement_hash"].as_str().unwrap()))
            })
            .map(|p| p["id"].as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            actual,
            expected
                .iter()
                .map(|&d| roots[d].address.id().unwrap())
                .collect()
        );
    }
    let mut tampered = json!({"sources":sample()["sources"]});
    tampered["sources"][0]["text"] = json!(format!("{}z", "x".repeat(342)));
    let q = Query::inspect(nodes[0].clone(), tampered.to_string().as_bytes()).unwrap();
    assert_eq!(
        read(&r, q, AT).unwrap()["passages"][0]["evidence"][0]["byte_check"],
        "mismatch"
    );
}
#[test]
fn intent_walk_alternative_reports() {
    let (mut r, h) = graph();
    let earlier = r.facts[&h[&'S']].statement.changes[0].later.clone();
    for (n, relation, old) in [
        (7, "supersedes", earlier),
        (8, "conflicts_with", passage(0, P, [28, 37])),
        (9, "supersedes", passage(0, P, [28, 37])),
    ] {
        let mut s = assertion(n);
        let later = passage(n, "z", [0, 1]);
        s.cites = vec![direct(later.clone())];
        if n == 8 {
            s.basis = "inferred".into();
            s.reading = Some("Compare alternatives".into());
        }
        s.changes.push(Change {
            relation: relation.into(),
            earlier: old,
            later,
        });
        add(&mut r, s);
    }
    let v = read(&r, behind(6, None), AT).unwrap();
    assert_eq!(rows(&v, "changes").len(), 4);
    assert_eq!(v["work_count"], 4);
    for (n, count) in [(7, 5), (8, 0), (9, 4)] {
        let v = read(&r, affected(json!(passage(n, "z", [0, 1]).address)), AT).unwrap();
        assert_eq!(v["reassess_count"], count);
        assert_eq!(v["work_count"], 1);
    }
}
