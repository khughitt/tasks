//! End-to-end CLI tests for deferrals (`--defer`) and recurring/periodic cadences (`--every`).

use crate::cli_env::{list_ids, overview_value, seed_anchor, two_roots};
use crate::common::{TestEnv, as_agent, editor_script, err_detail, err_kind, error_of, id_of};

#[test]
fn recurring_restamps_and_recovery_preserves_the_stamp() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    env.cmd(&sci)
        .args(["done", &id, "first"])
        .env("TASKS_MODEL", "A")
        .assert()
        .success();
    env.json(&sci, &["start", &id]);
    env.cmd(&sci)
        .args(["done", &id, "second"])
        .env("TASKS_MODEL", "B")
        .assert()
        .success();
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "B");

    // A bare repeat with no claim or park errors before any write.
    env.cmd(&sci)
        .args(["done", &id, "third"])
        .env("TASKS_MODEL", "C")
        .assert()
        .failure();
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "B");

    // An interrupted completion whose claim cleanup failed: the record says done
    // while this checkout still holds the claim. The retry takes the claim-release
    // branch, which is not a completion and never restamps.
    env.json(&sci, &["start", &id]);
    let path = sci.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("status: doing", "status: done")).unwrap();
    let out = env
        .cmd(&sci)
        .args(["done", &id, "cleanup"])
        .env("TASKS_MODEL", "C")
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(
        value["warnings"].to_string().contains("already completed"),
        "{value}"
    );
    assert_eq!(env.json(&sci, &["show", &id])["task"]["model"], "B");
}

#[test]
fn recurring_completion_stamps_both_and_recovery_stamps_neither() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    env.json(&sci, &["done", &id, "first"]);
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(
        v["task"]["completed"], v["periodic"]["last_done"],
        "one instant for both stamps: {v}"
    );
    let first = v["task"]["completed"].clone();
    env.json(&sci, &["start", &id]);
    let v = env.json(&sci, &["show", &id]);
    assert!(v["task"]["completed"].is_null(), "{v}");
    assert_eq!(
        v["periodic"]["last_done"], first,
        "the anchor survives: {v}"
    );
    assert!(v["task"]["started"].is_string());
    std::thread::sleep(std::time::Duration::from_millis(1100));
    env.json(&sci, &["done", &id, "second"]);
    let second = env.json(&sci, &["show", &id])["task"]["completed"].clone();
    assert_ne!(second, first);
    env.json(&sci, &["start", &id]);
    let path = sci.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("status: doing", "status: done")).unwrap();
    assert!(env.json(&sci, &["show", &id])["task"]["completed"].is_null());
    let out = env
        .cmd(&sci)
        .args(["done", &id, "cleanup"])
        .assert()
        .success();
    let value: serde_json::Value = serde_json::from_slice(&out.get_output().stdout).unwrap();
    assert!(
        value["warnings"].to_string().contains("already completed"),
        "{value}"
    );
    assert!(env.json(&sci, &["show", &id])["task"]["completed"].is_null());
}

#[test]
fn completing_a_recurrence_anchors_and_notes_every_completion_path() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    for (title, path) in [("Command", "done"), ("Flag", "flag"), ("Editor", "editor")] {
        let id = id_of(env.json(&sci, &["add", title, "--every", "30d"]));
        env.json(&sci, &["start", &id]);
        match path {
            "done" => {
                env.json(&sci, &["done", &id, "landed"]);
            }
            "flag" => {
                env.json(&sci, &["edit", &id, "--status", "done"]);
            }
            _ => {
                let editor = editor_script(&sci, "sed -i 's/^status: doing$/status: done/' \"$1\"");
                env.cmd(&sci)
                    .env("EDITOR", editor)
                    .args(["edit", &id, "--editor"])
                    .assert()
                    .success();
            }
        }
        let file = env.read(&sci, &format!("tasks/{id}.md"));
        assert!(file.contains("last_done: 2"), "{path}: {file}");
        assert_eq!(
            file.matches("completed; next due ").count(),
            1,
            "{path}: {file}"
        );
        if path == "done" {
            assert!(file.find("completed; next due ").unwrap() < file.find("landed").unwrap());
        }
    }
}

#[test]
fn ordinary_completion_paths_and_same_status_editor_do_not_create_an_anchor() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    for (title, path) in [("Command", "done"), ("Flag", "flag"), ("Editor", "editor")] {
        let id = id_of(env.json(&sci, &["add", title]));
        if path == "done" {
            env.json(&sci, &["done", &id]);
        } else if path == "flag" {
            env.json(&sci, &["edit", &id, "--status", "done"]);
        } else {
            let editor = editor_script(&sci, "sed -i 's/^status: todo$/status: done/' \"$1\"");
            env.cmd(&sci)
                .env("EDITOR", editor)
                .args(["edit", &id, "--editor"])
                .assert()
                .success();
        }
        let file = env.read(&sci, &format!("tasks/{id}.md"));
        assert!(
            !file.contains("last_done:") && !file.contains("completed; next due"),
            "{file}"
        );
    }

    let id = id_of(env.json(&sci, &["add", "Periodic", "--every", "30d"]));
    seed_anchor(&sci, &id, "2026-01-02T03:04:05Z");
    let before = env.read(&sci, &format!("tasks/{id}.md"));
    let editor = editor_script(&sci, "sed -i 's/^title: Periodic$/title: Renamed/' \"$1\"");
    env.cmd(&sci)
        .env("EDITOR", editor)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    let after = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(after.contains("last_done: 2026-01-02T03:04:05Z"));
    assert_eq!(
        after.matches("completed; next due ").count(),
        before.matches("completed; next due ").count()
    );
}

#[test]
fn recurrence_records_each_cycle_and_refuses_an_unclaimed_reclose() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    for cycle in 0..3 {
        env.json(&sci, &["start", &id]);
        env.json(&sci, &["done", &id]);
        if cycle < 2 {
            env.json(&sci, &["edit", &id, "--status", "todo"]);
        }
    }
    let file = env.read(&sci, &format!("tasks/{id}.md"));
    assert_eq!(file.matches("completed; next due ").count(), 3, "{file}");
    let before = file;
    assert_eq!(env.fail(&sci, &["done", &id]), "validation");
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), before);
    env.json(&sci, &["edit", &id, "--status", "done", "-p", "1"]);
    let after = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(after.contains("priority: 1"), "{after}");
    assert_eq!(after.matches("completed; next due ").count(), 3, "{after}");
}

#[test]
fn every_sets_and_no_every_clears_the_cadence() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let id = id_of(env.json(&sci, &["add", "Curation sweep", "--every", "30d"]));
    let file = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(file.contains("every: 30d\n"), "{file}");
    assert!(
        !file.contains("last_done:"),
        "no anchor before a completion: {file}"
    );

    env.json(&sci, &["edit", &id, "--every", "2w"]);
    assert!(
        env.read(&sci, &format!("tasks/{id}.md"))
            .contains("every: 2w\n")
    );

    assert_eq!(
        env.fail(&sci, &["edit", &id, "--every", "30m"]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["edit", &id, "--every", "0d"]),
        "validation"
    );
    assert!(
        env.read(&sci, &format!("tasks/{id}.md"))
            .contains("every: 2w\n")
    );

    seed_anchor(&sci, &id, "2026-01-02T03:04:05Z");
    let anchored = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        anchored.contains("last_done: 2026-01-02"),
        "seeded: {anchored}"
    );
    env.json(&sci, &["edit", &id, "--no-every"]);
    let cleared = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        !cleared.contains("every:") && !cleared.contains("last_done:"),
        "{cleared}"
    );

    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--every", "30d", "--no-every"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    assert_eq!(
        env.complete(&sci, "bash", 4, &["tasks", "add", "T", "--every", ""]),
        vec!["7d", "14d", "30d", "90d"]
    );
}

#[test]
fn an_editor_save_cannot_set_or_move_the_anchor() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    seed_anchor(&sci, &id, "2026-01-02T03:04:05Z");
    let before = env.read(&sci, &format!("tasks/{id}.md"));

    let move_it = editor_script(
        &sci,
        "sed -i 's/^last_done: .*/last_done: 2020-01-01T00:00:00Z/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .env("EDITOR", &move_it)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(env.read(&sci, &format!("tasks/{id}.md")), before);

    let recadence = editor_script(&sci, "sed -i 's/^every: 30d$/every: 7d/' \"$1\"");
    env.cmd(&sci)
        .env("EDITOR", &recadence)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    let after = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(after.contains("every: 7d\n"), "{after}");
    assert!(
        after.contains("last_done: 2026-01-02T03:04:05Z"),
        "anchor preserved: {after}"
    );

    let clear = editor_script(&sci, "sed -i '/^every: /d; /^last_done: /d' \"$1\"");
    env.cmd(&sci)
        .env("EDITOR", &clear)
        .args(["edit", &id, "--editor"])
        .assert()
        .success();
    let cleared = env.read(&sci, &format!("tasks/{id}.md"));
    assert!(
        !cleared.contains("every:") && !cleared.contains("last_done:"),
        "{cleared}"
    );

    let orphan = editor_script(&sci, "sed -i '/^every: /d' \"$1\"");
    let id2 = id_of(env.json(&sci, &["add", "Second sweep", "--every", "30d"]));
    seed_anchor(&sci, &id2, "2026-01-02T03:04:05Z");
    let out = env
        .cmd(&sci)
        .env("EDITOR", &orphan)
        .args(["edit", &id2, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn defer_stores_an_absolute_date_from_either_form_and_clears() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fixed = id_of(env.json(&sci, &["add", "Fixed", "--defer", "2099-01-02"]));
    let v = env.json(&sci, &["show", &fixed]);
    assert_eq!(v["task"]["defer"], "2099-01-02");
    let text = std::fs::read_to_string(sci.join(format!("tasks/{fixed}.md"))).unwrap();
    assert!(text.contains("\ndefer: 2099-01-02\n"), "{text}");

    let relative = id_of(env.json(
        &sci,
        &["add", "Relative", "--status", "idea", "--defer", "60d"],
    ));
    let stored = env.json(&sci, &["show", &relative])["task"]["defer"].clone();
    let today = time::OffsetDateTime::now_utc().date();
    let expected = today + time::Duration::days(60);
    assert_eq!(
        stored,
        format!(
            "{:04}-{:02}-{:02}",
            expected.year(),
            expected.month() as u8,
            expected.day()
        )
    );

    env.json(&sci, &["edit", &fixed, "--defer", "8w"]);
    assert_ne!(
        env.json(&sci, &["show", &fixed])["task"]["defer"],
        "2099-01-02"
    );
    env.json(&sci, &["edit", &fixed, "--no-defer"]);
    assert!(env.json(&sci, &["show", &fixed])["task"]["defer"].is_null());
    env.json(&sci, &["edit", &fixed, "--defer", "2099-01-02", "-p", "1"]);
    let v = env.json(&sci, &["show", &fixed]);
    assert_eq!(v["task"]["defer"], "2099-01-02");
    assert_eq!(v["task"]["priority"], 1);
}

#[test]
fn defer_refuses_bad_values_and_incompatible_records() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let today = time::OffsetDateTime::now_utc().date();
    let today = format!(
        "{:04}-{:02}-{:02}",
        today.year(),
        today.month() as u8,
        today.day()
    );
    for bad in [today.as_str(), "2020-01-01", "0d", "soon", "2099-13-01"] {
        let error = error_of(&env, &sci, &["add", "Bad", "--defer", bad]);
        assert_eq!(error["error"]["kind"], "validation", "{bad}: {error}");
    }
    let error = error_of(&env, &sci, &["add", "Bad", "--defer", &today]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("must be after today")
    );

    let sweep = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    let error = error_of(&env, &sci, &["edit", &sweep, "--defer", "30d"]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("defer and every cannot both be set")
    );
    let later = id_of(env.json(&sci, &["add", "Later", "--defer", "30d"]));
    let error = error_of(&env, &sci, &["edit", &later, "--every", "30d"]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("defer and every cannot both be set")
    );
    let error = error_of(
        &env,
        &sci,
        &["add", "Both", "--every", "30d", "--defer", "30d"],
    );
    assert_eq!(error["error"]["kind"], "validation");

    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    env.json(&sci, &["add", "Kid", "--parent", &goal]);
    let error = error_of(&env, &sci, &["edit", &goal, "--defer", "30d"]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("cannot be deferred"),
        "{error}"
    );
    let error = error_of(&env, &sci, &["add", "Orphan", "--parent", &later]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("is deferred and cannot have children"),
        "{error}"
    );
    let loose = id_of(env.json(&sci, &["add", "Loose"]));
    let error = error_of(&env, &sci, &["edit", &loose, "--parent", &later]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("is deferred and cannot have children"),
        "{error}"
    );

    let before = env.read(&sci, &format!("tasks/{loose}.md"));
    let reparent = editor_script(
        &sci,
        &format!("sed -i '/^priority:/a parent: {later}' \"$1\""),
    );
    let out = env
        .cmd(&sci)
        .env("EDITOR", &reparent)
        .args(["edit", &loose, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "validation");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("is deferred and cannot have children"),
        "{error}"
    );
    assert_eq!(env.read(&sci, &format!("tasks/{loose}.md")), before);

    let busy = id_of(env.json(&sci, &["add", "Busy"]));
    env.json(&sci, &["start", &busy]);
    let error = error_of(&env, &sci, &["edit", &busy, "--defer", "30d"]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("is doing"),
        "{error}"
    );
    let closed = id_of(env.json(&sci, &["add", "Closed"]));
    env.json(&sci, &["done", &closed, "x"]);
    let error = error_of(&env, &sci, &["edit", &closed, "--defer", "30d"]);
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("is done"),
        "{error}"
    );
}

#[test]
fn defer_flag_conflicts_are_usage_errors() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "--status", "idea"]));
    for args in [
        vec!["edit", id.as_str(), "--defer", "30d", "--no-defer"],
        vec!["edit", id.as_str(), "--status", "todo", "--defer", "30d"],
    ] {
        env.cmd(&sci).args(&args).assert().code(2);
    }
    assert!(env.json(&sci, &["show", &id])["task"]["defer"].is_null());
}

#[test]
fn every_status_transition_spends_a_deferral() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let cases: Vec<(&str, Vec<&str>)> = vec![
        ("todo", vec!["start"]),
        ("todo", vec!["done", "landed"]),
        ("todo", vec!["drop", "no"]),
        ("todo", vec!["shelve", "later", "--defer", "30d"]),
        ("idea", vec!["edit", "--status", "todo"]),
    ];
    for (status, action) in cases {
        let id = id_of(env.json(&sci, &["add", "T", "--status", status, "--defer", "30d"]));
        let mut args: Vec<&str> = vec![action[0], &id];
        args.extend(&action[1..]);
        env.json(&sci, &args);
        let value = env.json(&sci, &["show", &id]);
        if action[0] == "shelve" {
            assert!(value["task"]["defer"].is_string(), "{value}");
        } else {
            assert!(value["task"]["defer"].is_null(), "{action:?} left {value}");
        }
    }

    let kept = id_of(env.json(&sci, &["add", "Kept", "--defer", "30d"]));
    env.json(&sci, &["edit", &kept, "-p", "0"]);
    env.json(&sci, &["note", &kept, "still later"]);
    assert!(env.json(&sci, &["show", &kept])["task"]["defer"].is_string());
    env.json(&sci, &["edit", &kept, "--status", "todo"]);
    assert!(
        env.json(&sci, &["show", &kept])["task"]["defer"].is_string(),
        "same status is not a transition"
    );

    let blocked = id_of(env.json(&sci, &["add", "Blocked", "--defer", "2099-01-02"]));
    env.json(&sci, &["block", &blocked, "blocked"]);
    env.json(&sci, &["edit", &blocked, "--defer", "2099-01-02"]);
    env.json(&sci, &["block", &blocked, "still blocked"]);
    let v = env.json(&sci, &["show", &blocked]);
    assert_eq!(v["task"]["status"], "blocked");
    assert_eq!(v["task"]["defer"], "2099-01-02", "{v}");
}

#[test]
fn editor_saves_follow_the_one_thing_per_save_rule_for_defer() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "--defer", "30d"]));

    let editor = editor_script(&sci, "sed -i 's/^status: todo$/status: doing/' \"$1\"");
    env.cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    let value = env.json(&sci, &["show", &id]);
    assert_eq!(value["task"]["status"], "doing");
    assert!(value["task"]["defer"].is_null(), "{value}");

    let editor = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\ndefer: 2099-01-02/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .args(["edit", &id, "--editor"])
        .env("EDITOR", &editor)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert_eq!(err_kind(&out), "validation");
    assert!(
        err_detail(&out).contains("is doing"),
        "{}",
        err_detail(&out)
    );
    assert!(env.json(&sci, &["show", &id])["task"]["defer"].is_null());

    let both = id_of(env.json(
        &sci,
        &["add", "Both", "--status", "idea", "--defer", "2099-01-02"],
    ));
    let editor = editor_script(
        &sci,
        "sed -i -e 's/^status: idea$/status: todo/' -e 's/^defer: 2099-01-02$/defer: 2099-06-01/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .args(["edit", &both, "--editor"])
        .env("EDITOR", &editor)
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(
        err_detail(&out).contains("cannot also change defer"),
        "{}",
        err_detail(&out)
    );
    let value = env.json(&sci, &["show", &both]);
    assert_eq!(value["task"]["status"], "idea");
    assert_eq!(value["task"]["defer"], "2099-01-02");

    let plain = id_of(env.json(&sci, &["add", "Plain", "--status", "idea"]));
    let editor = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\ndefer: 2026-01-01/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &plain, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["show", &plain])["task"]["defer"],
        "2026-01-01"
    );

    env.json(&sci, &["edit", &plain, "--status", "todo"]);
    env.json(&sci, &["edit", &plain, "--defer", "30d"]);
    let value = env.json(&sci, &["show", &plain]);
    assert_eq!(value["task"]["status"], "todo");
    assert!(value["task"]["defer"].is_string());
}

#[test]
fn a_recurrence_reopens_straight_to_doing_and_parks_only_once_open() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    env.json(&sci, &["start", &id]);
    env.json(&sci, &["done", &id]);

    // Seed a distinctly older anchor so that "the anchor moved" is provable. Timestamps
    // have second precision, so comparing two same-second stamps would prove nothing.
    seed_anchor(&sci, &id, "2020-03-04T05:06:07Z");

    // An overdue recurrence reopens directly.
    let v = env.json(&sci, &["start", &id]);
    assert_eq!(v["id"], id);
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "doing");

    // Running early re-anchors from that close, replacing the seeded value.
    env.json(&sci, &["done", &id]);
    let after = env.json(&sci, &["show", &id])["task"]["last_done"]
        .as_str()
        .unwrap()
        .to_string();
    assert_ne!(after, "2020-03-04T05:06:07Z", "the anchor was replaced");
    assert!(after.starts_with("20"), "{after}");
    assert!(
        after.as_str() > "2020-03-04T05:06:07Z",
        "the anchor moved forward: {after}"
    );

    // A closed recurrence cannot be parked; reopen first (docs/task-model.md).
    assert_eq!(
        env.fail(&sci, &["park", &id, "ask the user"]),
        "invalid_transition"
    );
    // Freshly completed: not yet due, but early reopening is allowed too.
    env.json(&sci, &["start", &id]);
    env.json(&sci, &["park", &id, "ask the user", "--waiting-on", "user"]);
    assert_eq!(env.json(&sci, &["list", "--parked"])["tasks"][0]["id"], id);

    // An ordinary closed task still cannot reopen straight to doing.
    let plain = id_of(env.json(&sci, &["add", "One off"]));
    env.json(&sci, &["done", &plain]);
    assert_eq!(env.fail(&sci, &["start", &plain]), "invalid_transition");
}

#[test]
fn a_due_recurrence_is_ready_and_an_anchored_one_is_not() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    // not due: anchored at this moment by its own completion
    let anchored = id_of(env.json(&sci, &["add", "Fresh sweep", "-p", "1", "--every", "30d"]));
    env.json(&sci, &["start", &anchored]);
    env.json(&sci, &["done", &anchored]);

    // due: closed with no anchor, then given a cadence (docs/task-model.md)
    let due = id_of(env.json(&sci, &["add", "Overdue sweep", "-p", "0"]));
    env.json(&sci, &["done", &due]);
    env.json(&sci, &["edit", &due, "--every", "30d"]);

    let ready = env.json(&sci, &["ready"]);
    let ids: Vec<&str> = ready["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![due.as_str()], "{ready}");
    assert_eq!(ready["tasks"][0]["status"], "done", "the record is closed");
    assert_eq!(env.json(&sci, &["next"])["next"]["task"]["id"], due);

    // A due record satisfies a dependent, because it is closed (docs/task-model.md).
    let dependent = id_of(env.json(&sci, &["add", "Follows", "-p", "2", "--depends", &due]));
    let ids: Vec<String> = env.json(&sci, &["ready"])["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains(&dependent), "{ids:?}");

    // Once started it is open, and holds the dependent (docs/task-model.md).
    env.json(&sci, &["start", &due]);
    let ids: Vec<String> = env.json(&sci, &["ready"])["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect();
    assert!(!ids.contains(&dependent), "{ids:?}");
}

#[test]
fn a_due_recurrence_keeps_priority_order_and_respects_another_checkouts_claim() {
    let mut env = TestEnv::new();
    let a = env.init("sci");
    let b = env.init_forced("sci");
    let due = id_of(env.json(&a, &["add", "Due", "-p", "2"]));
    env.json(&a, &["done", &due]);
    env.json(&a, &["edit", &due, "--every", "30d"]);
    let urgent = id_of(env.json(&a, &["add", "Urgent", "-p", "1"]));
    let ready = env.json(&a, &["ready"]);
    assert_eq!(ready["tasks"][0]["id"], urgent);
    assert_eq!(ready["tasks"][1]["id"], due);
    std::fs::copy(
        a.join(format!("tasks/{due}.md")),
        b.join(format!("tasks/{due}.md")),
    )
    .unwrap();
    as_agent(&env, &b, "other")
        .args(["start", &due])
        .assert()
        .success();
    let ready = env.json(&a, &["ready"]);
    assert_eq!(ready["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(ready["tasks"][0]["id"], urgent);
    assert!(
        ready["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&due) && w.contains("claimed") && w.contains("--force")
        }),
        "{ready}"
    );
}

#[test]
fn the_periodic_object_is_the_json_contract() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    // No cadence: periodic is omitted everywhere.
    let plain = id_of(env.json(&sci, &["add", "One off"]));
    assert_eq!(env.json(&sci, &["show", &plain]).get("periodic"), None);
    assert_eq!(env.json(&sci, &["list"])["tasks"][0].get("periodic"), None);
    // close it so it cannot compete for the head of `ready` below
    env.json(&sci, &["done", &plain]);

    // open with a cadence: present, but no pending recurrence (docs/task-model.md)
    let open = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    let v = env.json(&sci, &["show", &open]);
    assert_eq!(v["periodic"]["every"], "30d");
    assert!(v["periodic"].get("last_done").is_none());
    assert!(v["periodic"].get("due").is_none());
    assert_eq!(v["periodic"]["due_now"], false);

    // closed and anchored: a computable date, not yet due
    env.json(&sci, &["start", &open]);
    env.json(&sci, &["done", &open]);
    let v = env.json(&sci, &["show", &open]);
    assert!(v["periodic"]["last_done"].is_string());
    assert!(v["periodic"]["due"].as_str().unwrap().ends_with('Z'));
    assert_eq!(v["periodic"]["due_now"], false);

    // Closed and unanchored: due now, with no computable date -- an absent `due`
    // alone cannot express (docs/task-model.md)
    let due = id_of(env.json(&sci, &["add", "Overdue"]));
    env.json(&sci, &["done", &due]);
    env.json(&sci, &["edit", &due, "--every", "30d"]);
    let v = env.json(&sci, &["show", &due]);
    assert!(v["periodic"].get("due").is_none());
    assert_eq!(v["periodic"]["due_now"], true);

    // the same object rides on list rows and on next; `due` is the only ready task
    let rows = env.json(&sci, &["ready"]);
    assert_eq!(rows["tasks"].as_array().unwrap().len(), 1, "{rows}");
    assert_eq!(rows["tasks"][0]["id"], due);
    assert_eq!(rows["tasks"][0]["periodic"]["due_now"], true);
    assert_eq!(
        env.json(&sci, &["next"])["next"]["periodic"]["due_now"],
        true
    );
    // Reopening retains history but suspends dueness; dropping ends it.
    env.json(&sci, &["start", &open]);
    let reopened = env.json(&sci, &["show", &open]);
    assert!(reopened["periodic"]["last_done"].is_string());
    assert!(reopened["periodic"]["due"].is_null());
    assert_eq!(reopened["periodic"]["due_now"], false);
    env.json(&sci, &["drop", &open]);
    let dropped = env.json(&sci, &["show", &open]);
    assert_eq!(dropped["periodic"], reopened["periodic"]);
}

#[test]
fn deferred_object_rides_show_list_next_and_parked_rows() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Later", "--defer", "2099-01-02"]));
    let plain = id_of(env.json(&sci, &["add", "Now"]));
    let v = env.json(&sci, &["show", &id]);
    assert_eq!(v["deferred"]["until"], "2099-01-02");
    assert_eq!(v["deferred"]["due"], false);
    assert!(env.json(&sci, &["show", &plain])["deferred"].is_null());
    let list = env.json(&sci, &["list"]);
    let row = list["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == id)
        .unwrap();
    assert_eq!(row["deferred"]["until"], "2099-01-02");
    assert_eq!(row["deferred"]["due"], false);

    // A due record, through the editor.
    let due = id_of(env.json(&sci, &["add", "Due", "--status", "idea"]));
    let editor = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\ndefer: 2026-01-01/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &due, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    let v = env.json(&sci, &["show", &due]);
    assert_eq!(v["deferred"]["until"], "2026-01-01");
    assert_eq!(v["deferred"]["due"], true);

    as_agent(&env, &sci, "agent-a")
        .args(["park", &id, "later"])
        .assert()
        .success();
    let parked = env.json(&sci, &["list", "--parked"]);
    assert_eq!(parked["tasks"][0]["id"], id);
    assert_eq!(parked["tasks"][0]["deferred"]["until"], "2099-01-02");
}

#[test]
fn a_due_row_shows_its_cadence_and_due_date() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let due = id_of(env.json(&sci, &["add", "Overdue sweep"]));
    env.json(&sci, &["done", &due]);
    env.json(&sci, &["edit", &due, "--every", "30d"]);

    let text = env.pretty(&sci, &["ready"]);
    assert!(text.contains("done"), "the status column is honest: {text}");
    assert!(text.contains("every 30d, due now"), "{text}");
    assert!(text.is_ascii(), "pretty output is ASCII only: {text}");

    let shown = env.pretty(&sci, &["show", &due]);
    assert_eq!(
        overview_value(&shown, "every").as_deref(),
        Some("30d, due now")
    );

    // An anchored, not-yet-due recurrence is not in ready at all, and its show page
    // carries a real date.
    let anchored = id_of(env.json(&sci, &["add", "Fresh sweep", "--every", "2w"]));
    env.json(&sci, &["start", &anchored]);
    env.json(&sci, &["done", &anchored]);
    let shown = env.pretty(&sci, &["show", &anchored]);
    assert!(
        overview_value(&shown, "every")
            .unwrap()
            .starts_with("2w, due 2")
    );
    assert!(
        !env.pretty(&sci, &["ready"]).contains(&anchored),
        "not due yet"
    );
}

#[test]
fn list_periodic_shows_the_series_in_due_order() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let open = id_of(env.json(&sci, &["add", "Open sweep", "--every", "90d"]));
    let soon = id_of(env.json(&sci, &["add", "Soon", "--every", "7d"]));
    env.json(&sci, &["start", &soon]);
    env.json(&sci, &["done", &soon]);
    let later = id_of(env.json(&sci, &["add", "Later", "--every", "90d"]));
    env.json(&sci, &["start", &later]);
    env.json(&sci, &["done", &later]);
    let overdue = id_of(env.json(&sci, &["add", "Overdue"]));
    env.json(&sci, &["done", &overdue]);
    env.json(&sci, &["edit", &overdue, "--every", "30d"]);
    let plain = id_of(env.json(&sci, &["add", "Not periodic"]));

    let rows = env.json(&sci, &["list", "--periodic"]);
    let ids: Vec<&str> = rows["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    // unanchored due-now first, then anchored by due ascending, then everything else
    assert_eq!(
        ids,
        vec![
            overdue.as_str(),
            soon.as_str(),
            later.as_str(),
            open.as_str()
        ]
    );
    assert!(!ids.contains(&plain.as_str()), "{ids:?}");

    // It bypasses the default open-status filter: most of a healthy series is closed.
    assert_eq!(rows["tasks"][1]["status"], "done");

    // The limit applies after the due order.
    let limited = env.json(&sci, &["list", "--periodic", "-n", "2"]);
    let ids: Vec<&str> = limited["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![overdue.as_str(), soon.as_str()]);

    let text = env.pretty(&sci, &["list", "--periodic"]);
    assert!(
        text.contains("now"),
        "the unanchored due cell reads now: {text}"
    );
    assert!(
        text.contains(" -  "),
        "an open row's due cell is a dash: {text}"
    );

    // Ordinary filters intersect, and validation survives: a bad parent still errors.
    env.json(&sci, &["edit", &overdue, "--tag", "sweep"]);
    let tagged = env.json(&sci, &["list", "--periodic", "--tag", "sweep"]);
    assert_eq!(tagged["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(
        env.fail(&sci, &["list", "--periodic", "--parent", "sci-ffffff"]),
        "task_not_found"
    );
    // An explicit --status still narrows.
    let closed = env.json(&sci, &["list", "--periodic", "--status", "done"]);
    assert_eq!(closed["tasks"].as_array().unwrap().len(), 3);

    // The ordering flags conflict, as they do for --parked.
    for flag in [
        ["--sort", "created"].as_slice(),
        ["--reverse"].as_slice(),
        ["--parked"].as_slice(),
    ] {
        let mut args = vec!["list", "--periodic"];
        args.extend_from_slice(flag);
        let out = env.cmd(&sci).args(&args).output().unwrap();
        assert!(
            !out.status.success(),
            "{flag:?} must conflict with --periodic"
        );
    }
    // Periodic filtering keeps the ordinary dependency diagnostics.
    let path = sci.join(format!("tasks/{open}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, text.replace("depends: []", "depends: [sci-ffffff]")).unwrap();
    let rows = env.json(&sci, &["list", "--periodic"]);
    assert!(
        rows["warnings"].as_array().unwrap().iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&open) && w.contains("sci-ffffff") && w.contains("unreachable")
        }),
        "{rows}"
    );
}

#[test]
fn a_goal_is_never_periodic_in_either_direction() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");

    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    let child = id_of(env.json(&sci, &["add", "Piece", "--parent", &goal]));

    // A task that already has children cannot be given a cadence: `is_ready` excludes
    // goals, so it could never fire (docs/task-model.md).
    assert_eq!(
        env.fail(&sci, &["edit", &goal, "--every", "30d"]),
        "validation"
    );
    assert!(
        !env.read(&sci, &format!("tasks/{goal}.md"))
            .contains("every:")
    );

    // And a recurrence cannot acquire children, through add or through edit.
    let sweep = id_of(env.json(&sci, &["add", "Sweep", "--every", "30d"]));
    assert_eq!(
        env.fail(&sci, &["edit", &child, "--parent", &sweep]),
        "validation"
    );
    assert_eq!(
        env.fail(&sci, &["add", "Under a sweep", "--parent", &sweep]),
        "validation"
    );

    // The editor save goes through the same choke point.
    let before = env.read(&sci, &format!("tasks/{child}.md"));
    let reparent = editor_script(
        &sci,
        &format!("sed -i 's/^parent: .*/parent: {sweep}/' \"$1\""),
    );
    let out = env
        .cmd(&sci)
        .env("EDITOR", &reparent)
        .args(["edit", &child, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "validation");
    assert!(error["error"]["detail"].as_str().unwrap().contains(&sweep));
    assert_eq!(env.read(&sci, &format!("tasks/{child}.md")), before);

    let cadence = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\nevery: 30d/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .env("EDITOR", &cadence)
        .args(["edit", &goal, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "validation");
    assert!(error["error"]["detail"].as_str().unwrap().contains(&goal));
    assert!(
        !env.read(&sci, &format!("tasks/{goal}.md"))
            .contains("every:")
    );

    // Dropping the cadence lets it be a goal again.
    env.json(&sci, &["edit", &sweep, "--no-every"]);
    env.json(&sci, &["add", "Under a former sweep", "--parent", &sweep]);
}

#[test]
fn deferred_work_is_hidden_from_ready_next_and_sample_with_one_warning() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let soon = id_of(env.json(&sci, &["add", "Soon", "-p", "0", "--defer", "2099-01-02"]));
    let later = id_of(env.json(&sci, &["add", "Later", "-p", "0", "--defer", "2099-06-01"]));
    let plain = id_of(env.json(&sci, &["add", "Plain", "-p", "3"]));
    let idea = id_of(env.json(
        &sci,
        &["add", "Idea", "--status", "idea", "--defer", "2099-01-02"],
    ));
    let ready = env.json(&sci, &["ready"]);
    let ids: Vec<&str> = ready["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![plain.as_str()], "{ready}");
    assert_eq!(ready["warnings"].as_array().unwrap().len(), 1, "{ready}");
    assert_eq!(
        ready["warnings"][0],
        "2 deferred tasks omitted, next due 2099-01-02; `tasks list --deferred` shows them"
    );
    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], plain);
    assert!(
        next["warnings"]
            .to_string()
            .contains("2 deferred tasks omitted"),
        "{next}"
    );
    for seed in ["1", "2", "3", "4", "5"] {
        let sample = env.json(
            &sci,
            &["sample", "-n", "10", "--older-than", "0d", "--seed", seed],
        );
        let ids: Vec<&str> = sample["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, vec![plain.as_str()], "seed {seed}: {sample}");
    }
    let _ = (&soon, &later, &idea);
}

#[test]
fn deferral_omissions_count_only_what_would_otherwise_be_handed_out() {
    let mut env = TestEnv::new();
    let (sci, other) = two_roots(&mut env);
    let counted = id_of(env.json(
        &sci,
        &[
            "add",
            "Counted",
            "-p",
            "1",
            "--size",
            "s",
            "--complexity",
            "low",
            "--defer",
            "2099-01-02",
        ],
    ));
    let waiting = id_of(env.json(&sci, &["add", "Waiting", "--defer", "2099-01-02"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &waiting, "ask", "--waiting-on", "user"])
        .assert()
        .success();
    let claimed = id_of(env.json(&sci, &["add", "Claimed", "--defer", "2099-01-02"]));
    std::fs::copy(
        sci.join(format!("tasks/{claimed}.md")),
        other.join(format!("tasks/{claimed}.md")),
    )
    .unwrap();
    as_agent(&env, &other, "agent-b")
        .args(["start", &claimed])
        .assert()
        .success();
    let gate = id_of(env.json(&sci, &["add", "Gate"]));
    env.json(
        &sci,
        &["add", "Held", "--defer", "2099-01-02", "--depends", &gate],
    );
    let big = id_of(env.json(
        &sci,
        &[
            "add",
            "Big",
            "--size",
            "l",
            "--complexity",
            "high",
            "--defer",
            "2099-01-02",
        ],
    ));
    let ready = env.json(&sci, &["ready"]);
    assert!(
        ready["warnings"]
            .to_string()
            .contains("2 deferred tasks omitted"),
        "counted and big: {ready}"
    );
    let ready = env.json(&sci, &["ready", "--size", "s"]);
    assert!(
        ready["warnings"]
            .to_string()
            .contains("1 deferred task omitted"),
        "{ready}"
    );
    let ready = env.json(&sci, &["ready", "--parallel"]);
    assert!(
        !ready["warnings"].to_string().contains("deferred task"),
        "{ready}"
    );
    let ready = env.json(&sci, &["ready", "--max-complexity", "low"]);
    assert!(
        ready["warnings"]
            .to_string()
            .contains("1 deferred task omitted"),
        "{ready}"
    );
    let next = env.json(&sci, &["next", "--max-complexity", "low"]);
    assert!(
        next["warnings"]
            .to_string()
            .contains("1 deferred task omitted"),
        "{next}"
    );
    let _ = (&counted, &big);
}

#[test]
fn a_due_deferral_is_back_in_ready_next_and_sample() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let due = id_of(env.json(&sci, &["add", "Due", "-p", "0"]));
    let editor = editor_script(
        &sci,
        "sed -i 's/^priority: 0$/priority: 0\\ndefer: 2026-01-01/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &due, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    let ready = env.json(&sci, &["ready"]);
    assert_eq!(ready["tasks"][0]["id"], due);
    assert_eq!(ready["tasks"][0]["deferred"]["due"], true);
    assert!(ready["warnings"].as_array().unwrap().is_empty(), "{ready}");
    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], due);
    assert_eq!(next["next"]["deferred"]["due"], true, "{next}");
    let sample = env.json(
        &sci,
        &["sample", "-n", "10", "--older-than", "0d", "--seed", "1"],
    );
    assert_eq!(sample["tasks"][0]["id"], due);
}

#[test]
fn a_deferred_parked_idea_is_omitted_from_next_with_the_warning() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let idea = id_of(env.json(
        &sci,
        &["add", "Idea", "--status", "idea", "--defer", "2099-01-02"],
    ));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &idea, "scope it"])
        .assert()
        .success();
    let next = env.json(&sci, &["next"]);
    assert!(next["next"].is_null(), "{next}");
    assert!(
        next["warnings"]
            .to_string()
            .contains("1 deferred task omitted, next due 2099-01-02"),
        "{next}"
    );
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["parked"][0]["id"], idea, "{prime}");
    let todo = id_of(env.json(&sci, &["add", "Todo", "--defer", "2099-01-02"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &todo, "resume"])
        .assert()
        .success();
    let next = env.json(&sci, &["next"]);
    assert!(
        next["warnings"]
            .to_string()
            .contains("2 deferred tasks omitted"),
        "{next}"
    );
}

#[test]
fn a_deferred_todo_still_holds_its_dependents() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let gate = id_of(env.json(&sci, &["add", "Gate", "--defer", "2099-01-02"]));
    let after = id_of(env.json(&sci, &["add", "After", "--depends", &gate]));
    let ready = env.json(&sci, &["ready"]);
    assert!(ready["tasks"].as_array().unwrap().is_empty(), "{ready}");
    env.json(&sci, &["start", &gate]);
    env.json(&sci, &["done", &gate, "opened"]);
    assert_eq!(env.json(&sci, &["ready"])["tasks"][0]["id"], after);
}

#[test]
fn list_deferred_orders_by_date_with_due_first_and_conflicts_with_orderings() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let later = id_of(env.json(
        &sci,
        &["add", "Later", "--defer", "2099-06-01", "--tag", "x"],
    ));
    let soon = id_of(env.json(
        &sci,
        &["add", "Soon", "--status", "idea", "--defer", "2099-01-02"],
    ));
    let due = id_of(env.json(&sci, &["add", "Due", "--tag", "x"]));
    let editor = editor_script(
        &sci,
        "sed -i 's/^priority: 2$/priority: 2\\ndefer: 2026-01-01/' \"$1\"",
    );
    env.cmd(&sci)
        .args(["edit", &due, "--editor"])
        .env("EDITOR", &editor)
        .assert()
        .success();
    env.json(&sci, &["add", "Plain"]);
    let v = env.json(&sci, &["list", "--deferred"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        vec![due.as_str(), soon.as_str(), later.as_str()],
        "{v}"
    );
    // The limit applies after the due order, due ones leading.
    let v = env.json(&sci, &["list", "--deferred", "-n", "1"]);
    assert_eq!(v["tasks"][0]["id"].as_str().unwrap(), due.as_str(), "{v}");
    assert_eq!(v["tasks"].as_array().unwrap().len(), 1);
    let v = env.json(&sci, &["list", "--deferred", "--tag", "x"]);
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![due.as_str(), later.as_str()], "{v}");
    let pretty = env.pretty(&sci, &["list", "--deferred"]);
    assert!(pretty.contains("2099-06-01"), "{pretty}");
    assert!(pretty.contains("defer 2099-06-01"), "{pretty}");
    assert!(pretty.contains("due 2026-01-01"), "{pretty}");
    for extra in [
        vec!["--sort", "updated"],
        vec!["--reverse"],
        vec!["--parked"],
        vec!["--periodic"],
    ] {
        let mut args = vec!["list", "--deferred"];
        args.extend(extra);
        env.cmd(&sci).args(&args).assert().code(2);
    }
}

#[test]
fn list_periodic_keeps_its_pool_under_a_filter() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let sweep = id_of(env.json(&sci, &["add", "Sweep", "--size", "s", "--every", "30d"]));
    env.json(&sci, &["start", &sweep]);
    env.json(&sci, &["done", &sweep, "swept"]);
    assert_eq!(
        list_ids(&env.json(&sci, &["list", "--periodic", "--size", "s"])),
        [sweep]
    );
    assert!(list_ids(&env.json(&sci, &["list", "--periodic", "--size", "m"])).is_empty());
}
