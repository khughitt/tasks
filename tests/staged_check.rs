//! `tasks check --staged` behind the records repository's pre-commit hook: what a commit
//! publishes decides the verdict, whatever the working tree holds, and an ordinary
//! appended note on an accepted tree skips the full audit.

mod common;
use common::{TestEnv, git_fixture};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Output;

const PREFIX: &str = "st";

/// A records repository holding one detached project, with the candidate records hook
/// installed and the test binary first on the hook's PATH as `tasks`.
struct Fx {
    env: TestEnv,
    _base: tempfile::TempDir,
    records: PathBuf,
    project: PathBuf,
    /// The project's code checkout, its own repository.
    code: PathBuf,
    trace: PathBuf,
}

fn repo(home: &Path, dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    let git = |args: &[&str]| {
        let out = git_fixture::command(home, dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git_fixture::assert_repo(home, dir);
    std::fs::write(dir.join("README"), "x\n").unwrap();
    git(&["add", "README"]);
    git(&["commit", "-qm", "init"]);
}

impl Fx {
    fn new() -> Fx {
        Fx::with(true)
    }

    /// `commit_config`: commit the new project before the hook is installed, so the
    /// first hooked commit has a HEAD holding the project.
    fn with(commit_config: bool) -> Fx {
        let env = TestEnv::new();
        let base = tempfile::tempdir().unwrap();
        let root = base.path().canonicalize().unwrap();
        let records = root.join("records");
        let code = root.join("code");
        repo(env.home.path(), &records);
        repo(env.home.path(), &code);
        let out = env
            .cmd(&code)
            .args(["init", "--prefix", PREFIX, "--records"])
            .arg(&records)
            .output()
            .unwrap();
        assert!(out.status.success(), "init: {out:?}");
        let project = records.join(PREFIX);
        let fx = Fx {
            trace: root.join("trace2.json"),
            env,
            _base: base,
            records,
            project,
            code,
        };
        if commit_config {
            fx.git(&["add", "-A"]);
            fx.git(&["commit", "-qm", "project"]);
        }
        let hooks = root.join("hooks");
        std::fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("pre-commit");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/records-pre-commit"),
            &hook,
        )
        .unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(
            assert_cmd::cargo::cargo_bin("tasks"),
            fx.env.fake_bin().join("tasks"),
        )
        .unwrap();
        fx.git(&["config", "core.hooksPath", hooks.to_str().unwrap()]);
        fx
    }

    fn git_output(&self, args: &[&str]) -> Output {
        git_fixture::command(self.env.home.path(), &self.records)
            .env("GIT_TRACE2_EVENT", &self.trace)
            .args(args)
            .output()
            .unwrap()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.git_output(args);
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// Commits the index through the hook; `Ok` when the hook accepted it.
    fn commit(&self, extra: &[&str]) -> Result<(), String> {
        let _ = std::fs::remove_file(&self.trace);
        let mut args = vec!["commit", "-qm", "staged"];
        args.extend_from_slice(extra);
        let out = self.git_output(&args);
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }

    /// Whether the last commit's hook ran the full staged audit, which materializes the
    /// staged tree with `git checkout-index`.
    fn full_audit_ran(&self) -> bool {
        std::fs::read_to_string(&self.trace)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .any(|event| {
                event["event"] == "start"
                    && event["argv"]
                        .as_array()
                        .is_some_and(|argv| argv.iter().any(|a| a == "checkout-index"))
            })
    }

    /// `argv` of every `git cat-file` process recorded in the last commit's trace.
    fn cat_file_starts(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(&self.trace)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|event| {
                if event["event"] != "start" {
                    return None;
                }
                let argv: Vec<String> = event["argv"]
                    .as_array()?
                    .iter()
                    .filter_map(|a| a.as_str().map(str::to_string))
                    .collect();
                argv.iter().any(|a| a == "cat-file").then_some(argv)
            })
            .collect()
    }

    fn add(&self, title: &str, extra: &[&str]) -> String {
        let mut args = vec!["add", title];
        args.extend_from_slice(extra);
        common::id_of(self.env.json(&self.project, &args))
    }

    fn record(&self, id: &str) -> PathBuf {
        self.project.join(format!("tasks/{id}.md"))
    }

    fn rel(&self, id: &str) -> String {
        format!("{PREFIX}/tasks/{id}.md")
    }

    fn read(&self, id: &str) -> String {
        std::fs::read_to_string(self.record(id)).unwrap()
    }

    fn write(&self, id: &str, text: &str) {
        std::fs::write(self.record(id), text).unwrap();
    }

    /// Appends one plain note to `id`'s record by hand, as an editor or raw Git user would.
    fn append_note(&self, id: &str, text: &str) {
        let raw = self.read(id);
        self.write(id, &format!("{raw}- 2026-11-21T00:00:00Z (main): {text}\n"));
    }

    fn forget_accepted_trees(&self) {
        let dir = self
            .env
            .home
            .path()
            .join(".local/state/tasks/staged-checks");
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[test]
fn malformed_staged_bytes_are_refused_behind_a_valid_working_copy() {
    let fx = Fx::new();
    let id = fx.add("one", &[]);
    let valid = fx.read(&id);
    fx.write(&id, "not a task record\n");
    fx.git(&["add", &fx.rel(&id)]);
    fx.write(&id, &valid);
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("parse"), "{refused}");
}

#[test]
fn unstaged_breakage_outside_the_commit_does_not_block_it() {
    let fx = Fx::new();
    let a = fx.add("a", &[]);
    let b = fx.add("b", &[]);
    fx.write(&b, "not a task record\n");
    fx.append_note(&a, "valid staged change");
    fx.git(&["add", &fx.rel(&a)]);
    fx.commit(&[]).unwrap();
    assert_eq!(
        fx.git(&["status", "--porcelain"]).trim(),
        format!("M {}", fx.rel(&b))
    );
}

#[test]
fn a_malformed_staged_config_is_refused_behind_a_valid_working_copy() {
    let fx = Fx::new();
    let config = fx.project.join("tasks/.config.toml");
    let valid = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{valid}\nnot toml [[[\n")).unwrap();
    fx.git(&["add", &format!("{PREFIX}/tasks/.config.toml")]);
    std::fs::write(&config, &valid).unwrap();
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains(".config.toml"), "{refused}");
}

#[test]
fn a_staged_attachment_without_a_ledger_entry_is_refused_after_its_file_is_removed() {
    let fx = Fx::new();
    let id = fx.add("owner", &[]);
    let dir = fx.project.join(format!("tasks/files/{id}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("loose.txt"), "unledgered\n").unwrap();
    fx.git(&["add", &format!("{PREFIX}/tasks/files/{id}/loose.txt")]);
    std::fs::remove_dir_all(&dir).unwrap();
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("attachment_unnoted"), "{refused}");
}

#[test]
fn cross_record_rules_still_judge_the_staged_tree() {
    let fx = Fx::new();
    let parent = fx.add("parent", &[]);
    let _child = fx.add("child", &["--parent", &parent]);
    fx.git(&["rm", "-q", &fx.rel(&parent)]);
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("dangling_parent"), "{refused}");
    fx.git(&["reset", "-q", "--hard"]);

    let a = fx.add("a", &[]);
    let b = fx.add("b", &["--depends", &a]);
    let raw = fx.read(&a);
    fx.write(
        &a,
        &raw.replacen("depends: []", &format!("depends: [{b}]"), 1),
    );
    fx.git(&["add", &fx.rel(&a)]);
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("cycle"), "{refused}");
}

#[test]
fn a_pathspec_commit_is_checked_against_its_temporary_index() {
    let fx = Fx::new();
    let a = fx.add("a", &[]);
    let b = fx.add("b", &[]);
    // A malformed record staged but left out of the commit does not block it...
    fx.write(&b, "not a task record\n");
    fx.git(&["add", &fx.rel(&b)]);
    fx.append_note(&a, "committed by pathspec");
    fx.commit(&["--", &fx.rel(&a)]).unwrap();
    // ...and the commit holds only the pathspec.
    let changed = fx.git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(changed.trim(), fx.rel(&a));
    // A malformed record named by the pathspec is refused although the index holds a
    // valid copy.
    fx.git(&["reset", "-q", "--hard"]);
    let raw = fx.read(&a);
    fx.append_note(&a, "valid in the index");
    fx.git(&["add", &fx.rel(&a)]);
    fx.write(&a, &format!("{raw}not a note line\n"));
    let refused = fx.commit(&["--", &fx.rel(&a)]).unwrap_err();
    assert!(refused.contains("parse"), "{refused}");
}

#[test]
fn an_ordinary_note_on_an_accepted_tree_skips_the_full_audit() {
    let fx = Fx::new();
    let id = fx.add("noted", &[]);
    // `add` committed through the hook with the full audit, which accepted the tree
    // HEAD now holds.
    fx.append_note(&id, "first plain note");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(!fx.full_audit_ran(), "an ordinary note took the full audit");
    fx.append_note(&id, "second plain note");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(
        !fx.full_audit_ran(),
        "a chained ordinary note took the full audit"
    );
}

#[test]
fn anything_but_an_ordinary_appended_note_takes_the_full_audit() {
    let fx = Fx::new();
    let a = fx.add("a", &[]);
    let b = fx.add("b", &[]);
    type Change<'a> = Box<dyn Fn() + 'a>;
    let cases: Vec<(&str, Change)> = vec![
        (
            "ledger note",
            Box::new(|| fx.append_note(&a, "detached: gone.txt: no longer needed")),
        ),
        (
            "retention note",
            Box::new(|| fx.append_note(&a, "retained: {}")),
        ),
        (
            "step owner note",
            Box::new(|| fx.append_note(&a, "step owner: none Task 1: x")),
        ),
        (
            "field change",
            Box::new(|| {
                let raw = fx.read(&a);
                fx.write(&a, &raw.replacen("priority: 2", "priority: 3", 1));
            }),
        ),
        (
            "two records",
            Box::new(|| {
                fx.append_note(&a, "one");
                fx.append_note(&b, "two");
            }),
        ),
        (
            "rewritten note",
            Box::new(|| {
                fx.append_note(&a, "kept");
                fx.git(&["add", "-A"]);
                fx.commit(&[]).unwrap();
                let raw = fx.read(&a);
                fx.write(&a, &raw.replace("kept", "rewritten"));
            }),
        ),
        (
            "deleted record",
            Box::new(|| {
                std::fs::remove_file(fx.record(&b)).unwrap();
            }),
        ),
    ];
    for (name, change) in cases {
        change();
        fx.git(&["add", "-A"]);
        let verdict = fx.commit(&[]);
        assert!(
            fx.full_audit_ran(),
            "{name}: took the note route ({verdict:?})"
        );
        fx.git(&["reset", "-q", "--hard"]);
    }
}

#[test]
fn the_note_route_needs_a_tree_this_binary_accepted() {
    let fx = Fx::new();
    let id = fx.add("noted", &[]);
    fx.forget_accepted_trees();
    fx.append_note(&id, "after forgetting");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(
        fx.full_audit_ran(),
        "an unaccepted base took the note route"
    );
    fx.append_note(&id, "after the full audit accepted HEAD");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(!fx.full_audit_ran());
}

#[test]
fn the_note_route_and_the_full_audit_reach_the_same_verdict() {
    // Each case stages one change on an accepted tree; with and without the record of
    // accepted trees the hook must agree. Only the accepting cases may take the route.
    type Change<'a> = Box<dyn Fn(&Fx, &str, &str) + 'a>;
    let cases: Vec<(&str, bool, Change)> = vec![
        (
            "ordinary note",
            true,
            Box::new(|fx, a, _| fx.append_note(a, "plain")),
        ),
        (
            "note citing a task",
            true,
            Box::new(|fx, a, b| fx.append_note(a, &format!("see {b}"))),
        ),
        (
            "malformed appended note",
            false,
            Box::new(|fx, a, _| {
                let raw = fx.read(a);
                fx.write(a, &format!("{raw}- not a timestamped note\n"));
            }),
        ),
        (
            "note with unledgered attachment",
            false,
            Box::new(|fx, a, _| {
                fx.append_note(a, "plain");
                let dir = fx.project.join(format!("tasks/files/{a}"));
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("loose.txt"), "x").unwrap();
            }),
        ),
        (
            "ledger note without its file",
            false,
            Box::new(|fx, a, _| {
                fx.append_note(a, "attached: missing.txt (3 bytes)");
            }),
        ),
    ];
    for (name, accepts, change) in cases {
        let mut verdicts = Vec::new();
        for primed in [true, false] {
            let fx = Fx::new();
            let a = fx.add("a", &[]);
            let b = fx.add("b", &[]);
            if !primed {
                fx.forget_accepted_trees();
            }
            change(&fx, &a, &b);
            fx.git(&["add", "-A"]);
            let verdict = fx.commit(&[]);
            assert_eq!(
                verdict.is_ok(),
                accepts,
                "{name} (primed {primed}): {verdict:?}"
            );
            assert_eq!(
                fx.full_audit_ran(),
                !(primed && accepts),
                "{name} (primed {primed}): route"
            );
            verdicts.push(verdict.is_ok());
        }
        assert_eq!(verdicts[0], verdicts[1], "{name}");
    }
}

#[test]
fn tasks_auto_commit_passes_the_staged_hook_beside_unrelated_breakage() {
    let fx = Fx::new();
    let a = fx.add("a", &[]);
    let b = fx.add("b", &[]);
    fx.write(&b, "not a task record\n");
    let out = fx
        .env
        .cmd(&fx.project)
        .args(["note", &a, "written by the tracker"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!stderr.contains("commit_failed"), "{stderr}");
    let changed = fx.git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(changed.trim(), fx.rel(&a));
}

#[test]
fn the_first_commit_of_a_project_takes_the_full_audit() {
    let fx = Fx::with(false);
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(fx.full_audit_ran());
    let id = fx.add("after", &[]);
    fx.append_note(&id, "plain");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(!fx.full_audit_ran());
}

#[test]
fn a_staged_check_outside_a_hook_reads_the_repository_index() {
    let fx = Fx::new();
    let id = fx.add("one", &[]);
    let valid = fx.read(&id);
    fx.write(&id, "not a task record\n");
    fx.git(&["add", &fx.rel(&id)]);
    fx.write(&id, &valid);
    // Plain `check` in a Git-backed records checkout also enforces the changed-index
    // record guard so legacy pre-commit hooks calling plain `check` cannot admit a
    // malformed or unsupported staged task blob behind a valid working copy.
    let plain = fx.env.cmd(&fx.project).args(["check"]).output().unwrap();
    assert_eq!(plain.status.code(), Some(1), "{plain:?}");
    let staged = fx
        .env
        .cmd(&fx.project)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert_eq!(staged.status.code(), Some(1), "{staged:?}");
    let report: serde_json::Value = serde_json::from_slice(&staged.stdout).unwrap();
    assert_eq!(report["errors"][0]["kind"], "parse", "{report}");
    // Findings name the records directory, never the private copy they were read from.
    assert!(
        !String::from_utf8_lossy(&staged.stdout).contains("tasks-staged-"),
        "{report}"
    );
    // Non-record staged breakage (a staged spec removal kept in the working tree)
    // still distinguishes working-tree `check` from index-only `check --staged`.
    fx.git(&["reset", "-q", "HEAD", "--", &fx.rel(&id)]);
    let spec = fx.project.join("docs/specs/kept.md");
    std::fs::create_dir_all(spec.parent().unwrap()).unwrap();
    std::fs::write(&spec, "# Spec\n").unwrap();
    assert!(
        fx.env
            .cmd(&fx.project)
            .args(["edit", &id, "--spec", "docs/specs/kept.md"])
            .output()
            .unwrap()
            .status
            .success()
    );
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    fx.git(&[
        "rm",
        "-q",
        "--cached",
        &format!("{PREFIX}/docs/specs/kept.md"),
    ]);
    let plain_doc = fx.env.cmd(&fx.project).args(["check"]).output().unwrap();
    assert!(plain_doc.status.success(), "{plain_doc:?}");
    let staged_doc = fx
        .env
        .cmd(&fx.project)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert_eq!(staged_doc.status.code(), Some(1), "{staged_doc:?}");
}

#[test]
fn the_hook_keeps_its_layout_rules() {
    let fx = Fx::new();
    fx.add("kept", &[]);
    // Removing only the config leaves records no project owns.
    fx.git(&[
        "rm",
        "-q",
        "--cached",
        &format!("{PREFIX}/tasks/.config.toml"),
    ]);
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("no tasks/.config.toml"), "{refused}");
    fx.git(&["reset", "-q"]);
    // Removing the whole project directory leaves nothing to check.
    fx.git(&["rm", "-q", "-r", "--cached", PREFIX]);
    fx.commit(&[]).unwrap();
}

#[test]
fn a_staged_document_removal_is_judged_although_the_working_copy_keeps_it() {
    let fx = Fx::new();
    let spec = fx.project.join("docs/specs/design.md");
    std::fs::create_dir_all(spec.parent().unwrap()).unwrap();
    std::fs::write(&spec, "# Design\n").unwrap();
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    fx.add("linked", &["--spec", "docs/specs/design.md"]);
    fx.git(&[
        "rm",
        "-q",
        "--cached",
        &format!("{PREFIX}/docs/specs/design.md"),
    ]);
    assert!(spec.is_file());
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("doc_missing"), "{refused}");
}

#[test]
fn a_commit_spanning_two_projects_checks_each_staged_tree() {
    let fx = Fx::new();
    let code = fx._base.path().canonicalize().unwrap().join("code2");
    repo(fx.env.home.path(), &code);
    let out = fx
        .env
        .cmd(&code)
        .args(["init", "--prefix", "su", "--records"])
        .arg(&fx.records)
        .output()
        .unwrap();
    assert!(out.status.success(), "init: {out:?}");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    let other = fx.records.join("su");
    let a = fx.add("a", &[]);
    let b = common::id_of(fx.env.json(&other, &["add", "b"]));
    let b_record = other.join(format!("tasks/{b}.md"));
    let b_valid = std::fs::read_to_string(&b_record).unwrap();
    // A malformed staged record in the second project refuses the whole commit, though
    // its working copy is valid and the first project's change is fine.
    fx.append_note(&a, "fine");
    std::fs::write(&b_record, "not a task record\n").unwrap();
    fx.git(&["add", "-A"]);
    std::fs::write(&b_record, &b_valid).unwrap();
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains("tasks check failed for su"), "{refused}");
    // Valid staged changes in both are accepted.
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
}

#[test]
fn a_record_from_another_version_is_replaced_not_refused() {
    let fx = Fx::new();
    let id = fx.add("noted", &[]);
    let dir = fx.env.home.path().join(".local/state/tasks/staged-checks");
    let files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");
    std::fs::write(&files[0], "version = 99\nkey = \"future\"\npassed = []\n").unwrap();
    fx.append_note(&id, "after a newer binary wrote the record");
    fx.git(&["add", "-A"]);
    fx.commit(&[]).unwrap();
    assert!(fx.full_audit_ran());
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.starts_with("version = 1\n"), "{text}");
}

/// Installs `script` as the pre-commit hook of the repository at `dir`.
fn install_hook(fx: &Fx, dir: &Path, name: &str, script: &str) {
    let hooks = fx._base.path().canonicalize().unwrap().join(name);
    std::fs::create_dir_all(&hooks).unwrap();
    let hook = hooks.join("pre-commit");
    std::fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = git_fixture::command(fx.env.home.path(), dir)
        .args(["config", "core.hooksPath", hooks.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
}

/// The code checkout and a linked worktree of it: Git exports `GIT_DIR` to the hooks of
/// the second only.
fn code_checkouts(fx: &Fx) -> [PathBuf; 2] {
    let linked = fx._base.path().canonicalize().unwrap().join("linked");
    let out = git_fixture::command(fx.env.home.path(), &fx.code)
        .args(["worktree", "add", "-q", "-b", "wt"])
        .arg(&linked)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    git_fixture::assert_worktree(fx.env.home.path(), &fx.code, &linked);
    [fx.code.clone(), linked]
}

/// Stages a change whose blob only the code repository holds, then commits it through the
/// hook in every form that hands the hook a different index: the repository's own, and the
/// temporary ones of `-a` and a pathspec.
fn code_commits(fx: &Fx, dir: &Path) -> Vec<(String, Output)> {
    let git = |args: &[&str]| {
        git_fixture::command(fx.env.home.path(), dir)
            .args(args)
            .output()
            .unwrap()
    };
    let forms: [&[&str]; 3] = [&[], &["-a"], &["--", "README"]];
    forms
        .iter()
        .enumerate()
        .map(|(i, form)| {
            let text = format!("{} {i}\n", dir.display());
            std::fs::write(dir.join("README"), text).unwrap();
            assert!(git(&["add", "README"]).status.success());
            let mut args = vec!["commit", "-qm", "code"];
            args.extend_from_slice(form);
            (format!("{} {form:?}", dir.display()), git(&args))
        })
        .collect()
}

#[test]
fn a_code_hook_checks_the_records_against_their_own_index() {
    let fx = Fx::new();
    let id = fx.add("one", &[]);
    let checkouts = code_checkouts(&fx);
    let scripts = [
        "exec tasks check".to_string(),
        // From the records directory, where nothing but the index's own location says
        // whose index it is: a main checkout's hook has no GIT_DIR.
        format!("cd '{}' && exec tasks check", fx.project.display()),
    ];
    for script in &scripts {
        install_hook(&fx, &fx.code, "code-hooks", script);
        for dir in &checkouts {
            for (form, out) in code_commits(&fx, dir) {
                assert!(out.status.success(), "{script}: {form}: {out:?}");
            }
        }
    }

    // The records' own staged changes are still guarded.
    let valid = fx.read(&id);
    fx.write(&id, "not a task record\n");
    fx.git(&["add", &fx.rel(&id)]);
    fx.write(&id, &valid);
    for script in &scripts {
        install_hook(&fx, &fx.code, "code-hooks", script);
        for dir in &checkouts {
            for (form, out) in code_commits(&fx, dir) {
                assert!(!out.status.success(), "{script}: {form}: {out:?}");
                let text = String::from_utf8_lossy(&out.stderr);
                assert!(text.contains(&id), "{script}: {form}: {out:?}");
                assert!(
                    !text.contains("staged_snapshot"),
                    "{script}: {form}: {text}"
                );
            }
        }
    }
}

#[test]
fn a_staged_check_refuses_a_code_hooks_index() {
    let fx = Fx::new();
    fx.add("one", &[]);
    install_hook(&fx, &fx.code, "code-hooks", "exec tasks check --staged");
    for dir in code_checkouts(&fx) {
        for (form, out) in code_commits(&fx, &dir) {
            assert!(!out.status.success(), "{form}: {out:?}");
            let text = String::from_utf8_lossy(&out.stderr);
            let error: serde_json::Value = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("{form}: {error}: {text}"));
            assert_eq!(error["error"]["kind"], "staged_snapshot", "{form}: {text}");
            let message = error["error"]["detail"].as_str().unwrap();
            assert!(
                message.contains("GIT_INDEX_FILE") && message.contains("records repository"),
                "{form}: {message}"
            );
        }
    }
}

#[test]
fn a_records_hook_running_plain_check_reads_the_index_being_committed() {
    let fx = Fx::new();
    let a = fx.add("a", &[]);
    let b = fx.add("b", &[]);
    install_hook(
        &fx,
        &fx.records,
        "plain-hooks",
        &format!("exec tasks check -C '{}'", fx.project.display()),
    );
    // Left out of the pathspec commit, a malformed staged record does not block it...
    let valid = fx.read(&b);
    fx.write(&b, "not a task record\n");
    fx.git(&["add", &fx.rel(&b)]);
    fx.write(&b, &valid);
    fx.append_note(&a, "committed by pathspec");
    fx.commit(&["--", &fx.rel(&a)]).unwrap();
    // ...and in the commit, it does.
    fx.append_note(&a, "committed with the index");
    fx.git(&["add", &fx.rel(&a)]);
    let refused = fx.commit(&[]).unwrap_err();
    assert!(refused.contains(&b), "{refused}");
    fx.git(&["reset", "-q", "--hard"]);

    // A custom index outside every Git directory belongs to the repository being committed.
    let custom = fx._base.path().canonicalize().unwrap().join("custom-index");
    std::fs::copy(fx.records.join(".git/index"), &custom).unwrap();
    fx.write(&b, "not a task record\n");
    let git = |args: &[&str]| {
        git_fixture::command(fx.env.home.path(), &fx.records)
            .env("GIT_INDEX_FILE", &custom)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(git(&["add", &fx.rel(&b)]).status.success());
    fx.write(&b, &valid);
    let out = git(&["commit", "-qm", "custom"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains(&b), "{out:?}");
}

#[test]
fn an_in_tree_worktree_hook_checks_the_index_being_committed() {
    let fx = Fx::new();
    let base = fx._base.path().canonicalize().unwrap();
    let main = base.join("intree");
    repo(fx.env.home.path(), &main);
    fx.env.json(&main, &["init", "--prefix", "it"]);
    let git = |dir: &Path, args: &[&str]| {
        git_fixture::command(fx.env.home.path(), dir)
            .args(args)
            .output()
            .unwrap()
    };
    let id = common::id_of(fx.env.json(&main, &["add", "one"]));
    assert!(git(&main, &["add", "-A"]).status.success());
    assert!(git(&main, &["commit", "-qm", "records"]).status.success());
    let linked = base.join("intree-wt");
    let out = git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "wt",
            linked.to_str().unwrap(),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    git_fixture::assert_worktree(fx.env.home.path(), &main, &linked);
    for args in ["check", "check --staged"] {
        install_hook(&fx, &main, "intree-hooks", &format!("exec tasks {args}"));
        let record = linked.join(format!("tasks/{id}.md"));
        let valid = std::fs::read_to_string(&record).unwrap();
        std::fs::write(&record, "not a task record\n").unwrap();
        assert!(git(&linked, &["add", "tasks"]).status.success());
        std::fs::write(&record, &valid).unwrap();
        std::fs::write(linked.join("README"), format!("{args}\n")).unwrap();
        // The pathspec commit's temporary index leaves the malformed record out.
        let out = git(&linked, &["commit", "-qm", "code", "--", "README"]);
        assert!(out.status.success(), "{args}: {out:?}");
        let out = git(&linked, &["commit", "-qm", "record"]);
        assert!(!out.status.success(), "{args}: {out:?}");
        // The main checkout's index is another worktree's: its records are unaffected.
        let out = fx
            .env
            .cmd(&linked)
            .env("GIT_DIR", main.join(".git/worktrees/intree-wt"))
            .env(
                "GIT_INDEX_FILE",
                main.join(".git/worktrees/intree-wt/index"),
            )
            .arg("check")
            .arg("-C")
            .arg(&main)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args}: {out:?}");
        assert!(git(&linked, &["reset", "-q", "--hard"]).status.success());
    }
}

#[test]
fn a_check_neither_waits_on_nor_rewrites_the_repository_index() {
    let fx = Fx::new();
    let id = fx.add("one", &[]);
    // Staged since the last commit, so the index holds no cached tree for the project.
    fx.append_note(&id, "staged");
    fx.git(&["add", &fx.rel(&id)]);
    let index = fx.records.join(".git/index");
    let before = std::fs::read(&index).unwrap();
    // Another session's commit holds the index lock.
    let lock = fx.records.join(".git/index.lock");
    std::fs::write(&lock, "").unwrap();
    for args in [&["check"][..], &["check", "--staged"]] {
        let out = fx.env.cmd(&fx.project).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert_eq!(std::fs::read(&index).unwrap(), before, "{args:?}");
    }
    assert!(lock.exists());
}

#[test]
fn an_exported_git_dir_says_whose_a_hand_named_index_is() {
    let fx = Fx::new();
    let id = fx.add("one", &[]);
    install_hook(
        &fx,
        &fx.records,
        "plain-hooks",
        &format!("exec tasks check -C '{}'", fx.project.display()),
    );
    // Records committed with an index kept in another repository's Git directory.
    let index = fx.code.join(".git/elsewhere");
    std::fs::copy(fx.records.join(".git/index"), &index).unwrap();
    let valid = fx.read(&id);
    fx.write(&id, "not a task record\n");
    let git = |args: &[&str]| {
        git_fixture::command(fx.env.home.path(), &fx.records)
            .env("GIT_DIR", fx.records.join(".git"))
            .env("GIT_WORK_TREE", &fx.records)
            .env("GIT_INDEX_FILE", &index)
            .args(args)
            .output()
            .unwrap()
    };
    assert!(git(&["add", &fx.rel(&id)]).status.success());
    fx.write(&id, &valid);
    let out = git(&["commit", "-qm", "elsewhere"]);
    assert!(!out.status.success(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&id),
        "{out:?}"
    );
}

#[test]
fn a_guard_that_cannot_read_the_index_refuses_rather_than_skips() {
    let fx = Fx::new();
    fx.add("one", &[]);
    // Neither the directory's name nor Git's refusal of the repository reads as "no staged
    // records here".
    let missing = fx._base.path().join("prefix/missing");
    for (key, value) in [
        ("TMPDIR", missing.as_os_str()),
        ("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1".as_ref()),
    ] {
        let out = fx
            .env
            .cmd(&fx.project)
            .env(key, value)
            .arg("check")
            .output()
            .unwrap();
        assert!(!out.status.success(), "{key}: {out:?}");
        let text = String::from_utf8_lossy(&out.stderr);
        assert!(text.contains("staged_snapshot"), "{key}: {text}");
    }

    let index = fx.records.join(".git/index");
    std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o000)).unwrap();
    let out = fx.env.cmd(&fx.project).arg("check").output().unwrap();
    std::fs::set_permissions(&index, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(!out.status.success(), "{out:?}");
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(
        text.contains("staged_snapshot") && text.contains(".git/index"),
        "{text}"
    );
}

#[test]
fn linking_uncommitted_spec_or_ref_defers_auto_commit_until_combined_commit() {
    let fx = Fx::new();

    // 1. Linking an uncommitted spec via `edit --spec` skips the doomed auto-commit
    //    instead of failing in `tasks check --staged`, leaves the index clean, and
    //    recovers via the named combined `tasks commit`.
    let spec_id = fx.add("Spec task", &[]);
    let spec_rel = "docs/specs/2026-12-06-draft.md";
    let spec_path = fx.project.join(spec_rel);
    std::fs::create_dir_all(spec_path.parent().unwrap()).unwrap();
    std::fs::write(&spec_path, "# Draft spec\n").unwrap();

    let head_before = fx.git(&["rev-parse", "HEAD"]);
    let edit_out = fx
        .env
        .json(&fx.code, &["edit", &spec_id, "--spec", spec_rel]);
    let warnings = edit_out["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1, "{edit_out}");
    let warning = warnings[0];
    assert!(warning.starts_with("commit_deferred:"), "{warning}");
    assert!(!warning.contains("commit_failed"), "{warning}");
    assert!(warning.contains(spec_rel), "{warning}");
    assert!(
        warning.contains(&format!("tasks commit {spec_id} {spec_rel} -m \"<msg>\"")),
        "{warning}"
    );
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]).trim(), "");
    assert_eq!(
        fx.env.json(&fx.code, &["show", &spec_id])["task"]["spec"],
        spec_rel
    );

    let committed = fx.env.json(
        &fx.code,
        &["commit", &spec_id, spec_rel, "-m", "docs(st): add spec"],
    );
    assert_eq!(committed["committed"], 2, "{committed}");
    assert_eq!(committed["warnings"], serde_json::json!([]), "{committed}");
    assert_eq!(fx.git(&["status", "--porcelain"]).trim(), "");
    assert!(
        fx.env
            .cmd(&fx.project)
            .args(["check", "--staged"])
            .output()
            .unwrap()
            .status
            .success()
    );

    // 2. Adding a task with an `input` ref to an uncommitted brief leaves both
    //    uncommitted with the same combined recovery hint, and the combined commit passes.
    let brief_rel = "docs/notes/2026-12-06-topic-brief.md";
    let brief_path = fx.project.join(brief_rel);
    std::fs::create_dir_all(brief_path.parent().unwrap()).unwrap();
    std::fs::write(&brief_path, "# Topic brief\n").unwrap();

    let head_before = fx.git(&["rev-parse", "HEAD"]);
    let add_out = fx.env.json(
        &fx.code,
        &[
            "add",
            "Brief follow-up",
            "--tldr",
            "Follow up on the brief",
            "--ref",
            &format!("brief (input, required, kind=brief): {brief_rel} — context"),
        ],
    );
    let ref_id = common::id_of(add_out.clone());
    let warnings = add_out["warnings"]
        .as_array()
        .expect("warnings array")
        .iter()
        .map(|w| w.as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1, "{add_out}");
    let warning = warnings[0];
    assert!(warning.starts_with("commit_deferred:"), "{warning}");
    assert!(!warning.contains("commit_failed"), "{warning}");
    assert!(warning.contains(brief_rel), "{warning}");
    assert!(
        warning.contains(&format!("tasks commit {ref_id} {brief_rel} -m \"<msg>\"")),
        "{warning}"
    );
    assert_eq!(fx.git(&["rev-parse", "HEAD"]), head_before);
    assert_eq!(fx.git(&["diff", "--cached", "--name-only"]).trim(), "");

    let committed = fx.env.json(
        &fx.code,
        &["commit", &ref_id, brief_rel, "-m", "docs(st): add brief"],
    );
    assert_eq!(committed["committed"], 2, "{committed}");
    assert_eq!(committed["warnings"], serde_json::json!([]), "{committed}");
    assert_eq!(fx.git(&["status", "--porcelain"]).trim(), "");
    assert!(
        fx.env
            .cmd(&fx.project)
            .args(["check", "--staged"])
            .output()
            .unwrap()
            .status
            .success()
    );

    // 3. Uncommitted `--plan` and `context` `--ref` also defer cleanly, while an
    //    `output` ref, a committed doc, and a code-tree doc still auto-commit.
    let plan_rel = "docs/plans/2026-12-06-plan.md";
    let plan_path = fx.project.join(plan_rel);
    std::fs::create_dir_all(plan_path.parent().unwrap()).unwrap();
    std::fs::write(&plan_path, "# Plan\n\n### Task 1: step\n").unwrap();
    let ctx_rel = "docs/notes/2026-12-06-bg.md";
    let ctx_path = fx.project.join(ctx_rel);
    std::fs::write(&ctx_path, "# Background\n").unwrap();

    let plan_out = fx.env.json(
        &fx.code,
        &[
            "add",
            "Plan step",
            "--plan",
            plan_rel,
            "--step",
            "Task 1: step",
            "--ref",
            &format!("bg (context): {ctx_rel}"),
        ],
    );
    let plan_id = common::id_of(plan_out.clone());
    let plan_warning = plan_out["warnings"][0].as_str().unwrap();
    assert!(
        plan_warning.starts_with("commit_deferred:"),
        "{plan_warning}"
    );
    assert!(plan_warning.contains(plan_rel), "{plan_warning}");
    assert!(plan_warning.contains(ctx_rel), "{plan_warning}");
    assert!(
        plan_warning.contains(&format!(
            "tasks commit {plan_id} {ctx_rel} {plan_rel} -m \"<msg>\""
        )),
        "{plan_warning}"
    );
    fx.env.json(
        &fx.code,
        &[
            "commit",
            &plan_id,
            ctx_rel,
            plan_rel,
            "-m",
            "docs(st): plan and context",
        ],
    );

    // An `output` ref (even with an uncommitted file on disk) still auto-commits.
    let out_rel = "docs/notes/2026-12-06-report.md";
    std::fs::write(fx.project.join(out_rel), "# Draft report\n").unwrap();
    let output_ref = fx.env.json(
        &fx.code,
        &[
            "add",
            "Output task",
            "--tldr",
            "Write a report",
            "--ref",
            &format!("report (output): {out_rel}"),
        ],
    );
    assert_eq!(
        output_ref["warnings"],
        serde_json::json!([]),
        "{output_ref}"
    );

    // A code-tree reference document (not under records) still auto-commits.
    let code_doc_rel = "docs/specs/code-kept.md";
    let code_doc = fx.code.join(code_doc_rel);
    std::fs::create_dir_all(code_doc.parent().unwrap()).unwrap();
    std::fs::write(&code_doc, "# Kept in code\n").unwrap();
    let code_out = fx.env.json(
        &fx.code,
        &[
            "add",
            "Code doc task",
            "--tldr",
            "Use the code-tree spec",
            "--spec",
            code_doc_rel,
        ],
    );
    assert_eq!(code_out["warnings"], serde_json::json!([]), "{code_out}");
    assert_eq!(
        fx.git(&["status", "--porcelain"]).trim(),
        format!("?? {PREFIX}/{out_rel}")
    );
}

#[test]
fn a_chained_ordinary_note_on_a_large_tree_batches_sibling_reads_and_keeps_future_warnings() {
    let fx = Fx::new();
    let total = 1500usize;
    let future_indices = [500usize, 1200usize];
    for i in 1..=total {
        let id = format!("{PREFIX}-{i:06x}");
        let body = if future_indices.contains(&i) {
            format!(
                "---\nformat: 9\nid: {id}\ntitle: Future {i}\nstatus: todo\npriority: 2\n\
                 created: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\n\
                 depends: []\ntags: []\n---\n\nFuture body.\n"
            )
        } else {
            format!(
                "---\nid: {id}\ntitle: Task {i}\nstatus: todo\npriority: 2\n\
                 created: 2026-11-20T00:00:00Z\nupdated: 2026-11-20T00:00:00Z\n\
                 depends: []\ntags: []\n---\n\n## Notes\n\n\
                 - 2026-11-20T00:00:00Z (main): created\n"
            )
        };
        fx.write(&id, &body);
    }
    fx.git(&["add", "-A"]);
    fx.git(&["commit", "--no-verify", "-qm", "seed 1500 records"]);

    // Prime the accepted tree via the full staged audit and capture its future warnings.
    let full = fx
        .env
        .cmd(&fx.project)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert!(full.status.success(), "{full:?}");
    let full_json: serde_json::Value = serde_json::from_slice(&full.stdout).unwrap();
    let full_future_warnings: Vec<serde_json::Value> = full_json["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "unsupported_record_version")
        .cloned()
        .collect();
    assert_eq!(full_future_warnings.len(), 2, "{full_json}");

    // First ordinary note takes the note route.
    let target = format!("{PREFIX}-000001");
    fx.append_note(&target, "first ordinary note");
    fx.git(&["add", &fx.rel(&target)]);
    fx.commit(&[]).unwrap();
    assert!(!fx.full_audit_ran(), "first note took the full audit");

    // Chained ordinary note: verify warnings match the full audit identically and the hook
    // uses batched cat-file reads instead of per-record spawns.
    fx.append_note(&target, "chained ordinary note");
    fx.git(&["add", &fx.rel(&target)]);
    let staged = fx
        .env
        .cmd(&fx.project)
        .args(["check", "--staged"])
        .output()
        .unwrap();
    assert!(staged.status.success(), "{staged:?}");
    let staged_json: serde_json::Value = serde_json::from_slice(&staged.stdout).unwrap();
    assert_eq!(
        staged_json["errors"],
        serde_json::json!([]),
        "{staged_json}"
    );
    assert_eq!(
        staged_json["warnings"],
        serde_json::Value::Array(full_future_warnings),
        "note-route warnings must match full-audit future warnings identically"
    );

    fx.commit(&[]).unwrap();
    assert!(!fx.full_audit_ran(), "chained note took the full audit");
    let cat_files = fx.cat_file_starts();
    assert!(
        cat_files.len() <= 5,
        "expected batched cat-file reads (<= 5 spawns), saw {} spawns",
        cat_files.len()
    );
    assert!(
        cat_files
            .iter()
            .any(|argv| argv.iter().any(|arg| arg == "--batch")),
        "expected a batched `git cat-file --batch` invocation: {cat_files:?}"
    );
}
