use super::{
    Failure, RecordRequest,
    admission::prepare,
    capture::{Fact, Resolved},
    decode, digest,
    history::Pin,
    tests::{self, D, P, sample, task},
};
use serde_json::{Value, json};
fn pin() -> Pin {
    let s = tests::subject();
    Pin {
        path: s.path,
        commit: s.commit,
    }
}
fn parse(v: &Value) -> RecordRequest {
    RecordRequest::parse(v.to_string().as_bytes()).unwrap()
}

#[test]
fn intent_write_admission() {
    let mut v = sample();
    v["sources"][0]["text"] = json!(format!("{P} private-sentinel"));
    let r = Resolved::default();
    let t = task();
    let run = |v: &Value, t: &crate::model::Task| prepare(parse(v), t, pin(), "codex:demo", &r);
    let out = run(&v, &t).unwrap();
    assert_eq!(out.hash, digest(&out.bytes));
    assert_eq!(out.file, format!("intent-v1-{}.json", &out.hash[7..]));
    assert_eq!(out.subject.task, t.id.to_string());
    let s = decode(&out.bytes).unwrap();
    assert!(
        !std::str::from_utf8(&out.bytes)
            .unwrap()
            .contains("private-sentinel")
    );
    assert!(matches!(
        prepare(parse(&v), &t, pin(), "codex:other", &r),
        Err(Failure::Author)
    ));
    let mut split = t.clone();
    split.title = P[..12].into();
    split.body = P[12..].into();
    assert!(matches!(run(&v, &split), Err(Failure::Source)));
    let mut bad = v.clone();
    bad["statement"]["context"] = json!([{"source":0,"range":[39,55]}]);
    assert!(matches!(run(&bad, &t), Err(Failure::Source)));
    bad["sources"][0]["key"] = json!("never");
    assert!(RecordRequest::parse(bad.to_string().as_bytes()).is_err());
    for key in ["speaker", "marks_pastes"] {
        let mut omitted = v.clone();
        omitted["sources"][0].as_object_mut().unwrap().remove(key);
        assert!(matches!(
            RecordRequest::parse(omitted.to_string().as_bytes()),
            Err(Failure::Source)
        ));
    }
    let mut mixed = v;
    mixed["statement"]["cites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"serves","kinds":[],"to":{"statement":out.hash}}));
    mixed["statement"]["basis"] = json!("inferred");
    mixed["statement"]["reading"] = json!("Compare explicit constraints");
    assert!(matches!(run(&mixed, &t), Err(Failure::Reference)));
    let mut known = Resolved::default();
    known.facts.insert(
        out.hash.clone(),
        Fact {
            owner: t.id.to_string(),
            state: "current",
            statement: s,
        },
    );
    prepare(parse(&mixed), &t, pin(), "codex:demo", &known).unwrap();
    known.facts.get_mut(&out.hash).unwrap().state = "changed";
    assert!(matches!(
        prepare(parse(&mixed), &t, pin(), "codex:demo", &known),
        Err(Failure::Reference)
    ));
    known.facts.get_mut(&out.hash).unwrap().state = "current";
    mixed["statement"]
        .as_object_mut()
        .unwrap()
        .remove("reading");
    assert!(matches!(
        prepare(parse(&mixed), &t, pin(), "codex:demo", &known),
        Err(Failure::Input)
    ));
}
#[test]
fn intent_write_both_ends_in_one_entry() {
    let mut v = sample();
    let newer = "Write JSON instead of CSV.";
    let mut next = v["sources"][0].clone();
    next["of"][3] = json!(2);
    next["text"] = json!(newer);
    v["sources"].as_array_mut().unwrap().push(next);
    let later = json!({"source":1,"range":[0,26]});
    v["statement"]["target"] = json!(D);
    v["statement"]["cites"][0]["to"] = later.clone();
    v["statement"]["changes"] =
        json!([{"relation":"supersedes","earlier":{"source":0,"range":[28,37]},"later":later}]);
    for (text, accept) in [
        ("write CSV", false),
        (newer, false),
        ("write CSV → Write JSON instead of CSV.", true),
    ] {
        let mut t = task();
        t.title = newer.into();
        let data = json!({"type":"decision","at":"2026-11-22T08:00:00Z","by":"scope","subject":{"scope":null},"data":{"kind":"drop","origin":"scope","text":text}});
        t.entries
            .push(crate::entries::parse_entry_line(&format!("{D} {data}")).unwrap());
        let x = prepare(parse(&v), &t, pin(), "codex:demo", &Resolved::default());
        assert_eq!(x.is_ok(), accept);
    }
}
