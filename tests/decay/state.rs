//! Only decay adds the `decayed` tag; only revive and `--rm-tag decayed` take a record out
//! of the decayed state; no caller can write a decay note text.

use crate::common::decayed::{plant, plant_decayed, receipt};
use crate::common::{TestEnv, editor_script, err_detail, id_of};
use std::path::Path;

const D: &str = "sci-dec001";

fn notes(env: &TestEnv, dir: &Path, id: &str) -> Vec<String> {
    env.json(dir, &["show", id])["task"]["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|note| note["text"].as_str().unwrap().to_string())
        .collect()
}

fn tags(env: &TestEnv, dir: &Path, id: &str) -> Vec<String> {
    env.json(dir, &["show", id])["task"]["tags"]
        .as_array()
        .map(|tags| {
            tags.iter()
                .map(|tag| tag.as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn refusal(env: &TestEnv, dir: &Path, args: &[&str]) -> (String, String) {
    let out = env.cmd(dir).args(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "tasks {args:?} should refuse:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    (
        v["error"]["kind"].as_str().unwrap().to_string(),
        err_detail(&out),
    )
}

fn names_both_remedies(detail: &str, id: &str) {
    assert!(detail.contains(&format!("tasks revive {id}")), "{detail}");
    assert!(
        detail.contains(&format!("tasks edit {id} --rm-tag decayed")),
        "{detail}"
    );
}

fn edit_in_editor(env: &TestEnv, dir: &Path, id: &str, sed: &str) -> std::process::Output {
    let editor = editor_script(dir, &format!("sed -i '{sed}' \"$1\""));
    env.cmd(dir)
        .env("EDITOR", &editor)
        .args(["edit", id, "--editor"])
        .output()
        .unwrap()
}

#[test]
fn only_decay_adds_the_decayed_tag() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let (kind, detail) = refusal(&env, &dir, &["add", "Tagged", "--tag", "decayed"]);
    assert_eq!(kind, "reserved_tag");
    assert!(detail.contains("tasks decay"), "{detail}");
    let open = id_of(env.json(&dir, &["add", "Open"]));
    assert_eq!(
        refusal(&env, &dir, &["edit", &open, "--tag", "decayed"]).0,
        "reserved_tag"
    );
    plant_decayed(&dir, D, "todo", "");
    assert_eq!(
        refusal(&env, &dir, &["edit", D, "--tag", "decayed"]).0,
        "reserved_tag"
    );
    let out = edit_in_editor(&env, &dir, &open, "s/^tags: \\[\\]/tags: [decayed]/");
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(v["error"]["kind"], "reserved_tag");
    assert!(tags(&env, &dir, &open).is_empty());
}

#[test]
fn rm_tag_decayed_confirms_the_drop_and_it_then_reopens_as_any_drop() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant_decayed(&dir, D, "blocked", "");
    env.json(&dir, &["edit", D, "--rm-tag", "decayed"]);
    let shown = env.json(&dir, &["show", D]);
    assert_eq!(shown["task"]["status"], "dropped");
    assert!(tags(&env, &dir, D).is_empty());
    let texts = notes(&env, &dir, D);
    assert_eq!(texts.last().unwrap(), "decay confirmed");
    assert_ne!(
        shown["task"]["notes"].as_array().unwrap().last().unwrap()["at"],
        "2026-11-01T00:00:00Z",
        "the confirmation is stamped when it is written"
    );
    env.json(&dir, &["edit", D, "--status", "todo"]);
    assert_eq!(env.json(&dir, &["show", D])["task"]["status"], "todo");
    assert_eq!(notes(&env, &dir, D).last().unwrap(), "reopened");
}

#[test]
fn a_decayed_record_refuses_every_other_way_out() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant_decayed(&dir, D, "todo", "");
    let before = std::fs::read(dir.join(format!("tasks/{D}.md"))).unwrap();
    for args in [
        vec!["edit", D, "--status", "todo"],
        vec!["edit", D, "--status", "done"],
        vec!["edit", D, "--no-tags"],
        vec!["edit", D, "--rm-tag", "decayed", "--status", "todo"],
    ] {
        let (kind, detail) = refusal(&env, &dir, &args);
        assert_eq!(kind, "validation", "{args:?}");
        names_both_remedies(&detail, D);
        assert_eq!(
            std::fs::read(dir.join(format!("tasks/{D}.md"))).unwrap(),
            before,
            "{args:?}"
        );
    }
    for sed in [
        "s/^tags: \\[decayed\\]/tags: []/",
        "s/^status: dropped/status: todo/",
    ] {
        let out = edit_in_editor(&env, &dir, D, sed);
        assert_eq!(out.status.code(), Some(1), "{sed}");
        let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(v["error"]["kind"], "validation", "{sed}");
        names_both_remedies(v["error"]["detail"].as_str().unwrap(), D);
    }
    // Other edits to a decayed record still land.
    env.json(&dir, &["edit", D, "--priority", "3"]);
    assert_eq!(env.json(&dir, &["show", D])["task"]["priority"], 3);
}

#[test]
fn a_stray_decayed_tag_on_an_open_record_is_an_ordinary_tag() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    plant(&dir, D, "todo", &["decayed"], "", &[]);
    let before = notes(&env, &dir, D).len();
    env.json(&dir, &["edit", D, "--rm-tag", "decayed"]);
    assert!(tags(&env, &dir, D).is_empty());
    assert_eq!(notes(&env, &dir, D).len(), before);
}

#[test]
fn every_caller_note_entry_point_refuses_the_reserved_texts() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    std::fs::write(dir.join("a.txt"), "attachment\n").unwrap();
    let receipt = receipt("todo");
    let mut texts = Vec::new();
    for base in [receipt.as_str(), "revived", "decay confirmed", "reopened"] {
        texts.push(base.to_string());
        texts.push(format!("{base} "));
        texts.push(format!("{base}\t"));
    }
    for text in &texts {
        let id = id_of(env.json(&dir, &["add", "Target"]));
        let idea = id_of(env.json(&dir, &["add", "Idea", "--status", "idea"]));
        let record = dir.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&record).unwrap();
        let cases: Vec<(Vec<&str>, Option<&str>)> = vec![
            (vec!["note", &id, text], None),
            (vec!["note", &id, "--stdin"], Some(text.as_str())),
            (vec!["attach", &id, "a.txt", "--note", text], None),
            (vec!["done", &id, text], None),
            (vec!["drop", &id, text], None),
            (vec!["block", &id, text], None),
        ];
        for (args, stdin) in cases {
            let mut cmd = env.cmd(&dir);
            cmd.args(&args);
            if let Some(input) = stdin {
                cmd.write_stdin(format!("ordinary\n{input}\n"));
            }
            let out = cmd.output().unwrap();
            assert_eq!(out.status.code(), Some(1), "{args:?} {text:?}");
            let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
            assert_eq!(v["error"]["kind"], "reserved_note", "{args:?} {text:?}");
            if stdin.is_some() {
                assert!(
                    v["error"]["detail"]
                        .as_str()
                        .unwrap()
                        .contains("stdin line 2"),
                    "{v}"
                );
            }
            assert_eq!(std::fs::read(&record).unwrap(), before, "{args:?} {text:?}");
        }
        let idea_record = dir.join(format!("tasks/{idea}.md"));
        let idea_before = std::fs::read(&idea_record).unwrap();
        let (kind, _) = refusal(
            &env,
            &dir,
            &[
                "decision",
                "open",
                &idea,
                "--kind",
                "drop",
                "--origin",
                "scope",
                "--text",
                "Drop it",
                "--scope-verdict",
                text,
            ],
        );
        assert_eq!(kind, "reserved_note", "{text:?}");
        assert_eq!(std::fs::read(&idea_record).unwrap(), idea_before);
    }
    let id = id_of(env.json(&dir, &["add", "Prose"]));
    env.json(&dir, &["note", &id, "reopened the discussion"]);
    env.json(&dir, &["attach", &id, "a.txt", "--note", "revived."]);
    assert!(
        notes(&env, &dir, &id)
            .iter()
            .any(|text| text == "reopened the discussion")
    );
}

#[test]
fn the_tool_still_writes_its_own_reopened_marker() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Finished"]));
    env.json(&dir, &["done", &id]);
    env.json(&dir, &["edit", &id, "--status", "todo"]);
    assert_eq!(notes(&env, &dir, &id).last().unwrap(), "reopened");
}
