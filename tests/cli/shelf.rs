//! End-to-end CLI tests for `shelve`, `unshelve`, and shelf review checkpoints.

use crate::common::{
    TestEnv, as_agent, check_findings, editor_script, error_of, id_of, isolated_worktree,
    write_claim, write_park,
};

#[test]
fn shelf_is_discoverable_but_excluded_from_execution_views() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["shelve", &id, "--defer", "30d", "later"]);

    let ids = |value: &serde_json::Value| -> Vec<String> {
        value["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(ids(&env.json(&sci, &["list"])), std::slice::from_ref(&id));
    assert_eq!(
        ids(&env.json(&sci, &["list", "--status", "shelved"])),
        std::slice::from_ref(&id)
    );
    assert!(ids(&env.json(&sci, &["ready"])).is_empty());
    assert!(env.json(&sci, &["next"])["next"].is_null());
    let eligible = id_of(env.json(&sci, &["add", "Eligible", "--status", "idea"]));
    assert_eq!(
        ids(&env.json(
            &sci,
            &["sample", "-n", "5", "--seed", "1", "--older-than", "0d"]
        )),
        [eligible]
    );

    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["counts"]["shelved"], 1);
    assert_eq!(prime["counts"]["idea"], 1);
    assert!(env.pretty(&sci, &["prime"]).contains("shelved 1"));
}

#[test]
fn tree_shows_shelved_children_but_roadmap_hides_every_shelved_node() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "2"]));
    let child = id_of(env.json(&sci, &["add", "Child", "--parent", &goal]));
    let subgoal = id_of(env.json(&sci, &["add", "Subgoal", "--parent", &goal]));
    let leaf = id_of(env.json(&sci, &["add", "Leaf", "--parent", &subgoal]));
    let root = id_of(env.json(&sci, &["add", "Root", "--status", "idea"]));
    let root_child = id_of(env.json(&sci, &["add", "Root child", "--parent", &root]));
    env.json(&sci, &["shelve", &child, "--defer", "30d", "later"]);
    env.json(&sci, &["shelve", &leaf, "--defer", "30d", "later"]);
    env.json(&sci, &["shelve", &subgoal, "--defer", "30d", "later"]);
    env.json(&sci, &["shelve", &root_child, "--defer", "30d", "later"]);
    env.json(&sci, &["shelve", &root, "--defer", "30d", "later"]);

    let tree = env.json(&sci, &["tree"]);
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 1, "{tree}");
    assert_eq!(tree["nodes"][0]["id"], goal);
    let children = tree["nodes"][0]["children"].as_array().unwrap();
    assert_eq!(children.len(), 2);
    assert!(children.iter().any(|node| node["id"] == child));
    let subgoal_node = children.iter().find(|node| node["id"] == subgoal).unwrap();
    assert_eq!(subgoal_node["children"][0]["id"], leaf);
    assert_eq!(
        env.json(&sci, &["tree", "--all"])["nodes"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["roadmap"].as_array().unwrap().len(), 1, "{prime}");
    assert_eq!(prime["roadmap"][0]["id"], goal);
    fn assert_no_shelves(nodes: &[serde_json::Value]) {
        for node in nodes {
            assert_ne!(node["status"], "shelved", "{node}");
            if let Some(children) = node["children"].as_array() {
                assert_no_shelves(children);
            }
        }
    }
    assert_no_shelves(prime["roadmap"].as_array().unwrap());

    let shown = env.json(&sci, &["show", &goal]);
    assert_eq!(
        shown["children"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| node["id"] == child)
            .unwrap()["status"],
        "shelved"
    );
    assert_eq!(
        env.json(&sci, &["projects"])["projects"][0]["counts"]["shelved"],
        5
    );

    let error = error_of(&env, &sci, &["done", &goal]);
    assert_eq!(error["error"]["kind"], "open_descendants");
    assert!(error["error"]["detail"].as_str().unwrap().contains(&leaf));
    assert_eq!(env.json(&sci, &["show", &goal])["task"]["status"], "todo");

    env.json(&sci, &["unshelve", &child]);
    env.json(&sci, &["unshelve", &root_child]);
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["roadmap"].as_array().unwrap().len(), 1, "{prime}");
    assert_eq!(prime["roadmap"][0]["id"], goal);
    assert_eq!(prime["roadmap"][0]["children"][0]["id"], child);
    assert!(
        prime["roadmap"]
            .as_array()
            .unwrap()
            .iter()
            .all(|node| node["id"] != root)
    );
    assert_eq!(
        env.json(&sci, &["tree"])["nodes"].as_array().unwrap().len(),
        1
    );
}

#[test]
fn parked_shelved_task_is_visible_but_never_a_next_candidate() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["shelve", &id, "--defer", "30d", "later"]);
    write_park(
        &env,
        "sci",
        &id,
        "agent-a",
        "agent",
        &sci.display().to_string(),
    );

    assert!(env.json(&sci, &["next"])["next"].is_null());
    let prime = env.json(&sci, &["prime"]);
    assert_eq!(prime["parked"][0]["status"], "shelved");
    let parked = env.json(&sci, &["list", "--parked"]);
    assert_eq!(parked["tasks"][0]["status"], "shelved");
}

#[test]
fn check_warns_when_open_work_depends_on_shelved_work() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let dep = id_of(env.json(&sci, &["add", "Dep", "-p", "2"]));
    let work = id_of(env.json(&sci, &["add", "Work", "-p", "2", "--depends", &dep]));
    let dropped = id_of(env.json(&sci, &["add", "Dropped", "-p", "2", "--depends", &dep]));
    env.json(&sci, &["drop", &dropped, "no longer needed"]);
    env.json(&sci, &["shelve", &dep, "--defer", "30d", "later"]);

    assert!(
        env.json(&sci, &["ready"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|task| task["id"] != work)
    );

    let check = env.check(&sci);
    let warnings: Vec<_> = check["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|warning| warning["kind"] == "shelved_dep")
        .collect();
    assert_eq!(warnings.len(), 1, "{check}");
    let warning = warnings[0];
    assert_eq!(warning["id"], work);
    assert_eq!(
        warning["detail"],
        format!(
            "depends on shelved {dep}, keeping this task blocked: replace the shelf with a dependency (`tasks unshelve {dep}`, then `tasks dep {dep} --on <awaited>`), unshelve {dep} or drop the edge (`tasks dep {work} --rm {dep}`) if the wait is no longer intended, or keep both when the shelf records a wake condition no task can stand for"
        )
    );

    env.json(&sci, &["shelve", &work, "--defer", "30d", "later"]);
    assert!(
        !env.check(&sci)["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| warning["kind"] == "shelved_dep")
    );

    // A goal deliberately depending on a shelved future stage remains blocked and retains
    // the shelved_dep warning with the intentional-wait disposition (a note never suppresses it).
    let prereq = id_of(env.json(&sci, &["add", "Earlier stage", "-p", "2"]));
    let stage = id_of(env.json(&sci, &["add", "Future stage", "-p", "2"]));
    let goal = id_of(env.json(
        &sci,
        &["add", "Overall goal", "-p", "1", "--depends", &stage],
    ));
    env.json(&sci, &["done", &prereq, "evidence collected"]);
    env.json(
        &sci,
        &[
            "shelve",
            &stage,
            "--defer",
            "30d",
            "--wake-on",
            &prereq,
            "wait for upstream release; retain goal dependency",
        ],
    );
    assert_eq!(env.fail(&sci, &["done", &goal]), "open_dependencies");
    let check = env.check(&sci);
    let warning = check["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|warning| warning["kind"] == "shelved_dep")
        .unwrap_or_else(|| panic!("{check}"));
    assert_eq!(warning["id"], goal);
    assert_eq!(
        warning["detail"],
        format!(
            "depends on shelved {stage}, keeping this task blocked: replace the shelf with a dependency (`tasks unshelve {stage}`, then `tasks dep {stage} --on <awaited>`), unshelve {stage} or drop the edge (`tasks dep {goal} --rm {stage}`) if the wait is no longer intended, or keep both when the shelf records a wake condition no task can stand for"
        )
    );
}

#[test]
fn shelve_writes_the_status_and_the_note_and_unshelve_returns_to_idea() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2", "--size", "s"]));
    let v = env.json(
        &sci,
        &[
            "shelve",
            &id,
            "--defer",
            "30d",
            "when profiles have two consumers",
        ],
    );
    assert_eq!(v["id"], id);
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["status"], "shelved");
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(
        notes.last().unwrap()["text"],
        "shelved: when profiles have two consumers"
    );
    assert_eq!(shown["task"]["size"], "s", "fields survive the shelf");

    env.json(&sci, &["unshelve", &id]);
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["status"], "idea");
    let notes = shown["task"]["notes"].as_array().unwrap();
    assert_eq!(notes.last().unwrap()["text"], "unshelved");
}

#[test]
fn shelve_requires_a_wake_condition_and_unshelve_requires_shelved() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    let out = env
        .cmd(&sci)
        .args(["shelve", "--defer", "30d", &id])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "usage error, nothing written");
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "todo");

    let err = error_of(&env, &sci, &["unshelve", &id]);
    assert_eq!(err["error"]["kind"], "invalid_transition");
    assert!(
        err["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("unshelve requires shelved")
    );
}

#[test]
fn shelve_follows_the_claim_rules_and_clears_a_park_and_its_escalation() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let held = id_of(env.json(&sci, &["add", "Held", "-p", "2"]));
    write_claim(&env, "sci", &held, "agent-z", true);
    let err = as_agent(&env, &sci, "agent-a")
        .args(["shelve", &held, "--defer", "30d", "later"])
        .output()
        .unwrap();
    let err: serde_json::Value = serde_json::from_slice(&err.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "claimed");

    let parked = id_of(env.json(&sci, &["add", "Parked", "-p", "2", "--complexity", "low"]));
    as_agent(&env, &sci, "agent-a")
        .args(["start", &parked])
        .assert()
        .success();
    as_agent(&env, &sci, "agent-a")
        .args([
            "park",
            &parked,
            "stuck",
            "--reason",
            "capability",
            "--complexity",
            "high",
        ])
        .assert()
        .success();
    assert!(!env.json(&sci, &["show", &parked])["escalation"].is_null());

    let v: serde_json::Value = {
        let out = as_agent(&env, &sci, "agent-a")
            .args(["shelve", &parked, "--defer", "30d", "after the rack lands"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let warnings = v["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .unwrap()
            .starts_with(&format!("cleared the escalation of {parked} to high"))),
        "{warnings:?}"
    );
    let shown = env.json(&sci, &["show", &parked]);
    assert!(shown["park"].is_null(), "shelving clears the park entry");
    assert!(shown["escalation"].is_null(), "and its escalation");
    assert!(shown["claim"].is_null(), "and releases the claim");
}

#[test]
fn shelve_refuses_a_goal_with_unshelved_open_descendants() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal", "-p", "2"]));
    let a = id_of(env.json(&sci, &["add", "A", "--parent", &goal]));
    let b = id_of(env.json(&sci, &["add", "B", "--parent", &goal]));
    let err = error_of(&env, &sci, &["shelve", &goal, "--defer", "30d", "someday"]);
    assert_eq!(err["error"]["kind"], "open_descendants");
    let detail = err["error"]["detail"].as_str().unwrap();
    assert!(detail.contains(&a) && detail.contains(&b), "{detail}");
    assert_eq!(env.json(&sci, &["show", &goal])["task"]["status"], "todo");

    env.json(&sci, &["shelve", &a, "--defer", "30d", "someday"]);
    env.json(&sci, &["done", &b, "landed"]);
    env.json(&sci, &["shelve", &goal, "--defer", "30d", "someday"]);
    assert_eq!(
        env.json(&sci, &["show", &goal])["task"]["status"],
        "shelved"
    );
}

#[test]
fn start_and_park_refuse_a_shelved_task_and_name_unshelve() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    env.json(&sci, &["shelve", &id, "--defer", "30d", "later"]);
    for args in [
        vec!["start", id.as_str()],
        vec!["park", id.as_str(), "next"],
    ] {
        let err = error_of(&env, &sci, &args);
        assert_eq!(err["error"]["kind"], "invalid_transition", "{args:?}");
        assert!(
            err["error"]["detail"]
                .as_str()
                .unwrap()
                .contains("tasks unshelve"),
            "{args:?}: {err}"
        );
    }
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "shelved");
    assert!(env.json(&sci, &["show", &id])["park"].is_null());
}

#[test]
fn edit_refuses_a_transition_into_shelved_and_allows_edits_of_a_shelved_record() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));

    // shelved is outside the set `edit --status` accepts; `shelve` is the way in
    let err = env.usage(&sci, &["edit", &id, "--status", "shelved"]);
    assert!(err.contains("--status") && err.contains("shelved"), "{err}");
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "todo");

    let into = editor_script(&sci, "sed -i 's/^status: todo$/status: shelved/' \"$1\"");
    let out = env
        .cmd(&sci)
        .env("EDITOR", &into)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "validation");
    assert_eq!(env.json(&sci, &["show", &id])["task"]["status"], "todo");

    env.json(&sci, &["shelve", &id, "--defer", "30d", "later"]);
    let retitle = editor_script(&sci, "sed -i 's/^title: T$/title: Renamed/' \"$1\"");
    let out = env
        .cmd(&sci)
        .env("EDITOR", &retitle)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let shown = env.json(&sci, &["show", &id]);
    assert_eq!(shown["task"]["title"], "Renamed");
    assert_eq!(
        shown["task"]["status"], "shelved",
        "an edit keeps the shelf"
    );

    env.json(&sci, &["edit", &id, "--status", "todo"]);
    assert_eq!(
        env.json(&sci, &["show", &id])["task"]["status"],
        "todo",
        "explicit reopen"
    );
}

#[test]
fn shelf_checkpoint_is_atomic_and_replaces() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A"]));
    let b = id_of(env.json(&dir, &["add", "B"]));
    let id = id_of(env.json(&dir, &["add", "Wait", "--depends", &a]));
    let path = dir.join(format!("tasks/{id}.md"));
    let before = std::fs::read(&path).unwrap();
    env.usage(&dir, &["shelve", &id, "later"]);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    for bad in ["0d", "2000-01-01", "soon"] {
        assert_eq!(
            env.fail(&dir, &["shelve", &id, "later", "--defer", bad]),
            "validation"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    for target in [&id, "sci-ffffff"] {
        let out = env
            .cmd(&dir)
            .args([
                "shelve",
                &id,
                "later",
                "--defer",
                "30d",
                "--wake-on",
                target,
            ])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    env.json(
        &dir,
        &[
            "shelve",
            &id,
            "A or B",
            "--defer",
            "30d",
            "--wake-on",
            &a,
            "--wake-on",
            &a,
            "--wake-on",
            &b,
        ],
    );
    let first = env.json(&dir, &["show", &id])["task"].clone();
    assert_eq!(first["status"], "shelved");
    assert_eq!(first["wake_on"], serde_json::json!([a, b]));
    assert!(first["defer"].is_string());
    assert_eq!(first["depends"], serde_json::json!([a]));
    env.json(
        &dir,
        &["shelve", &id, "B", "--defer", "14d", "--wake-on", &b],
    );
    let renewed = env.json(&dir, &["show", &id])["task"].clone();
    assert_eq!(renewed["wake_on"], serde_json::json!([b]));
    assert_ne!(renewed["defer"], first["defer"]);
    env.json(&dir, &["shelve", &id, "manual", "--defer", "7d"]);
    assert!(
        env.json(&dir, &["show", &id])["task"]
            .get("wake_on")
            .is_none()
    );
    env.json(&dir, &["done", &b, "new evidence"]);
    let closed = env.json(
        &dir,
        &[
            "shelve",
            &id,
            "closed evidence",
            "--defer",
            "7d",
            "--wake-on",
            &b,
        ],
    );
    assert!(
        closed["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains(&b))
    );
    env.json(&dir, &["unshelve", &id]);
    let out = env.json(&dir, &["show", &id]);
    assert_eq!(out["task"]["status"], "idea");
    assert!(out["task"].get("wake_on").is_none());
    assert!(out["task"].get("defer").is_none());
    assert_eq!(out["task"]["depends"], serde_json::json!([a]));
}

#[test]
fn shelf_parse_status_rules_are_writer_checks() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let both = id_of(env.json(&dir, &["add", "Both", "--every", "30d"]));
    let wrong_status = id_of(env.json(&dir, &["add", "Wrong status"]));
    let target = id_of(env.json(&dir, &["add", "Target"]));
    for (id, line) in [
        (&both, "defer: 2099-01-02\n".to_string()),
        (&wrong_status, format!("wake_on: [{target}]\n")),
    ] {
        let path = dir.join(format!("tasks/{id}.md"));
        let raw = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            raw.replacen("priority: 2\n", &format!("priority: 2\n{line}"), 1),
        )
        .unwrap();
    }
    assert!(env.json(&dir, &["show", &both])["task"]["defer"].is_string());
    assert_eq!(
        env.json(&dir, &["show", &wrong_status])["task"]["wake_on"],
        serde_json::json!([target])
    );
    let (rc, findings) = check_findings(&env, &dir);
    assert_eq!(rc, 1);
    let kinds: Vec<_> = findings["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.contains(&"defer_periodic"), "{findings}");
    assert!(kinds.contains(&"wake_status"), "{findings}");
    assert!(!kinds.contains(&"parse"), "{findings}");
    for id in [&both, &wrong_status] {
        let path = dir.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&path).unwrap();
        assert_eq!(
            env.fail(&dir, &["note", id, "refused invalid state"]),
            "validation"
        );
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    let path = dir.join(format!("tasks/{wrong_status}.md"));
    let raw = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, raw.replace(&target, "malformed")).unwrap();
    assert_eq!(env.fail(&dir, &["show", &wrong_status]), "parse");
}

#[test]
fn shelf_goal_lane_and_parent_checkpoints() {
    for lane in [false, true] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let goal = if lane {
            id_of(env.json(&dir, &["add", "Lane", "--lane"]))
        } else {
            id_of(env.json(&dir, &["add", "Goal"]))
        };
        let kid = id_of(env.json(&dir, &["add", "Kid", "--parent", &goal]));
        env.json(&dir, &["shelve", &kid, "later", "--defer", "30d"]);
        env.json(&dir, &["shelve", &goal, "later", "--defer", "30d"]);
        env.check(&dir);
        let added = id_of(env.json(&dir, &["add", "New kid", "--parent", &goal]));
        let moved = id_of(env.json(&dir, &["add", "Reparented"]));
        env.json(&dir, &["edit", &moved, "--parent", &goal]);
        assert_eq!(
            env.fail(&dir, &["shelve", &goal, "renew", "--defer", "14d"]),
            "open_descendants"
        );
        env.json(&dir, &["shelve", &added, "later", "--defer", "30d"]);
        env.json(&dir, &["shelve", &moved, "later", "--defer", "30d"]);
        env.json(&dir, &["shelve", &goal, "renew", "--defer", "14d"]);
        env.check(&dir);
        env.json(&dir, &["unshelve", &goal]);
        assert_eq!(
            env.fail(&dir, &["edit", &goal, "--defer", "30d"]),
            "validation"
        );
        assert_eq!(
            env.fail(&dir, &["edit", &goal, "--every", "30d"]),
            "validation"
        );
        let parent = id_of(env.json(&dir, &["add", "Deferred leaf", "--defer", "30d"]));
        assert_eq!(
            env.fail(&dir, &["add", "Refused kid", "--parent", &parent]),
            "validation"
        );
    }
}

#[test]
fn shelf_recurrence_editor_exit() {
    for remove_date in [false, true] {
        let mut env = TestEnv::new();
        let dir = env.init("sci");
        let target = id_of(env.json(&dir, &["add", "Target"]));
        let id = id_of(env.json(&dir, &["add", "Recurring", "--every", "30d"]));
        env.json(&dir, &["done", &id, "first occurrence"]);
        let anchor = env.json(&dir, &["show", &id])["task"]["last_done"].clone();
        env.json(&dir, &["start", &id]);
        env.json(
            &dir,
            &[
                "shelve",
                &id,
                "review later",
                "--defer",
                "30d",
                "--wake-on",
                &target,
            ],
        );
        env.check(&dir);
        assert_eq!(env.json(&dir, &["show", &id])["task"]["last_done"], anchor);
        assert_eq!(
            env.fail(&dir, &["add", "No recurring parent", "--parent", &id]),
            "validation"
        );
        let path = dir.join(format!("tasks/{id}.md"));
        let before = std::fs::read(&path).unwrap();
        let bad = editor_script(
            &dir,
            "sed -i 's/^status: shelved$/status: todo/;s/^defer: .*/defer: 2099-01-02/' \"$1\"",
        );
        let out = env
            .cmd(&dir)
            .env("EDITOR", &bad)
            .args(["edit", &id, "--editor"])
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let script = if remove_date {
            "sed -i 's/^status: shelved$/status: todo/;/^defer:/d' \"$1\""
        } else {
            "sed -i 's/^status: shelved$/status: todo/' \"$1\""
        };
        let editor = editor_script(&dir, script);
        let out = env
            .cmd(&dir)
            .env("EDITOR", &editor)
            .args(["edit", &id, "--editor"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let task = env.json(&dir, &["show", &id])["task"].clone();
        assert_eq!(task["status"], "todo");
        assert_eq!(task["every"], "30d");
        assert_eq!(task["last_done"], anchor);
        assert!(task.get("defer").is_none());
        assert!(task.get("wake_on").is_none());
    }
}

#[test]
fn shelf_checkpoint_cannot_be_erased() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Dated"]));
    env.json(&dir, &["shelve", &id, "later", "--defer", "30d"]);
    let path = dir.join(format!("tasks/{id}.md"));
    let before = std::fs::read(&path).unwrap();
    assert_eq!(env.fail(&dir, &["edit", &id, "--no-defer"]), "validation");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    let editor = editor_script(&dir, "sed -i '/^defer:/d' \"$1\"");
    let out = env
        .cmd(&dir)
        .env("EDITOR", &editor)
        .args(["edit", &id, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(std::fs::read(&path).unwrap(), before);
    env.json(&dir, &["edit", &id, "--defer", "14d"]);
    assert_ne!(std::fs::read(&path).unwrap(), before);
    let legacy = id_of(env.json(&dir, &["add", "Legacy"]));
    let legacy_path = dir.join(format!("tasks/{legacy}.md"));
    let raw = std::fs::read_to_string(&legacy_path).unwrap();
    std::fs::write(&legacy_path, raw.replace("status: todo", "status: shelved")).unwrap();
    env.json(&dir, &["edit", &legacy, "--title", "Legacy edited"]);
    assert_eq!(
        env.json(&dir, &["show", &legacy])["task"]["title"],
        "Legacy edited"
    );
    env.json(&dir, &["unshelve", &id]);
    env.json(&dir, &["edit", &id, "--defer", "30d"]);
    env.json(&dir, &["edit", &id, "--no-defer"]);
}

#[test]
fn shelf_move_rename_and_claims() {
    let mut env = TestEnv::new();
    let old = env.init("old");
    let dst = env.init("dst");
    let target = id_of(env.json(&old, &["add", "Target"]));
    let id = id_of(env.json(&old, &["add", "Shelf", "--body", "Keep this user text"]));
    env.json(
        &old,
        &[
            "shelve",
            &id,
            "preserve the wake prose",
            "--defer",
            "30d",
            "--wake-on",
            &target,
        ],
    );
    let original = env.json(&old, &["show", &id])["task"].clone();
    let raw = std::fs::read_to_string(old.join(format!("tasks/{id}.md"))).unwrap();
    env.json(&old, &["rename", "old", "new"]);
    let renamed = id.replacen("old-", "new-", 1);
    let renamed_target = target.replacen("old-", "new-", 1);
    let renamed_raw = std::fs::read_to_string(old.join(format!("tasks/{renamed}.md"))).unwrap();
    assert_eq!(
        raw.split_once("\n---\n").unwrap().1,
        renamed_raw.split_once("\n---\n").unwrap().1
    );
    assert_eq!(
        env.json(&old, &["show", &renamed])["task"]["wake_on"],
        serde_json::json!([renamed_target])
    );
    write_claim(&env, "new", &renamed, "other-session", true);
    let before = std::fs::read(old.join(format!("tasks/{renamed}.md"))).unwrap();
    assert_eq!(
        env.fail(&old, &["shelve", &renamed, "refused", "--defer", "14d"]),
        "claimed"
    );
    assert_eq!(
        std::fs::read(old.join(format!("tasks/{renamed}.md"))).unwrap(),
        before
    );
    std::fs::remove_file(env.claim_store("new")).unwrap();
    let moved = env.json(&old, &["move", &renamed, "--to", "dst"]);
    let new_id = moved["id"].as_str().unwrap();
    let task = env.json(&dst, &["show", new_id])["task"].clone();
    assert_eq!(task["status"], "shelved");
    assert_eq!(task["wake_on"], serde_json::json!([renamed_target]));
    assert_eq!(task["defer"], original["defer"]);
    assert_eq!(task["body"], original["body"]);
    let tombstone = std::fs::read_to_string(old.join(format!("tasks/{renamed}.md"))).unwrap();
    assert!(!tombstone.contains("wake_on:"));
    assert!(!tombstone.contains("defer:"));
}

#[test]
fn shelf_failed_record_write_preserves_metadata_and_claims() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Shelf"]));
    env.json(&dir, &["shelve", &id, "later", "--defer", "30d"]);
    let path = dir.join(format!("tasks/{id}.md"));
    let before = std::fs::read(&path).unwrap();
    let claims = std::fs::read(env.claim_store("sci")).ok();
    let tasks = dir.join("tasks");
    let permissions = std::fs::metadata(&tasks).unwrap().permissions();
    std::fs::set_permissions(&tasks, std::fs::Permissions::from_mode(0o500)).unwrap();
    let out = env
        .cmd(&dir)
        .args(["shelve", &id, "renew", "--defer", "14d"])
        .output();
    std::fs::set_permissions(&tasks, permissions).unwrap();
    let out = out.unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "io");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert_eq!(std::fs::read(env.claim_store("sci")).ok(), claims);
}

#[test]
fn shelf_wake_independent_of_execution_dependency() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "Pilot A"]));
    let b = id_of(env.json(&dir, &["add", "Execution B"]));
    let id = id_of(env.json(&dir, &["add", "Shelf incident", "--depends", &b]));
    env.json(
        &dir,
        &[
            "shelve",
            &id,
            "pilot lands",
            "--defer",
            "30d",
            "--wake-on",
            &a,
        ],
    );
    let before = std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap();
    let rows = env.json(&dir, &["list", "--needs-review"]);
    assert!(
        rows["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != id)
    );
    env.json(&dir, &["done", &a]);
    write_park(
        &env,
        "sci",
        &id,
        "agent-a",
        "agent",
        &dir.display().to_string(),
    );
    for args in [
        vec!["list"],
        vec!["list", "--needs-review"],
        vec!["search", "Shelf incident"],
        vec!["list", "--parked"],
    ] {
        let v = env.json(&dir, &args);
        let row = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .unwrap();
        assert_eq!(row["status"], "shelved");
        assert_eq!(row["review_reason"], "woken");
        assert_eq!(row["needs_review"], true);
        assert_eq!(row["wake_on"], serde_json::json!([a]));
        assert!(env.pretty(&dir, &args).contains(&id));
    }
    let shown = env.json(&dir, &["show", &id]);
    assert_eq!(shown["review_reason"], "woken");
    assert_eq!(shown["needs_review"], true);
    let pretty = env.pretty(&dir, &["show", &id]);
    assert!(
        pretty.contains("wake on") && pretty.contains(&a),
        "{pretty}"
    );
    assert!(
        env.json(&dir, &["list", "--status", "todo"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != id)
    );
    assert!(
        env.json(&dir, &["ready"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != id)
    );
    assert_ne!(env.json(&dir, &["next"])["next"]["id"], id);
    assert!(
        env.json(&dir, &["sample", "--older-than", "0d"])["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["id"] != id)
    );
    let prime = env.json(&dir, &["prime"]);
    for field in ["ready", "roadmap"] {
        assert!(
            prime[field]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["id"] != id)
        );
    }
    assert_eq!(prime["parked"][0]["review_reason"], "woken");
    assert_eq!(
        std::fs::read(dir.join(format!("tasks/{id}.md"))).unwrap(),
        before,
        "reads never unshelve or write a wake note"
    );
    env.json(&dir, &["unshelve", &id]);
    let task = &env.json(&dir, &["show", &id])["task"];
    assert_eq!(task["status"], "idea");
    assert_eq!(task["reviewed"], false);
    assert_eq!(task["depends"], serde_json::json!([b]));
    assert!(task.get("wake_on").is_none());
    assert!(task["defer"].is_null());
}

#[test]
fn shelf_prime_deferred_summary_excludes_review_checkpoints() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let ordinary = id_of(env.json(&dir, &["add", "Ordinary later", "--defer", "2099-02-01"]));
    let due = id_of(env.json(&dir, &["add", "Ordinary due", "--defer", "30d"]));
    let shelf = id_of(env.json(&dir, &["add", "Shelf earlier"]));
    let shelf_due = id_of(env.json(&dir, &["add", "Shelf due"]));
    for id in [&shelf, &shelf_due] {
        env.json(&dir, &["shelve", id, "review", "--defer", "2099-01-01"]);
    }
    for id in [&due, &shelf_due] {
        let path = dir.join(format!("tasks/{id}.md"));
        let raw = std::fs::read_to_string(&path).unwrap();
        let replaced = raw
            .lines()
            .map(|line| {
                if line.starts_with("defer:") {
                    "defer: 2000-01-01"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(path, replaced).unwrap();
    }
    let prime = env.json(&dir, &["prime"]);
    assert_eq!(prime["deferred"]["waiting"], 1);
    assert_eq!(prime["deferred"]["due"], 1);
    assert_eq!(prime["deferred"]["next"], "2099-02-01");
    let now = time::OffsetDateTime::now_utc();
    let next = time::Date::from_calendar_date(2099, time::Month::February, 1).unwrap();
    assert_eq!(
        prime["deferred"]["in_days"],
        (next - now.date()).whole_days()
    );
    let pretty = env.pretty(&dir, &["prime"]);
    assert!(pretty.contains("2099-02-01"), "{pretty}");
    assert!(!pretty.contains("2099-01-01"), "{pretty}");
    let listed = env.json(&dir, &["list", "--deferred"]);
    let ids: std::collections::BTreeSet<_> = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [&ordinary, &due, &shelf, &shelf_due]
            .into_iter()
            .map(String::as_str)
            .collect()
    );
    let lane = id_of(env.json(&dir, &["add", "Lane", "--lane"]));
    env.json(&dir, &["edit", &shelf, "--parent", &lane]);
    let lanes = env.json(&dir, &["lanes"]);
    let row = lanes["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["lane"]["id"] == lane)
        .unwrap();
    assert!(
        row["causes"].get("deferred").is_none(),
        "shelf checkpoint is not a lane deferral: {row}"
    );
}

#[test]
fn shelf_blocker_defer_excludes_review_checkpoints() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let shelf = id_of(env.json(&dir, &["add", "Shelf prerequisite"]));
    let ordinary = id_of(env.json(
        &dir,
        &["add", "Deferred prerequisite", "--defer", "2099-02-01"],
    ));
    env.json(&dir, &["shelve", &shelf, "review", "--defer", "2099-01-01"]);
    env.json(
        &dir,
        &[
            "add",
            "Dependent",
            "--depends",
            &shelf,
            "--depends",
            &ordinary,
        ],
    );
    let v = env.json(&dir, &["blockers"]);
    let rows = v["blockers"].as_array().unwrap();
    let row = rows.iter().find(|r| r["id"] == shelf).unwrap();
    assert_eq!(row["status"], "shelved");
    assert!(row["rank"].is_number());
    assert_eq!(row["direct_work_count"], 1);
    assert!(row.get("defer").is_none(), "{row}");
    assert_eq!(
        rows.iter().find(|r| r["id"] == ordinary).unwrap()["defer"],
        "2099-02-01"
    );
}

#[test]
fn shelf_missing_moved_and_reopened_wake_targets() {
    use std::os::unix::fs::PermissionsExt;
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dst = env.init("dst");
    let a = id_of(env.json(&dir, &["add", "A", "--every", "30d"]));
    let id = id_of(env.json(&dir, &["add", "Shelf"]));
    env.json(
        &dir,
        &["shelve", &id, "A closes", "--defer", "30d", "--wake-on", &a],
    );
    let moved = env.json(&dir, &["move", &a, "--to", "dst"])["id"]
        .as_str()
        .unwrap()
        .to_owned();
    env.json(&dst, &["done", &moved]);
    assert_eq!(env.json(&dir, &["show", &id])["review_reason"], "woken");
    env.json(&dst, &["start", &moved]);
    assert_eq!(env.json(&dir, &["show", &id])["needs_review"], false);
    // A close/reopen entirely between scans leaves no latched event.
    env.json(&dst, &["done", &moved]);
    env.json(&dst, &["start", &moved]);
    assert_eq!(env.json(&dir, &["show", &id])["needs_review"], false);
    env.json(&dst, &["park", &moved, "resume"]);
    env.json(&dst, &["rename", "dst", "renamed"]);
    let renamed = moved.replace("dst-", "renamed-");
    env.json(&dst, &["drop", &renamed]);
    assert_eq!(env.json(&dir, &["show", &id])["review_reason"], "woken");
    let target = dst.join(format!("tasks/{renamed}.md"));
    std::fs::remove_file(&target).unwrap();
    let v = env.json(&dir, &["list", "--needs-review"]);
    assert_eq!(v["tasks"][0]["review_reason"], "stranded");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("wake target")),
        "{v}"
    );
    // Hard read errors propagate, rather than being classified as stranded.
    std::fs::write(&target, "broken frontmatter").unwrap();
    assert_eq!(env.fail(&dir, &["show", &id]), "parse");
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o000)).unwrap();
    let out = env.cmd(&dir).args(["list"]).output().unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert!(!out.status.success());
}

#[test]
fn shelf_review_uses_each_checkouts_captured_scan() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let a = id_of(env.json(&dir, &["add", "A"]));
    let id = id_of(env.json(&dir, &["add", "S"]));
    env.json(
        &dir,
        &["shelve", &id, "A closes", "--defer", "30d", "--wake-on", &a],
    );
    let scratch = tempfile::tempdir().unwrap();
    let tree = scratch.path().join("tree");
    isolated_worktree(&env, &dir, &tree);
    env.json(&dir, &["done", &a]);
    assert_eq!(env.json(&dir, &["show", &id])["review_reason"], "woken");
    assert_eq!(env.json(&tree, &["show", &id])["needs_review"], false);
    write_park(
        &env,
        "sci",
        &id,
        "agent-a",
        "agent",
        &tree.display().to_string(),
    );
    std::fs::remove_file(dir.join(format!("tasks/{id}.md"))).unwrap();
    assert_eq!(
        env.json(&dir, &["list", "--parked"])["tasks"][0]["needs_review"],
        false
    );
}

#[test]
fn shelf_explicit_status_consumer_controls() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dst = env.init("dst");
    let mut all = Vec::new();
    let mut tagged = Vec::new();
    for halt in [false, true] {
        for status in [
            "idea", "todo", "doing", "blocked", "shelved", "done", "dropped",
        ] {
            let id = id_of(env.json(&dir, &["add", status]));
            match status {
                "idea" => {
                    env.json(&dir, &["edit", &id, "--status", "idea"]);
                }
                "doing" => {
                    env.json(&dir, &["start", &id]);
                    env.json(&dir, &["park", &id, "resume"]);
                }
                "blocked" => {
                    env.json(&dir, &["block", &id, "wait"]);
                }
                "shelved" => {
                    env.json(&dir, &["shelve", &id, "review", "--defer", "30d"]);
                }
                "done" => {
                    env.json(&dir, &["done", &id]);
                }
                "dropped" => {
                    env.json(&dir, &["drop", &id]);
                }
                _ => {}
            }
            if halt {
                tagged.push(id.clone());
            }
            all.push((id, status));
        }
    }
    let moved = id_of(env.json(&dir, &["add", "Moved control"]));
    env.json(&dir, &["move", &moved, "--to", "dst"]);
    for id in tagged {
        env.json(&dir, &["edit", &id, "--tag", "halt"]);
    }
    let ids = |v: serde_json::Value| -> std::collections::BTreeSet<String> {
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    };
    let ops = ids(env.json(
        &dir,
        &[
            "list",
            "--project",
            "sci",
            "--tag",
            "halt",
            "--status",
            "idea",
            "--status",
            "todo",
            "--status",
            "doing",
            "--status",
            "blocked",
            "--status",
            "shelved",
            "--json",
        ],
    ));
    let expected = all
        .iter()
        .skip(7)
        .filter(|(_, status)| !["done", "dropped"].contains(status))
        .map(|(id, _)| id.clone())
        .collect();
    assert_eq!(ops, expected);
    let obs = ids(env.json(
        &dir,
        &[
            "list",
            "--all-projects",
            "--status",
            "idea",
            "--status",
            "todo",
            "--status",
            "doing",
            "--status",
            "blocked",
            "--status",
            "shelved",
            "--status",
            "done",
            "--status",
            "dropped",
        ],
    ));
    let moved_target = env.json(&dst, &["list"])["tasks"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut expected: std::collections::BTreeSet<_> =
        all.iter().map(|(id, _)| id.clone()).collect();
    expected.insert(moved_target);
    assert_eq!(obs, expected);
    assert!(!obs.contains(&moved));
    let open = ids(env.json(&dir, &["list"]));
    assert_eq!(
        open,
        all.iter()
            .filter(|(_, status)| !["done", "dropped"].contains(status))
            .map(|(id, _)| id.clone())
            .collect()
    );
}

fn shelf_missing_target_checkout_is_authoritative(claimed: bool) {
    let mut observed = Vec::new();
    for closed in [false, true] {
        let mut env = TestEnv::new();
        let main = env.init("sci");
        let target = id_of(env.json(&main, &["add", "Main target"]));
        let id = id_of(env.json(&main, &["add", "Alternate shelf"]));
        env.json(
            &main,
            &[
                "shelve",
                &id,
                "target closes",
                "--defer",
                "30d",
                "--wake-on",
                &target,
            ],
        );
        let scratch = tempfile::tempdir().unwrap();
        let tree = scratch.path().join("tree");
        isolated_worktree(&env, &main, &tree);
        std::fs::remove_file(tree.join(format!("tasks/{target}.md"))).unwrap();
        std::fs::remove_file(main.join(format!("tasks/{id}.md"))).unwrap();
        if closed {
            env.json(&main, &["done", &target]);
        }
        if claimed {
            write_claim(&env, "sci", &id, "foreign", true);
            let store = env.claim_store("sci");
            let raw = std::fs::read_to_string(&store).unwrap();
            std::fs::write(&store, raw.replace("/elsewhere", tree.to_str().unwrap())).unwrap();
        } else {
            write_park(&env, "sci", &id, "agent-a", "agent", tree.to_str().unwrap());
        }
        let shown = env.json(&main, &["show", &id]);
        assert_eq!(shown["review_reason"], "stranded");
        assert!(
            shown["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w.as_str().unwrap().contains("wake target"))
        );
        let mut views = Vec::new();
        if !claimed {
            for args in [
                ["list", "--parked"].as_slice(),
                ["list", "--parked", "--needs-review"].as_slice(),
            ] {
                let v = env.json(&main, args);
                views.push((v["tasks"].clone(), v["warnings"].clone()));
            }
        }
        let prime = env.json(&main, &["prime"]);
        views.push((
            prime[if claimed { "doing" } else { "parked" }].clone(),
            prime["warnings"].clone(),
        ));
        for (rows, warnings) in views {
            let row = rows.as_array().unwrap().iter().find(|row| row["id"] == id);
            observed.push((
                row.map(|r| r["review_reason"].clone()),
                warnings
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|w| w.as_str().unwrap().contains("wake target")),
            ));
        }
    }
    assert_eq!(
        observed,
        vec![(Some(serde_json::json!("stranded")), true); if claimed { 2 } else { 6 }]
    );
}

#[test]
fn shelf_missing_target_in_parked_checkout_never_borrows_main() {
    shelf_missing_target_checkout_is_authoritative(false);
}

#[test]
fn shelf_missing_target_in_claimed_checkout_never_borrows_main() {
    shelf_missing_target_checkout_is_authoritative(true);
}
