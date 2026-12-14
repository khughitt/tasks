mod common;
use common::{TestEnv, git};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Output,
};
const A: &str = "demo-000001";
const B: &str = "demo-000002";
const C: &str = "demo-000003";
const D: &str = "demo-000004";
const S: &str = "demo-000005";
const T: &str = "demo-000006";
const DEC: &str = "0a000000-0000-4000-8000-000000000002";
const CLAR: &str = "0a000000-0000-4000-8000-000000000001";
const P: &str = "Keep the export offline and write CSV.";
const Q: &str = "Include stable IDs.";
const R: &str = "Write JSON instead of CSV.";
const SHORT: &str = "p-2e128e2c01603599";
const SECRET: &str = "NEVER-PERSIST-THIS-SENTINEL";
const GUARD: &str = "--expect-task-revision";
const CAP: usize = 2_097_152;

fn project(env: &mut TestEnv, prefix: &str) -> PathBuf {
    let root = env.init(prefix);
    git(&root, &["init", "-b", "main"]);
    append(&root.join("tasks/.config.toml"), "\n[git]\ncommit = true\n");
    root
}
fn append(path: &Path, s: &str) {
    use std::io::Write;
    fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(s.as_bytes())
        .unwrap();
}
fn save(root: &Path) {
    git(root, &["add", "tasks"]);
    git(root, &["commit", "-qm", "fixture"])
}
fn path(root: &Path, id: &str) -> PathBuf {
    root.join(format!("tasks/{id}.md"))
}
fn revision(root: &Path, id: &str) -> String {
    format!("{:x}", Sha256::digest(fs::read(path(root, id)).unwrap()))
}
fn seed(root: &Path, id: &str, body: &str) {
    let text = format!(
        "---\nid: {id}\ntitle: Portability\nstatus: todo\npriority: 2\ncreated: 2026-08-29T14:02:11Z\nupdated: 2026-08-29T14:02:11Z\ndepends: []\ntags: []\n---\n\n{body}\n"
    );
    fs::write(path(root, id), text).unwrap();
}
fn solo() -> (TestEnv, PathBuf) {
    let mut env = TestEnv::new();
    let root = project(&mut env, "demo");
    seed(&root, A, P);
    save(&root);
    (env, root)
}
fn decision(env: &TestEnv, root: &Path, id: &str, entry: &str, text: &str) {
    env.json(
        root,
        &[
            "decision",
            "open",
            id,
            "--id",
            entry,
            "--kind",
            "drop",
            "--origin",
            "scope",
            "--text",
            text,
            "--by",
            "scope",
            "--source",
            "note:2026-11-10T08:00:00Z",
            "--opened-at",
            "2026-11-10T08:00:00Z",
        ],
    );
}
fn request() -> Value {
    serde_json::from_str(include_str!("fixtures/intent/record.json")).unwrap()
}
fn source(pos: usize, text: &str) -> Value {
    let mut s = request()["sources"][0].clone();
    s["of"][3] = json!(pos);
    s["text"] = json!(text);
    s
}
fn correction() -> Value {
    let mut s = request();
    let later = json!({"source":1,"range":[0,26]});
    s["sources"] = json!([source(0, P), source(2, R)]);
    s["statement"]["target"] = json!(CLAR);
    s["statement"]["cites"] = json!([{"role":"shaped_by","to":later,"kinds":[]}]);
    s["statement"]["changes"] =
        json!([{"relation":"supersedes","earlier":{"source":0,"range":[28,37]},"later":later}]);
    s
}
fn links(role: &str, targets: &[&str], entry: &str) -> Value {
    let mut v = request();
    v["sources"] = json!([]);
    v["statement"]["target"] = json!(entry);
    v["statement"]["cites"] = Value::Array(
        targets
            .iter()
            .map(|h| json!({"role":role,"to":{"statement":h},"kinds":[]}))
            .collect(),
    );
    v
}
fn pipe(env: &TestEnv, root: &Path, args: &[&str], bytes: impl Into<Vec<u8>>) -> Output {
    let out = env
        .cmd(root)
        .args(args)
        .env("CODEX_THREAD_ID", "demo")
        .write_stdin(bytes)
        .output()
        .unwrap();
    for buf in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(buf).contains(SECRET))
    }
    out
}
fn ok(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn err(out: Output, kind: &str) {
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    let e: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(e["error"]["kind"], kind, "{e}");
    if kind == "intent_input" {
        assert_eq!(e["error"]["detail"], "Invalid intent input")
    }
}
fn publish(env: &TestEnv, root: &Path, id: &str, v: Value) -> String {
    let out = ok(pipe(
        env,
        root,
        &["intent", "record", id, GUARD, &revision(root, id)],
        v.to_string(),
    ));
    assert_eq!(out["warnings"], json!([]));
    let file = out["file"].as_str().unwrap();
    let bytes = fs::read(root.join("tasks/files").join(id).join(file)).unwrap();
    let hash = format!("{:x}", Sha256::digest(&bytes));
    assert_eq!(file, format!("intent-v1-{hash}.json"));
    assert_eq!(out["statement_hash"], format!("sha256:{hash}"));
    assert!(!bytes.ends_with(b"\n"));
    assert!(!String::from_utf8_lossy(&bytes).contains(SECRET));
    let show = env.json(root, &["show", id]);
    assert_eq!(show["task_revision"], revision(root, id));
    let notes = show["task"]["notes"].as_array().unwrap();
    let stamp = notes.last().unwrap();
    assert_eq!(stamp["text"], out["statement_hash"]);
    assert_eq!(stamp["harness_session"], "codex:demo");
    assert!(
        notes[notes.len() - 2]["text"]
            .as_str()
            .unwrap()
            .starts_with("attached: intent-v1-")
    );
    format!("sha256:{hash}")
}
fn ids(v: &Value, field: &str) -> BTreeSet<String> {
    v[field]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| {
            w.get("key").unwrap_or(w)["task"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}
fn rows(v: &Value, works: &[&str], passages: usize, changes: usize) {
    assert_eq!(
        ids(v, "works"),
        works.iter().map(|s| s.to_string()).collect()
    );
    assert_eq!(v["work_count"], works.len());
    assert_eq!(v["passages"].as_array().unwrap().len(), passages);
    assert_eq!(v["changes"].as_array().unwrap().len(), changes);
}
#[test]
fn intent_consumer_trace() {
    let mut env = TestEnv::new();
    let root = project(&mut env, "demo");
    let dir = &root;
    for (id, text) in [
        (A, P),
        (B, &format!("{P} {Q}")),
        (C, "Review deployment"),
        (D, "Decision"),
        (S, "Clarification"),
        (T, "Upload JSON with stable IDs"),
        ("demo-000007", "Unrelated prerequisite"),
    ] {
        seed(dir, id, text)
    }
    save(dir);
    decision(&env, dir, D, DEC, "Serve both goals");
    decision(&env, dir, S, CLAR, &format!("write CSV → {R}"));
    env.json(dir, &["edit", C, "--parent", A]);
    env.json(dir, &["dep", T, "--on", "demo-000007"]);
    let a = publish(&env, dir, A, request());
    let mut b = request();
    b["sources"] = json!([source(0, P), source(1, Q)]);
    b["statement"]["cites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"shaped_by","to":{"source":1,"range":[0,19]},"kinds":["constraint"]}));
    let b = publish(&env, dir, B, b);
    let d = publish(&env, dir, D, links("serves", &[&a, &b], DEC));
    let s = publish(&env, dir, S, correction());
    let _t = publish(&env, dir, T, links("shaped_by", &[&d], "formulation"));
    let behind = env.json(dir, &["intent", "behind", T]);
    let selector = json!({"id":SHORT}).to_string();
    let affected = ok(pipe(&env, dir, &["intent", "affected"], &*selector));
    for v in [&behind, &affected] {
        rows(v, &[A, B, D, T], 4, 1);
        assert_eq!(v["coverage"]["complete"], true);
        assert_eq!(v["coverage"]["scanned"][0]["record_count"], 7);
        assert_eq!(
            v["coverage"]["scanned"][0]["pins"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert!(v["coverage"]["scanned"][0]["commit"].is_string());
        assert_eq!(v["changes"][0]["statement_hash"], s);
        assert_eq!(v["works"][2]["key"]["target"], DEC);
        assert!(
            v["works"]
                .as_array()
                .unwrap()
                .iter()
                .all(|w| w["state"] == "current")
        );
    }
    for wide in [false, true] {
        let mut args = vec!["intent", "behind", D, "--entry", DEC];
        if wide {
            args.push("--all-projects")
        }
        let v = env.json(dir, &args);
        rows(&v, &[A, B, D], 4, 1);
        assert_eq!(v["changes"], behind["changes"]);
    }
    let old = env.json(dir, &["intent", "behind", D]);
    rows(&old, &[], 0, 0);
    assert_eq!(old["entries"][0]["citation_count"], 1);
    let from_r = ok(pipe(
        &env,
        dir,
        &["intent", "affected"],
        json!({"id":behind["changes"][0]["later_id"]}).to_string(),
    ));
    rows(&from_r, &[S], 4, 1);
    assert_eq!(
        ids(&from_r, "reassess"),
        [A, B, D, T].map(String::from).into()
    );
    let inspect = env.json(dir, &["intent", "inspect", &a]);
    rows(&inspect, &[A], 1, 0);
    assert_eq!(inspect["passages"][0]["handle"], SHORT);
    rows(&env.json(dir, &["intent", "behind", C]), &[], 0, 0);
    for (args, stdin, has_change) in [
        (vec!["--pretty", "intent", "behind", T], "", true),
        (vec!["--pretty", "intent", "affected"], &*selector, true),
        (vec!["--pretty", "intent", "inspect", &a], "", false),
    ] {
        let out = pipe(&env, dir, &args, stdin);
        assert!(out.status.success(), "{out:?}");
        let pretty = String::from_utf8(out.stdout).unwrap();
        for needle in [SHORT, P, "unchecked"] {
            assert!(pretty.contains(needle), "{pretty}")
        }
        for needle in [R, S, "[28,37)"] {
            assert_eq!(pretty.contains(needle), has_change, "{pretty}")
        }
    }
    // Captured by the test runner unless --nocapture is requested. Only synthetic passages.
    let compact = |v: &Value| {
        json!({
            "query":v["query"], "works":v["works"],"passages":v["passages"],
            "changes":v["changes"],"reassess":v["reassess"],"coverage":v["coverage"],
            "statement_hashes":v["statements"].as_array().unwrap().iter().map(|s|&s["hash"]).collect::<Vec<_>>()
        })
    };
    let candidate = env.json(dir, &["intent", "behind", C]);
    let demo = json!({
        "basis":"Synthetic CLI test only. Commit pins belong to disposable repositories. Keys, source locators, statement values, hashes and evidence retained. No live authorization.",
        "sources":[source(0,P),source(1,Q),source(2,R)],
        "formulations": { (A):P,(B):format!("{P} {Q}"),(C):"Review deployment",(D):"Decision",(S):"Clarification",(T):"Upload JSON with stable IDs" },
        "membership":[[A,C]],"prerequisites":[[T,"demo-000007"]],
        "entries":[[D,DEC,"Serve both goals"],[S,CLAR,format!("write CSV → {R}")]],
        "behind_T":behind,"behind_D_entry":compact(&env.json(dir,&["intent","behind",D,"--entry",DEC])),
        "affected_P":compact(&affected),"affected_R":compact(&from_r),"inspect_A":compact(&inspect),"behind_C":compact(&candidate)
    });
    println!("INTENT_TRACE {demo}");
    env.json(dir, &["note", A, "unrelated"]);
    assert_eq!(
        env.json(dir, &["intent", "behind", A])["works"][0]["state"],
        "current"
    );
    env.json(dir, &["edit", A, "--title", "Revised"]);
    assert_eq!(
        env.json(dir, &["intent", "behind", A])["works"][0]["state"],
        "changed"
    );
    assert_eq!(common::check_findings(&env, dir).0, 0);
}

#[cfg(debug_assertions)]
#[test]
fn intent_restart() {
    for (boundary, committed) in [("staged:1", false), ("saved", true), ("published:1", true)] {
        let (env, dir) = solo();
        let before = revision(&dir, A);
        let mut v = request();
        v["sources"][0]["text"] = json!(format!("{P} {SECRET}"));
        let out = env
            .cmd(&dir)
            .env("CODEX_THREAD_ID", "demo")
            .env("TASKS_ATTACH_STOP_AFTER", boundary)
            .args(["intent", "record", A, GUARD, &before])
            .write_stdin(v.to_string())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(86), "{out:?}");
        let scan = env.json(&dir, &["intent", "behind", A]);
        let task = env.json(&dir, &["show", A]);
        assert_eq!(task["task_revision"] != before, committed);
        assert_eq!(scan["work_count"], usize::from(committed));
        assert_eq!(
            scan["statements"].as_array().unwrap().len(),
            usize::from(committed)
        );
        let forward = ok(pipe(
            &env,
            &dir,
            &["intent", "affected"],
            json!({"sources":v["sources"],"source":0,"range":[0,38]}).to_string(),
        ));
        assert_eq!(forward["works"], scan["works"]);
        assert!(!fs::read_to_string(path(&dir, A)).unwrap().contains(SECRET));
        if committed {
            let h = scan["statements"][0]["hash"].as_str().unwrap();
            let bytes =
                fs::read(dir.join(format!("tasks/files/{A}/intent-v1-{}.json", &h[7..]))).unwrap();
            assert_eq!(format!("sha256:{:x}", Sha256::digest(&bytes)), h);
            assert!(!String::from_utf8_lossy(&bytes).contains(SECRET));
            env.json(&dir, &["commit"]);
            assert_eq!(
                env.json(&dir, &["intent", "inspect", h])["works"],
                scan["works"]
            );
        }
    }
}
#[test]
fn intent_help_and_admission() {
    let (env, dir) = solo();
    let show = env
        .cmd(&dir)
        .args(["intent", "record", "--help"])
        .output()
        .unwrap();
    assert!(show.status.success());
    let help = String::from_utf8(show.stdout).unwrap();
    assert!(
        help.contains("--expect-task-revision <SHA256>") && !help.contains("children-revision")
    );
    let rev = revision(&dir, A);
    for v in ["", "123", &rev.to_uppercase()] {
        let mut args = vec!["intent", "record", A];
        if !v.is_empty() {
            args.extend([GUARD, v])
        }
        assert_eq!(pipe(&env, &dir, &args, "").status.code(), Some(2));
    }
    let args = ["intent", "record", A, GUARD, &rev];
    let mut v = request();
    v["sources"][0]["text"] = json!(format!("{P} {SECRET}"));
    err(
        env.cmd(&dir)
            .args(args)
            .write_stdin(v.to_string())
            .output()
            .unwrap(),
        "intent_author",
    );
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", A, GUARD, &"0".repeat(64)],
            v.to_string(),
        ),
        "task_revision_mismatch",
    );
    let mut denied = v.clone();
    denied["statement"]["cites"][0]["to"]["range"] = json!([39, 45]);
    err(pipe(&env, &dir, &args, denied.to_string()), "intent_source");
    denied["sources"][0]["key"] = json!(SECRET);
    err(pipe(&env, &dir, &args, denied.to_string()), "intent_input");
    err(
        pipe(
            &env,
            &dir,
            &args,
            links(
                "serves",
                &[&format!("sha256:{}", "a".repeat(64))],
                "formulation",
            )
            .to_string(),
        ),
        "intent_reference",
    );
    assert_eq!(rev, revision(&dir, A));
    assert!(!dir.join(format!("tasks/files/{A}")).exists());
    append(&path(&dir, A), "uncommitted\n");
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", A, GUARD, &revision(&dir, A)],
            v.to_string(),
        ),
        "intent_subject",
    );
    save(&dir);
    append(
        &dir.join("tasks/.config.toml"),
        "\n[attachments]\nstore = \"tasks-private\"\nmax_bytes = 400\n",
    );
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", A, GUARD, &revision(&dir, A)],
            v.to_string(),
        ),
        "attachment_too_large",
    );
    let config = dir.join("tasks/.config.toml");
    fs::write(
        &config,
        fs::read_to_string(&config)
            .unwrap()
            .replace("= 400", "= 1024"),
    )
    .unwrap();
    publish(&env, &dir, A, v);
}
#[test]
fn intent_stdin_boundaries() {
    let (env, dir) = solo();
    let rev = revision(&dir, A);
    let padded = |v: Value, n| {
        let mut b = v.to_string().into_bytes();
        b.resize(n, b' ');
        b
    };
    let record = ["intent", "record", A, GUARD, &rev];
    for bytes in [vec![], vec![b' '], padded(request(), CAP + 1)] {
        err(pipe(&env, &dir, &record, bytes), "intent_input");
        assert_eq!(revision(&dir, A), rev);
    }
    let out = ok(pipe(&env, &dir, &record, padded(request(), CAP)));
    let hash = out["statement_hash"].as_str().unwrap();
    for (args, input, inspect) in [
        (vec!["intent", "affected"], json!({"id":SHORT}), false),
        (
            vec!["intent", "inspect", hash],
            json!({"sources":request()["sources"]}),
            true,
        ),
    ] {
        let empty = pipe(&env, &dir, &args, "");
        if inspect {
            assert_eq!(
                ok(empty)["passages"][0]["evidence"][0]["byte_check"],
                "unverified"
            )
        } else {
            err(empty, "intent_input")
        }
        err(pipe(&env, &dir, &args, "  "), "intent_input");
        err(
            pipe(&env, &dir, &args, padded(input.clone(), CAP + 1)),
            "intent_input",
        );
        let good = ok(pipe(&env, &dir, &args, padded(input, CAP)));
        assert_eq!(
            good["passages"][0]["evidence"][0]["byte_check"],
            if inspect { "verified" } else { "unverified" }
        );
    }
}

#[test]
fn intent_cross_project_boundaries() {
    let (mut env, dir) = solo();
    let other = project(&mut env, "old");
    let foreign = "old-112233";
    seed(&other, foreign, "Closed downstream");
    save(&other);
    let a = publish(&env, &dir, A, request());
    let _h = publish(&env, &other, foreign, links("serves", &[&a], "formulation"));
    let local = env.json(&dir, &["intent", "behind", foreign]);
    assert_eq!(local["coverage"]["gaps"][0]["kind"], "out_of_scope");
    assert_eq!(local["coverage"]["requested"], json!(["old"]));
    env.json(&other, &["done", foreign, "Finished"]);
    append(
        &other.join("tasks/.config.toml"),
        "\n[retired]\ndate = \"2026-10-04\"\nreason = \"closed\"\n",
    );
    let args = ["intent", "affected", "--all-projects"];
    let whole = ok(pipe(&env, &dir, &args, json!({"id":SHORT}).to_string()));
    rows(&whole, &[A, foreign], 1, 0);
    assert_eq!(whole["coverage"]["complete"], true);
    let wide = env.json(&dir, &["intent", "behind", foreign, "--all-projects"]);
    rows(&wide, &[A, foreign], 1, 0);
    let offline = env.init("missing");
    fs::remove_dir_all(&offline).unwrap();
    let address = whole["passages"][0]["address"].clone();
    let partial = ok(pipe(&env, &dir, &args, address.to_string()));
    assert_eq!(
        partial["coverage"]["requested"],
        json!(["demo", "missing", "old"])
    );
    assert_eq!(partial["coverage"]["scanned"].as_array().unwrap().len(), 2);
    assert_eq!(
        partial["coverage"]["gaps"],
        json!([{"kind":"project_unavailable","project":"missing"}])
    );
    err(
        pipe(&env, &dir, &args, json!({"id":SHORT}).to_string()),
        "intent_incomplete",
    );
    let pretty = pipe(
        &env,
        &dir,
        &["--pretty", "intent", "affected", "--all-projects"],
        address.to_string(),
    );
    assert!(
        String::from_utf8(pretty.stdout)
            .unwrap()
            .starts_with("Coverage gap")
    );
    assert!(!pretty.stderr.is_empty());
}
#[test]
fn intent_move_and_detach() {
    let (mut env, dir) = solo();
    let dst = project(&mut env, "dst");
    save(&dst);
    let hash = publish(&env, &dir, A, request());
    let moved = env.json(&dir, &["move", A, "--to", "dst"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let read = || env.json(&dir, &["intent", "behind", A, "--all-projects"]);
    let v = read();
    rows(&v, &[&moved], 1, 0);
    assert_eq!(v["coverage"]["gaps"], json!([]));
    assert_eq!(v["works"][0]["subject"]["task"], A);
    assert_eq!(v["works"][0]["state"], "current");
    let file = format!("intent-v1-{}.json", &hash[7..]);
    let p = dst.join("tasks/files").join(&moved).join(&file);
    let bytes = fs::read(&p).unwrap();
    env.json(&dst, &["detach", &moved, &file, "wrong citation"]);
    let none = read();
    rows(&none, &[], 0, 0);
    assert!(
        none["coverage"]["gaps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["kind"] == "detached")
    );
    ok(pipe(
        &env,
        &dst,
        &["attach", &moved, "-", "--name", &file],
        bytes,
    ));
    let reused = read();
    rows(&reused, &[&moved], 1, 0);
    assert_eq!(reused["coverage"]["complete"], false);
    fs::write(&p, SECRET).unwrap();
    let check = || {
        err(
            pipe(&env, &dst, &["intent", "behind", &moved], ""),
            "intent_corrupt",
        )
    };
    check();
    fs::remove_file(&p).unwrap();
    std::os::unix::fs::symlink(path(&dst, &moved), &p).unwrap();
    check();
}
#[test]
fn intent_entry_resolution_and_missing_fragment() {
    let (env, dir) = solo();
    decision(&env, &dir, A, CLAR, R);
    let rev = revision(&dir, A);
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", A, GUARD, &rev],
            correction().to_string(),
        ),
        "intent_source",
    );
    assert_eq!(rev, revision(&dir, A));
    let mut v = correction();
    v["statement"]["changes"] = json!([]);
    v["sources"] = json!([source(2, R)]);
    v["statement"]["cites"][0]["to"]["source"] = json!(0);
    let hash = publish(&env, &dir, A, v);
    let inspected = env.json(&dir, &["intent", "inspect", &hash]);
    rows(&inspected, &[A], 1, 0);
    assert_eq!(inspected["reassess_count"], 0);
    let answer = env.json(
        &dir,
        &[
            "decision",
            "answer",
            A,
            CLAR,
            "--decline",
            P,
            "--by",
            "reviewer",
        ],
    );
    assert!(
        fs::read_to_string(path(&dir, A))
            .unwrap()
            .contains(r#""scope":null"#)
    );
    assert_eq!(
        env.json(&dir, &["intent", "inspect", &hash])["works"][0]["state"],
        "current"
    );
    let target = answer["resolution"]["id"].as_str().unwrap();
    let mut resolution = request();
    resolution["statement"]["target"] = json!(target);
    publish(&env, &dir, A, resolution);
    let entries = env.json(&dir, &["intent", "behind", A]);
    assert_eq!(entries["entries"].as_array().unwrap().len(), 2);
    assert!(
        entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["citation_count"] == 1)
    );
    rows(
        &env.json(&dir, &["intent", "behind", A, "--entry", target]),
        &[A],
        1,
        0,
    );
}
#[test]
fn intent_commit_warning_is_recoverable() {
    let (env, dir) = solo();
    fs::write(dir.join("other"), "staged").unwrap();
    git(&dir, &["add", "other"]);
    let out = ok(pipe(
        &env,
        &dir,
        &["intent", "record", A, GUARD, &revision(&dir, A)],
        request().to_string(),
    ));
    assert!(!out["warnings"].as_array().unwrap().is_empty());
    let read = || env.json(&dir, &["intent", "behind", A]);
    let v = read();
    rows(&v, &[A], 1, 0);
    assert_eq!(v["works"][0]["statement_hash"], out["statement_hash"]);
    assert!(v["coverage"]["scanned"][0].get("commit").is_none());
    git(&dir, &["restore", "--staged", "other"]);
    env.json(&dir, &["commit"]);
    assert!(read()["coverage"]["scanned"][0]["commit"].is_string());
}

#[test]
fn intent_write_requires_named_fields() {
    let (env, dir) = solo();
    let before = revision(&dir, A);
    let mut v = request();
    v["sources"][0] = json!([["turn", "codex", "demo", 0], "", P, "person", "unknown"]);
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", A, GUARD, &before],
            v.to_string(),
        ),
        "intent_input",
    );
    assert_eq!(before, revision(&dir, A));
}
#[test]
fn intent_write_refuses_linked_record() {
    let (env, dir) = solo();
    let before = revision(&dir, A);
    let other = dir.join("copy");
    let file = path(&dir, A);
    fs::rename(&file, &other).unwrap();
    std::os::unix::fs::symlink(&other, &file).unwrap();
    let out = pipe(
        &env,
        &dir,
        &["intent", "record", A, GUARD, &before],
        request().to_string(),
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(file.is_symlink());
    assert_eq!(before, revision(&dir, A));
}

#[test]
fn intent_review_redirected_store() {
    let (env, dir) = solo();
    let before = revision(&dir, A);
    let owned = tempfile::tempdir().unwrap();
    let target = owned.path().join("tasks");
    fs::rename(dir.join("tasks"), &target).unwrap();
    std::os::unix::fs::symlink(&target, dir.join("tasks")).unwrap();
    let out = pipe(
        &env,
        &dir,
        &["intent", "record", A, GUARD, &before],
        request().to_string(),
    );
    err(out, "attachment_unsafe");
    assert_eq!(before, revision(owned.path(), A));
    assert!(!target.join("files").join(A).exists());
}

#[test]
fn intent_review_detached_rename() {
    let env = TestEnv::new();
    let tmp = tempfile::tempdir().unwrap();
    let code = tmp.path().join("code");
    let records = tmp.path().join("records");
    for dir in [&code, &records] {
        fs::create_dir(dir).unwrap();
        git(dir, &["init", "-q", "-b", "main"]);
        git(dir, &["commit", "-qm", "init", "--allow-empty"]);
    }
    env.json(
        &code,
        &[
            "init",
            "--prefix",
            "demo",
            "--records",
            records.to_str().unwrap(),
        ],
    );
    let old = records.join("demo");
    seed(&old, A, P);
    git(&records, &["add", "-A"]);
    git(&records, &["commit", "-qm", "seed"]);
    let hash = publish(&env, &old, A, request());
    env.json(&code, &["rename", "demo", "next"]);
    git(&records, &["add", "-A"]);
    git(&records, &["commit", "--allow-empty", "-qm", "rename"]);
    let next = "next-000001";
    for id in [A, next] {
        let v = env.json(&code, &["intent", "behind", id]);
        rows(&v, &[next], 1, 0);
        assert_eq!(v["works"][0]["statement_hash"], hash);
        assert_eq!(v["works"][0]["state"], "current");
        assert_eq!(
            v["works"][0]["subject"]["path"],
            "demo/tasks/demo-000001.md"
        );
    }
    let v = ok(pipe(
        &env,
        &code,
        &["intent", "affected"],
        json!({"id":SHORT}).to_string(),
    ));
    rows(&v, &[next], 1, 0);
    assert_eq!(v["coverage"]["complete"], true);
}
#[test]
fn intent_review_noncommit_subject() {
    let (env, dir) = solo();
    seed(&dir, B, "Downstream");
    save(&dir);
    let a = publish(&env, &dir, A, request());
    let v = env.json(&dir, &["intent", "inspect", &a]);
    assert_eq!(v["works"][0]["state"], "current");
    let mut s = v["statements"][0]["value"].clone();
    let commit = s["subject"]["commit"].as_str().unwrap();
    let out = common::git_fixture::command(env.home.path(), &dir)
        .args(["rev-parse", &format!("{commit}^{{tree}}")])
        .output()
        .unwrap();
    assert!(out.status.success());
    s["subject"]["commit"] = json!(String::from_utf8(out.stdout).unwrap().trim());
    s.sort_all_objects();
    let bytes = serde_json::to_vec(&s).unwrap();
    let bad = format!("{:x}", Sha256::digest(&bytes));
    ok(pipe(
        &env,
        &dir,
        &["attach", A, "-", "--name", &format!("intent-v1-{bad}.json")],
        bytes,
    ));
    let q = json!({"id":SHORT}).to_string();
    err(
        pipe(&env, &dir, &["intent", "affected"], q),
        "intent_corrupt",
    );
    let rev = revision(&dir, B);
    let bad_link = links("serves", &[&format!("sha256:{bad}")], "formulation");
    err(
        pipe(
            &env,
            &dir,
            &["intent", "record", B, GUARD, &rev],
            bad_link.to_string(),
        ),
        "intent_corrupt",
    );
    assert_eq!(revision(&dir, B), rev);
}
#[test]
fn intent_review_missing_owner() {
    let (env, dir) = solo();
    publish(&env, &dir, A, request());
    fs::remove_file(path(&dir, A)).unwrap();
    let q = json!({"sources":request()["sources"],"source":0,"range":[0,38]});
    err(
        pipe(&env, &dir, &["intent", "affected"], q.to_string()),
        "intent_corrupt",
    );
}
#[test]
fn intent_review_pretty_hash_target() {
    let (env, dir) = solo();
    seed(&dir, B, "Downstream");
    save(&dir);
    let a = publish(&env, &dir, A, request());
    let b = publish(&env, &dir, B, links("serves", &[&a], "formulation"));
    let inspect = || {
        let v = pipe(&env, &dir, &["--pretty", "intent", "inspect", &b], "");
        assert!(v.status.success());
        String::from_utf8(v.stdout).unwrap()
    };
    let text = inspect();
    assert!(text.contains(&a) && !text.contains("unresolved") && !text.contains(P));
    env.json(
        &dir,
        &[
            "detach",
            A,
            &format!("intent-v1-{}.json", &a[7..]),
            "withdrawn",
        ],
    );
    let broken = inspect();
    assert!(broken.contains("Coverage gap") && broken.contains(&a));
}

#[test]
fn intent_review_report_roots() {
    let (env, dir) = solo();
    seed(&dir, B, &format!("{P} {Q} {R}"));
    seed(&dir, C, &format!("{Q} Four"));
    save(&dir);
    let a = publish(&env, &dir, A, request());
    let mut first = correction();
    first["statement"]["target"] = json!("formulation");
    first["sources"].as_array_mut().unwrap().push(source(1, Q));
    first["statement"]["cites"]
        .as_array_mut()
        .unwrap()
        .push(json!({"role":"shaped_by","to":{"source":2,"range":[0,19]},"kinds":[]}));
    publish(&env, &dir, B, first);
    let mut second = correction();
    second["statement"]["target"] = json!("formulation");
    second["sources"] = json!([source(1, Q), source(3, "Four")]);
    second["statement"]["changes"][0]["earlier"]["range"] = json!([0, 19]);
    second["statement"]["changes"][0]["later"]["range"] = json!([0, 4]);
    second["statement"]["cites"][0]["to"]["range"] = json!([0, 4]);
    publish(&env, &dir, C, second);
    rows(&env.json(&dir, &["intent", "inspect", &a]), &[A], 1, 0);
    let behind = env.json(&dir, &["intent", "behind", A]);
    let affected = ok(pipe(
        &env,
        &dir,
        &["intent", "affected"],
        json!({"id":SHORT}).to_string(),
    ));
    for v in [&affected, &behind] {
        rows(v, &[A], 5, 2);
        assert_eq!(v["statements"].as_array().unwrap().len(), 3);
        assert_eq!(v["coverage"]["complete"], true);
    }
    assert_eq!(behind["changes"], affected["changes"]);
}
