use super::*;
use crate::model::Task;
use serde_json::{Value, json};

pub(super) const P: &str = "Keep the export offline and write CSV.";
pub(super) const A: &str = "demo-000001";
pub(super) const D: &str = "0a000000-0000-4000-8000-000000000002";
pub(super) const REQUEST: &[u8] = include_bytes!("../../tests/fixtures/intent/record.json");
pub(super) fn task() -> Task {
    let raw = format!(
        "---\nid: {A}\ntitle: Portability\nstatus: todo\npriority: 2\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: []\ntags: []\n---\n\n{P}\n"
    );
    crate::format::parse_physical(&raw, "demo")
        .unwrap()
        .assemble(vec![])
}
pub(super) fn sample() -> Value {
    serde_json::from_slice(REQUEST).unwrap()
}
pub(super) fn statement(v: Value) -> Result<Statement> {
    let req = RecordRequest::parse(&serde_json::to_vec(&v).unwrap())?;
    req.resolve(subject())
}
pub(super) fn subject() -> Subject {
    Subject {
        task: A.into(),
        target: "formulation".into(),
        fingerprint: fingerprint(&task(), "formulation").unwrap(),
        repo: "demo".into(),
        commit: "1".repeat(40),
        path: format!("demo/tasks/{A}.md"),
    }
}
#[test]
fn intent_codec_grounding() {
    let s = statement(sample()).unwrap();
    let bytes = encode(&s).unwrap();
    assert_eq!(
        s.subject.fingerprint,
        "sha256:b1b8d92d04d96af29109cae04680546d27b376a1b28a81bfe224e36f0d001c00"
    );
    assert_eq!(bytes.len(), 651);
    assert_eq!(
        digest(&bytes),
        "sha256:2cce61dfc7970344587dc2128ea320478584f314dcb1d32354493ca64ad10673"
    );
    let stored = decode(&bytes).unwrap();
    let p = stored.passages().next().unwrap();
    assert_eq!(
        p.address.id().unwrap(),
        "sha256:2e128e2c0160359932b08395dc2cf94cfc79f86b3d3d1c35e2ca15e5c518091e"
    );
    assert_eq!(p.quote.as_deref(), Some(P));
    let mut changed = sample();
    changed["sources"][0]["text"] = json!(format!("{P}x"));
    let other = statement(changed).unwrap();
    assert!(
        !p.address
            .overlaps(&other.passages().next().unwrap().address)
    );
    let mut raw = bytes.clone();
    raw.push(b'\n');
    assert!(decode(&raw).is_err());
}
#[test]
fn intent_codec_rejects_forged_or_ambiguous_evidence() {
    for (pointer, value) in [
        ("/statement/version", json!(2)),
        ("/statement/cites/0/kinds", json!(["goal", "constraint"])),
        ("/statement/cites/0/kinds", json!(["goal", "goal"])),
        ("/statement/cites/0/kinds", json!(["correction"])),
        ("/statement/cites/0/to/range", json!([1, 1])),
        ("/statement/cites/0/to/range", json!([0, 39])),
        ("/statement/basis", json!("inferred")),
        ("/sources/0/of", json!(["turn", "codex", "demo", -1])),
        ("/sources/0/path", json!("body")),
        ("/sources/0/marks_pastes", Value::Null),
        (
            "/statement/cites/0/to",
            json!({"statement":digest(b"x"),"source":0,"range":[0,1]}),
        ),
    ] {
        let mut v = sample();
        *v.pointer_mut(pointer).unwrap() = value;
        assert!(statement(v).is_err(), "{pointer}");
    }
    for speaker in ["agent", "tool", "harness"] {
        let mut v = sample();
        v["sources"][0]["speaker"] = json!(speaker);
        v["sources"][0]["marks_pastes"] = json!("yes");
        assert!(matches!(statement(v), Err(Failure::Source)));
    }
    let mut v = sample();
    v["sources"][0]["key"] = json!("unused");
    assert!(statement(v).is_err());
    let raw = std::str::from_utf8(REQUEST)
        .unwrap()
        .replace("\"source\": 0", "\"source\": 0,\"source\": 0");
    assert!(RecordRequest::parse(raw.as_bytes()).is_err());
}
#[test]
fn intent_codec_unicode_and_claims() {
    let mut v = sample();
    v["sources"][0]["text"] = json!("a\u{301}𠮷a\u{301}𠮷");
    v["statement"]["cites"][0]["to"]["range"] = json!([1, 3]);
    v["statement"]["context"] = json!([{"source":0,"range":[3,5]},{"source":0,"range":[2,5]}]);
    let s = statement(v.clone()).unwrap();
    let p = s.passages().next().unwrap();
    assert_eq!(p.quote.as_deref(), Some("\u{301}𠮷"));
    assert!(!p.address.overlaps(&s.context[0].address));
    assert!(p.address.overlaps(&s.context[1].address));
    v["sources"][0]["marks_pastes"] = json!("no");
    let other = statement(v).unwrap();
    assert_eq!(other.context[0].address, s.context[0].address);
    let mut bad = serde_json::to_value(s).unwrap();
    bad["context"][0]["marks_pastes"] = json!("yes");
    assert!(decode(&canonical(&bad).unwrap()).is_err());
}
#[test]
fn intent_codec_bounds_and_escapes() {
    assert_eq!(
        canonical(&json!({"z":"/","a":"\u{8}\u{c}\n\r\t\\b"})).unwrap(),
        br#"{"a":"\u0008\u000c\n\r\t\\b","z":"/"}"#
    );
    let mut v = json!(true);
    for _ in 0..64 {
        v = json!([v]);
    }
    assert!(canonical(&v).is_ok());
    assert!(canonical(&json!([v])).is_err());
    assert!(canonical(&json!("x".repeat(1_048_574))).is_ok());
    assert!(canonical(&json!("x".repeat(1_048_575))).is_err());
}
#[test]
fn intent_codec_entry_projection() {
    let mut t = task();
    let a = fingerprint(&t, "formulation").unwrap();
    t.updated = "2026-12-14T12:12:12Z".into();
    assert_eq!(a, fingerprint(&t, "formulation").unwrap());
    t.body.push('!');
    assert_ne!(a, fingerprint(&t, "formulation").unwrap());
    let e=crate::entries::parse_entry_line(&format!(r#"{D} {{"type":"decision","at":"2026-11-22T08:00:00Z","by":"scope","subject":{{"scope":null}},"data":{{"kind":"drop","origin":"scope","text":"test"}}}}"#)).unwrap();
    let before = crate::entries::serialize_entry_line(&e);
    t.entries.push(e);
    let obj = entry_object(&t.entries[0]).unwrap();
    assert_eq!(obj["subject"], json!({}));
    assert_eq!(
        fingerprint(&t, D).unwrap(),
        digest(&canonical(&json!([D, obj])).unwrap())
    );
    assert_eq!(crate::entries::serialize_entry_line(&t.entries[0]), before);
    assert!(before.contains("\"scope\":null"));
}

#[test]
fn intent_codec_changes_and_context() {
    let mut v = sample();
    v["sources"].as_array_mut().unwrap().push(json!({"of":["thought","thought:0123456789abcdef0123456789abcdef",1],"path":"body","text":"format?","speaker":"agent","marks_pastes":"yes"}));
    assert!(statement(v.clone()).is_err());
    v["statement"]["context"] = json!([{"source":1,"range":[0,7]}]);
    let s = statement(v.clone()).unwrap();
    assert_eq!(s.context[0].speaker, "agent");
    v["statement"]["changes"] = json!([{"relation":"supersedes","earlier":{"source":1,"range":[0,7]},"later":{"source":0,"range":[0,38]}}]);
    assert!(matches!(statement(v.clone()), Err(Failure::Source)));
    v["sources"][1]["speaker"] = json!("person");
    assert!(statement(v.clone()).is_ok());
    v["statement"]["changes"][0]["relation"] = json!("conflicts_with");
    assert!(statement(v.clone()).is_err());
    v["statement"]["basis"] = json!("inferred");
    v["statement"]["reading"] = json!("compare selections");
    assert!(statement(v.clone()).is_ok());
    v["statement"]["changes"][0]["later"]["range"] = json!([0, 3]);
    assert!(statement(v).is_err());
}
#[test]
fn intent_codec_reserved_withheld() {
    let mut s = statement(sample()).unwrap();
    let statement::Link::Direct(p) = &mut s.cites[0].to else {
        unreachable!()
    };
    p.address.exact = format!("hmac-sha256:{}", "f".repeat(64));
    p.withheld = Some(format!("hmac-sha256:{}", "a".repeat(64)));
    assert!(!p.valid());
    p.quote = None;
    assert!(decode(&encode(&s).unwrap()).is_ok());
    let mut v = serde_json::to_value(&s).unwrap();
    v["cites"][0]["to"]["withheld"] = json!("sha256:bad");
    assert!(decode(&canonical(&v).unwrap()).is_err());
}
