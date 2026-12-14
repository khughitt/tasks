use super::{
    capture::*,
    tests::{A, sample, statement, task},
    *,
};
use crate::{
    attachments,
    history::fixture_text,
    model::{Status, Task, TaskId},
    registry::Registry,
    repo::Project,
};
use sha2::{Digest, Sha256};
use std::{fs, path::Path};

fn write(p: &Project, t: &Task) {
    fs::write(p.task_path(&t.id), fixture_text(t)).unwrap()
}
fn note(t: &mut Task, text: String) {
    t.notes.push(crate::model::Note {
        at: t.updated.clone(),
        by: "test".into(),
        text,
        provenance: None,
        occurrence: Default::default(),
    });
}
fn independent_line(owner: &str, t: &Task, files: &str) -> String {
    format!(
        "[\"{owner}\",\"{}\",\"{:x}\",{files}]\n",
        t.id,
        Sha256::digest(fixture_text(t))
    )
}
fn project(d: &Path, name: &str) -> Project {
    let path = d.join(name);
    fs::create_dir(&path).unwrap();
    Project::init(&path, name, None).unwrap()
}
fn put(p: &Project, t: &Task, name: &str, bytes: &[u8]) {
    let dir = attachments::task_dir(p, &t.id);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), bytes).unwrap();
}
#[test]
fn intent_capture_ownership() {
    let tmp = tempfile::tempdir().unwrap();
    let mut r = Registry::default();
    r.aliases.insert("old".into(), "demo".into());
    let a = project(tmp.path(), "demo");
    let b = project(tmp.path(), "next");
    let mut src = task();
    let mut s = statement(sample()).unwrap();
    s.subject.task = "old-000001".into();
    s.subject.repo = "old".into();
    s.subject.path = "demo/tasks/old-000001.md".into();
    let bytes = encode(&s).unwrap();
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let name = format!("intent-v1-{hash}.json");
    note(
        &mut src,
        attachments::attached_note(&name, bytes.len() as u64, None),
    );
    let mut dst = src.clone();
    dst.id = TaskId::parse("next-000002").unwrap();
    dst.moved_from = Some(src.id.clone());
    src.moved_to = Some(dst.id.clone());
    src.status = Status::Moved;
    note(
        &mut src,
        attachments::detached_note(&name, "moved to next-000002"),
    );
    write(&a, &src);
    write(&b, &dst);
    put(&b, &dst, &name, &bytes);
    for valid in [true, false] {
        if !valid {
            dst.moved_from = None;
            write(&b, &dst);
        }
        for reverse in [false, true] {
            let mut captures = vec![capture(&a).unwrap(), capture(&b).unwrap()];
            if reverse {
                captures.reverse();
            }
            let resolved = finalize(captures, &r).unwrap();
            let from = if valid { "next-000002" } else { A };
            let sha = |s: String| format!("sha256:{:x}", Sha256::digest(s));
            assert_eq!(
                resolved.projects["demo"].digest,
                sha(independent_line(from, &src, "[]"))
            );
            assert_eq!(
                resolved.projects["next"].digest,
                sha(independent_line(
                    "next-000002",
                    &dst,
                    &format!(r#"[["{name}","{hash}"]]"#)
                ))
            );
            assert_eq!(resolved.facts.len(), usize::from(valid));
            if valid {
                let f = &resolved.facts[&format!("sha256:{hash}")];
                assert_eq!(f.owner, "next-000002");
                assert_eq!(f.state, "unknown");
                assert_eq!(encode(&f.statement).unwrap(), bytes);
                assert!(
                    resolved
                        .gaps
                        .iter()
                        .any(|g| g.kind == "history_unavailable")
                );
                assert!(!resolved.gaps.iter().any(|g| g.kind == "detached"));
            } else {
                assert!(resolved.gaps.iter().any(|g| g.kind == "ownership_unknown"));
            }
        }
    }
}
#[test]
fn intent_capture_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let p = project(tmp.path(), "demo");
    let r = Registry::default();
    let empty = finalize(vec![capture(&p).unwrap()], &r).unwrap();
    assert_eq!(
        empty.projects["demo"].digest,
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let mut t = task();
    write(&p, &t);
    let first = finalize(vec![capture(&p).unwrap()], &r).unwrap();
    let changed = capture_with(&p, || {
        t.title.push('x');
        write(&p, &t)
    });
    assert!(matches!(changed, Err(Failure::Snapshot)));
    let second = finalize(vec![capture(&p).unwrap()], &r).unwrap();
    assert_ne!(
        first.projects["demo"].digest,
        second.projects["demo"].digest
    );
    assert!(second.facts.is_empty());
}
#[test]
fn intent_capture_files() {
    let tmp = tempfile::tempdir().unwrap();
    let p = project(tmp.path(), "demo");
    let mut t = task();
    let bytes = encode(&statement(sample()).unwrap()).unwrap();
    let file = format!("intent-v1-{:x}.json", Sha256::digest(&bytes));
    note(
        &mut t,
        attachments::attached_note(&file, bytes.len() as u64, None),
    );
    write(&p, &t);
    put(&p, &t, &file, &bytes);
    let path = attachments::task_dir(&p, &t.id).join(&file);
    let changed = capture_with(&p, || fs::write(&path, b"bad").unwrap());
    assert!(matches!(changed, Err(Failure::Snapshot)));
    assert!(matches!(capture(&p), Err(Failure::Corrupt)));
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(p.task_path(&t.id), &path).unwrap();
    assert!(matches!(capture(&p), Err(Failure::Corrupt)));
    fs::remove_file(&path).unwrap();
    note(&mut t, attachments::detached_note(&file, "withdrawn"));
    write(&p, &t);
    let state = finalize(vec![capture(&p).unwrap()], &Registry::default()).unwrap();
    assert!(state.gaps.iter().any(|g| g.kind == "detached"));
    note(
        &mut t,
        attachments::attached_note(&file, bytes.len() as u64, None),
    );
    write(&p, &t);
    put(&p, &t, &file, &bytes);
    let state = finalize(vec![capture(&p).unwrap()], &Registry::default()).unwrap();
    assert!(state.gaps.iter().any(|g| g.kind == "detached"));
}

fn fixture_git(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .current_dir(dir)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap())
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}
#[test]
fn intent_capture_original_local_objects() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let git = |args: &[&str]| fixture_git(dir, args);
    git(&["init", "-b", "main"]);
    assert_eq!(
        Path::new(&git(&["rev-parse", "--show-toplevel"])),
        dir.canonicalize().unwrap()
    );
    assert!(
        Path::new(&git(&["rev-parse", "--absolute-git-dir"]))
            .starts_with(dir.canonicalize().unwrap())
    );
    let p = project(dir, "demo");
    let t = task();
    let archive = b"## Notes\n\n- 2026-10-01T00:00:00Z (fixture): old\n";
    let sha = format!("{:x}", Sha256::digest(archive));
    put(&p, &t, &format!("notes-{sha}.notes"), archive);
    let raw = fixture_text(&t).replace(
        "tags: []",
        &format!("tags: []\nnote_archives: [\"v1:{sha}:1\"]"),
    );
    let text = format!(
        "{raw}\n## Notes\n\n- 2026-10-02T00:00:00Z (fixture): attached: notes-{sha}.notes ({} bytes)\n",
        archive.len()
    );
    fs::write(p.task_path(&t.id), &text).unwrap();
    git(&["add", "demo"]);
    git(&["commit", "-m", "first"]);
    let old = git(&["rev-parse", "HEAD"]);
    let git_proof = history::Local::open(&p).unwrap();
    let pin = git_proof.pin(&t.id, &text).unwrap();
    assert_eq!(pin.commit, old);
    assert_eq!(pin.path, "demo/tasks/demo-000001.md");
    assert_eq!(
        git_proof.task_at(&old, &t.id).unwrap().unwrap().notes.len(),
        2
    );
    let captures = vec![capture(&p).unwrap()];
    git(&["commit", "--allow-empty", "-m", "unrelated"]);
    let r = Registry::default();
    assert_eq!(
        finalize(captures, &r).unwrap().projects["demo"].commit,
        Some(old.clone())
    );
    write(&p, &t);
    git(&["add", "demo"]);
    assert!(
        history::Local::open(&p)
            .unwrap()
            .pin(&t.id, &fixture_text(&t))
            .is_err()
    );
    assert!(
        finalize(vec![capture(&p).unwrap()], &r).unwrap().projects["demo"]
            .commit
            .is_none()
    );
    git(&["commit", "-m", "second"]);
    let current = git(&["rev-parse", "HEAD"]);
    git(&["replace", &current, &old]);
    assert!(
        git_proof
            .task_at(&current, &t.id)
            .unwrap()
            .unwrap()
            .notes
            .is_empty()
    );
    let oid = git(&["rev-parse", &format!("{old}:{}", pin.path)]);
    let log = dir.join("fetch-attempt");
    git(&[
        "config",
        "remote.origin.url",
        &format!("ext::touch {}", log.display()),
    ]);
    git(&["config", "remote.origin.promisor", "true"]);
    git(&["config", "extensions.partialClone", "origin"]);
    fs::remove_file(dir.join(".git/objects").join(&oid[..2]).join(&oid[2..])).unwrap();
    assert!(git_proof.task_at(&old, &t.id).unwrap().is_none());
    assert!(!log.exists());
}
#[test]
fn intent_capture_future_record() {
    let tmp = tempfile::tempdir().unwrap();
    let p = project(tmp.path(), "demo");
    let t = task();
    let raw = fixture_text(&t).replacen("---\n", "---\nformat: 99\n", 1);
    fs::write(p.task_path(&t.id), raw).unwrap();
    let result = finalize(vec![capture(&p).unwrap()], &Registry::default()).unwrap();
    assert_eq!(result.projects["demo"].record_count, 1);
    assert!(result.gaps.iter().any(|g| g.kind == "future_record"));
}
#[test]
fn intent_capture_copied_statement_cannot_create_a_route() {
    let tmp = tempfile::tempdir().unwrap();
    let p = project(tmp.path(), "demo");
    let bytes = encode(&statement(sample()).unwrap()).unwrap();
    let file = format!("intent-v1-{:x}.json", Sha256::digest(&bytes));
    let mut t = task();
    note(
        &mut t,
        attachments::attached_note(&file, bytes.len() as u64, None),
    );
    write(&p, &t);
    put(&p, &t, &file, &bytes);
    t.id = TaskId::parse("demo-000002").unwrap();
    write(&p, &t);
    put(&p, &t, &file, &bytes);
    let out = finalize(vec![capture(&p).unwrap()], &Registry::default()).unwrap();
    assert_eq!(out.facts.len(), 1);
    assert_eq!(out.facts.values().next().unwrap().owner, A);
    assert!(
        out.gaps
            .iter()
            .any(|g| g.task.as_deref() == Some("demo-000002") && g.kind == "ownership_unknown")
    );
}

#[test]
fn intent_review_orphan_during_capture() {
    let tmp = tempfile::tempdir().unwrap();
    let p = project(tmp.path(), "demo");
    let mut other = task();
    write(&p, &other);
    other.id = TaskId::parse("demo-000002").unwrap();
    let bytes = encode(&statement(sample()).unwrap()).unwrap();
    let name = format!("intent-v1-{:x}.json", Sha256::digest(&bytes));
    let changed = capture_with(&p, || put(&p, &other, &name, &bytes));
    assert!(matches!(changed, Err(Failure::Snapshot)));
    assert!(matches!(capture(&p), Err(Failure::Corrupt)));
}
