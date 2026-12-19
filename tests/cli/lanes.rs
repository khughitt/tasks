//! End-to-end CLI tests for lanes, pausing, `--under`, and the `lanes` view.

use crate::cli_env::{declare_needs, hold_vocab, json_as};
use crate::common::{TestEnv, as_agent, editor_script, error_of, id_of, warnings_of};

#[test]
fn a_childless_lane_is_never_ready_never_parked_and_never_deferred_or_recurring() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let kind = |env: &TestEnv, args: &[&str]| {
        error_of(env, &sci, args)["error"]["kind"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "0"]));
    let other = id_of(env.json(&sci, &["add", "Other", "-p", "3"]));
    let ready: Vec<String> = env.json(&sci, &["ready"])["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        ready,
        std::slice::from_ref(&other),
        "a lane is a goal even with no children"
    );

    as_agent(&env, &sci, "agent-a")
        .args(["park", &lane, "split it"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["next"])["next"]["task"]["id"],
        other,
        "a lane is never a parked candidate"
    );

    assert_eq!(
        kind(&env, &["edit", &lane, "--defer", "2099-01-01"]),
        "validation"
    );
    assert_eq!(kind(&env, &["edit", &lane, "--every", "7d"]), "validation");
    assert_eq!(
        kind(&env, &["add", "Sweep lane", "--lane", "--every", "7d"]),
        "validation"
    );
    assert_eq!(
        kind(
            &env,
            &["add", "Later lane", "--lane", "--defer", "2099-01-01"]
        ),
        "validation"
    );
    let plain = id_of(env.json(&sci, &["add", "Plain"]));
    env.json(&sci, &["edit", &plain, "--every", "7d"]);
    assert_eq!(
        kind(&env, &["edit", &plain, "--lane"]),
        "validation",
        "a recurrence cannot become a lane"
    );

    let check = env.check(&sci);
    assert!(
        check["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "childless_lane" && f["id"] == lane),
        "{check}"
    );
    assert!(check["errors"].as_array().unwrap().is_empty(), "{check}");
    env.json(&sci, &["add", "Step", "--parent", &lane]);
    assert!(
        !env.check(&sci)["warnings"]
            .to_string()
            .contains("childless_lane"),
        "a lane with a step is not childless"
    );

    // A cadence written onto a lane by hand is a periodic goal.
    let path = sci.join(format!("tasks/{lane}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []\n", "every: 7d\ndepends: []\n"),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        check["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "periodic_goal" && f["id"] == lane),
        "{check}"
    );
}

#[test]
fn lane_field_round_trips_through_add_edit_and_every_row() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "--parallel"]));
    let raw = env.read(&sci, &format!("tasks/{lane}.md"));
    assert!(raw.contains("\nparallel: true\nlane: true\n"), "{raw}");
    assert_eq!(env.json(&sci, &["show", &lane])["task"]["lane"], true);

    let plain = id_of(env.json(&sci, &["add", "Plain"]));
    assert_eq!(
        env.json(&sci, &["show", &plain])["task"]["lane"],
        false,
        "always present, like parallel"
    );
    let list = env.json(&sci, &["list"]);
    let row = |id: &str| {
        list["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(row(&lane)["lane"], true);
    assert_eq!(row(&plain)["lane"], false);

    env.json(&sci, &["edit", &plain, "--lane"]);
    assert_eq!(env.json(&sci, &["show", &plain])["task"]["lane"], true);
    env.json(&sci, &["edit", &plain, "--no-lane"]);
    assert!(
        !env.read(&sci, &format!("tasks/{plain}.md"))
            .contains("lane"),
        "false is never written"
    );
    env.usage(&sci, &["edit", &plain, "--lane", "--no-lane"]);

    as_agent(&env, &sci, "agent-a")
        .args(["park", &lane, "split it"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["list", "--parked"])["tasks"][0]["lane"],
        true
    );

    let text = env.pretty(&sci, &["list"]);
    let line = text.lines().find(|line| line.contains(&lane)).unwrap();
    assert!(line.contains("≡ "), "lane rows carry the mark: {text}");
}

#[test]
fn in_lane_names_the_nearest_lane_on_ready_next_show_and_parked_rows() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "1"]));
    let sub = id_of(env.json(&sci, &["add", "Sub-goal", "--parent", &lane]));
    let step = id_of(env.json(&sci, &["add", "Step", "--parent", &sub, "-p", "0"]));
    let loose = id_of(env.json(&sci, &["add", "Loose", "-p", "1"]));
    let row = |value: &serde_json::Value, id: &str| {
        value["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
            .clone()
    };

    let ready = env.json(&sci, &["ready"]);
    assert_eq!(row(&ready, &step)["in_lane"], lane, "{ready}");
    assert!(
        row(&ready, &loose).get("in_lane").is_none(),
        "sparse: {ready}"
    );
    let list = env.json(&sci, &["list"]);
    assert_eq!(row(&list, &lane)["in_lane"], lane, "a lane names itself");
    assert_eq!(row(&list, &sub)["in_lane"], lane);

    let next = env.json(&sci, &["next"]);
    assert_eq!(next["next"]["task"]["id"], step);
    assert_eq!(next["next"]["in_lane"], lane, "{next}");
    assert_eq!(env.json(&sci, &["show", &sub])["in_lane"], lane);
    assert!(env.json(&sci, &["show", &loose]).get("in_lane").is_none());

    as_agent(&env, &sci, "agent-a")
        .args(["park", &step, "ask", "--waiting-on", "user"])
        .assert()
        .success();
    let parked = env.json(&sci, &["list", "--parked"]);
    assert_eq!(parked["tasks"][0]["in_lane"], lane, "{parked}");
    assert_eq!(env.json(&sci, &["prime"])["parked"][0]["in_lane"], lane);

    // Another project's lane, read across the registry, names its own lane.
    let fam_lane = id_of(env.json(&fam, &["add", "Fam lane", "--lane"]));
    let fam_step = id_of(env.json(&fam, &["add", "Fam step", "--parent", &fam_lane]));
    let wide = env.json(&sci, &["ready", "--all-projects"]);
    assert_eq!(row(&wide, &fam_step)["in_lane"], fam_lane, "{wide}");
}

#[test]
fn nested_lanes_are_refused_on_every_write_path_and_reported_by_check() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let outer = id_of(env.json(&sci, &["add", "Outer", "--lane"]));
    let child = id_of(env.json(&sci, &["add", "Child", "--parent", &outer]));

    // add --lane --parent, directly and further down
    assert_eq!(
        env.fail(&sci, &["add", "Inner", "--lane", "--parent", &outer]),
        "nested_lane"
    );
    assert_eq!(
        env.fail(&sci, &["add", "Deeper", "--lane", "--parent", &child]),
        "nested_lane"
    );
    // edit --lane with a lane above
    assert_eq!(env.fail(&sci, &["edit", &child, "--lane"]), "nested_lane");
    // edit --lane with a lane below
    let top = id_of(env.json(&sci, &["add", "Top"]));
    env.json(&sci, &["edit", &outer, "--parent", &top]);
    assert_eq!(env.fail(&sci, &["edit", &top, "--lane"]), "nested_lane");
    // re-parenting a subtree that contains a lane under a lane
    let other = id_of(env.json(&sci, &["add", "Other", "--lane"]));
    assert_eq!(
        env.fail(&sci, &["edit", &top, "--parent", &other]),
        "nested_lane"
    );
    assert_eq!(
        env.fail(&sci, &["edit", &outer, "--parent", &other]),
        "nested_lane"
    );
    // ordinary writes inside a lane still land
    env.json(&sci, &["note", &child, "still writable"]);
    env.json(&sci, &["edit", &child, "-p", "1"]);

    // an editor save
    let set = editor_script(
        &sci,
        "sed -i 's/^depends: \\[\\]$/lane: true\\ndepends: []/' \"$1\"",
    );
    let out = env
        .cmd(&sci)
        .env("EDITOR", &set)
        .args(["edit", &child, "--editor"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "nested_lane", "{err}");
    assert_eq!(
        env.json(&sci, &["show", &child])["task"]["lane"],
        false,
        "nothing written"
    );

    // check reports nesting written by hand
    let path = sci.join(format!("tasks/{child}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []\n", "lane: true\ndepends: []\n"),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        check["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "nested_lane" && f["id"] == child),
        "{check}"
    );
}

#[test]
fn writes_that_leave_existing_nesting_alone_are_not_refused() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let outer = id_of(env.json(&sci, &["add", "Outer", "--lane"]));
    let inner = id_of(env.json(&sci, &["add", "Inner", "--parent", &outer]));
    let path = sci.join(format!("tasks/{inner}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []\n", "lane: true\ndepends: []\n"),
    )
    .unwrap();
    let nested = |env: &TestEnv| {
        let out = env.cmd(&sci).args(["check"]).output().unwrap();
        if out.stdout.is_empty() {
            assert!(out.status.success());
            return false;
        }
        let check: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        check["errors"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "nested_lane" && f["id"] == inner)
    };

    env.json(&sci, &["note", &inner, "still writable"]);
    env.json(&sci, &["edit", &inner, "-p", "1"]);
    env.json(&sci, &["start", &inner]);
    assert!(nested(&env), "check still reports the nesting");
    env.json(&sci, &["done", &inner]);
    assert!(nested(&env), "check still reports the nesting");

    // a fresh edit that would create nesting is still refused
    let fresh = id_of(env.json(&sci, &["add", "Fresh", "--parent", &outer]));
    assert_eq!(env.fail(&sci, &["edit", &fresh, "--lane"]), "nested_lane");

    // removing the nesting works
    env.json(&sci, &["edit", &inner, "--no-lane"]);
    assert!(!nested(&env));
}

#[test]
fn lane_checks_terminate_on_a_parent_cycle() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let a = id_of(env.json(&sci, &["add", "A"]));
    let b = id_of(env.json(&sci, &["add", "B", "--parent", &a]));
    let path = sci.join(format!("tasks/{a}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace("depends: []\n", &format!("parent: {b}\ndepends: []\n")),
    )
    .unwrap();
    let out = env.cmd(&sci).args(["check"]).output().unwrap();
    assert!(out.status.code().is_some());
    let _ = env.cmd(&sci).args(["edit", &b, "--lane"]).output().unwrap();
}

#[test]
fn a_blocked_lane_pauses_its_subtree_in_the_pickers_until_unblocked() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "1"]));
    let step = id_of(env.json(&sci, &["add", "Capture", "--parent", &lane, "-p", "0"]));
    let resumed = id_of(env.json(&sci, &["add", "Resume", "--parent", &lane, "-p", "0"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &resumed, "rerun"])
        .assert()
        .success();
    // Neither of these would be offered with the lane unpaused, so neither is counted.
    let later = id_of(env.json(
        &sci,
        &[
            "add",
            "Later",
            "--parent",
            &lane,
            "-p",
            "0",
            "--defer",
            "2099-01-01",
        ],
    ));
    let asks = id_of(env.json(&sci, &["add", "Ask", "--parent", &lane, "-p", "0"]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &asks, "which host?", "--waiting-on", "user"])
        .assert()
        .success();
    let goal = id_of(env.json(&sci, &["add", "Plain goal", "-p", "2"]));
    let under_goal = id_of(env.json(&sci, &["add", "Under goal", "--parent", &goal, "-p", "2"]));
    let loose = id_of(env.json(&sci, &["add", "Loose", "-p", "3"]));
    env.json(&sci, &["block", &goal, "an ordinary blocked goal"]);
    env.json(&sci, &["block", &lane, "waiting on the idle host"]);
    let ids = |value: &serde_json::Value| -> Vec<String> {
        value["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    };

    let ready = env.json(&sci, &["ready"]);
    assert_eq!(
        ids(&ready),
        [under_goal.clone(), loose.clone()],
        "a blocked goal does not block its children; a paused lane does"
    );
    assert!(
        ready["warnings"]
            .to_string()
            .contains(&format!("2 task(s) hidden by paused lane {lane}")),
        "Capture and Resume only; Later is deferred and Ask waits on the user: {ready}"
    );
    let warnings = ready["warnings"].to_string();
    assert!(
        !warnings.contains("deferred task") && !warnings.contains(&later),
        "a deferred task in a paused lane is in neither count: {ready}"
    );
    assert!(!warnings.contains(&asks), "{ready}");
    let cut = env.json(&sci, &["ready", "--max-complexity", "low"]);
    assert!(
        !cut["warnings"].to_string().contains("paused lane"),
        "unrated steps the cutoff hides are not counted as paused: {cut}"
    );
    let next = env.json(&sci, &["next"]);
    assert_eq!(
        next["next"]["task"]["id"], under_goal,
        "the parked step is paused too"
    );
    assert!(
        next["warnings"]
            .to_string()
            .contains(&format!("2 task(s) hidden by paused lane {lane}")),
        "counted once across parked and ready: {next}"
    );
    let prime = env.json(&sci, &["prime"]);
    let primed: Vec<&str> = prime["ready"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert!(!primed.contains(&step.as_str()) && !primed.contains(&resumed.as_str()));

    // A person who names a task directly gets it.
    env.json(&sci, &["start", &step]);
    env.json(&sci, &["unblock", &lane]);
    let ready = env.json(&sci, &["ready"]);
    assert!(ids(&ready).contains(&resumed), "{ready}");
    assert!(
        !ready["warnings"].to_string().contains("paused lane"),
        "{ready}"
    );
}

#[test]
fn the_paused_count_is_taken_before_exclusive_holds() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    hold_vocab(&sci);
    let holding = id_of(env.json(&sci, &["add", "Capture", "-p", "2", "--need", "quiet"]));
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "1"]));
    let held = id_of(env.json(
        &sci,
        &[
            "add", "Rerun", "--parent", &lane, "-p", "0", "--need", "quiet",
        ],
    ));
    // Another session holds `quiet`, so `held` would be held back even if unpaused.
    as_agent(&env, &sci, "agent-a")
        .args(["start", &holding])
        .assert()
        .success();
    env.json(&sci, &["block", &lane, "waiting on the idle host"]);
    let ready = env.json(&sci, &["ready"]);
    assert!(
        ready["warnings"]
            .to_string()
            .contains(&format!("1 task(s) hidden by paused lane {lane}")),
        "{held} is counted: the paused count is taken before exclusive holds: {ready}"
    );
}

#[test]
fn marking_a_blocked_goal_as_a_lane_warns_that_it_pauses_the_subtree() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    env.json(&sci, &["add", "Kid", "--parent", &goal]);
    env.json(&sci, &["block", &goal, "stuck"]);
    let out = env.json(&sci, &["edit", &goal, "--lane"]);
    assert!(
        out["warnings"].to_string().contains(&format!(
            "{goal} is blocked, so marking it a lane pauses it"
        )),
        "{out}"
    );
    let open = id_of(env.json(&sci, &["add", "Open goal"]));
    let out = env.json(&sci, &["edit", &open, "--lane"]);
    assert_eq!(out["warnings"], serde_json::json!([]), "{out}");
}

#[test]
fn under_selects_descendants_at_any_depth_on_list_ready_and_next() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane", "-p", "2"]));
    let sub = id_of(env.json(&sci, &["add", "Sub", "--parent", &lane, "-p", "2"]));
    let deep = id_of(env.json(&sci, &["add", "Deep", "--parent", &sub, "-p", "3"]));
    let direct = id_of(env.json(&sci, &["add", "Direct", "--parent", &lane, "-p", "4"]));
    let urgent = id_of(env.json(&sci, &["add", "Urgent outside", "-p", "0"]));
    let ids = |value: &serde_json::Value| -> Vec<String> {
        value["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    };

    let mut listed = ids(&env.json(&sci, &["list", "--under", &lane]));
    listed.sort();
    let mut expected = vec![sub.clone(), deep.clone(), direct.clone()];
    expected.sort();
    assert_eq!(listed, expected, "any depth, never the root itself");
    assert_eq!(
        ids(&env.json(&sci, &["list", "--parent", &lane])).len(),
        2,
        "--parent keeps its direct-child meaning"
    );
    assert_eq!(
        ids(&env.json(&sci, &["ready", "--under", &lane])),
        [deep.clone(), direct.clone()]
    );
    assert_eq!(
        ids(&env.json(&sci, &["ready", "--under", &lane, "-p", "4"])),
        std::slice::from_ref(&direct),
        "--under narrows with the other filters"
    );

    assert_eq!(
        env.json(&sci, &["next"])["next"]["task"]["id"],
        urgent,
        "without --under, priority still wins"
    );
    assert_eq!(
        env.json(&sci, &["next", "--under", &lane])["next"]["task"]["id"],
        deep
    );
    as_agent(&env, &sci, "agent-a")
        .args(["park", &urgent, "resume it"])
        .assert()
        .success();
    assert_eq!(
        env.json(&sci, &["next", "--under", &lane])["next"]["task"]["id"],
        deep,
        "a parked candidate outside the subtree is not taken"
    );

    as_agent(&env, &sci, "agent-a")
        .args(["park", &deep, "ask", "--waiting-on", "user"])
        .assert()
        .success();
    assert_eq!(
        ids(&env.json(&sci, &["list", "--parked", "--under", &lane])),
        std::slice::from_ref(&deep)
    );

    assert_eq!(
        env.fail(&sci, &["next", "--under", "sci-ffffff"]),
        "task_not_found"
    );
    assert_eq!(
        env.fail(&sci, &["list", "--under", "sci-ffffff"]),
        "task_not_found"
    );
    assert_eq!(
        env.fail(&sci, &["ready", "--under", "sci-ffffff"]),
        "task_not_found"
    );
}

#[test]
fn lanes_view_reports_every_state_and_picks_as_next_does() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let ready_lane = id_of(env.json(
        &sci,
        &[
            "add",
            "Ready lane",
            "--lane",
            "-p",
            "0",
            "-b",
            "# Ready lane\n\nShip the captures.\nFirst milestone: one clean run.\n\nDetail.",
        ],
    ));
    env.json(
        &sci,
        &["add", "Urgent step", "--parent", &ready_lane, "-p", "0"],
    );
    let resumed = id_of(env.json(
        &sci,
        &["add", "Resumed step", "--parent", &ready_lane, "-p", "3"],
    ));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &resumed, "pick it up"])
        .assert()
        .success();
    let held_lane = id_of(env.json(&sci, &["add", "Held lane", "--lane", "-p", "1"]));
    let waits = id_of(env.json(
        &sci,
        &[
            "add",
            "Needs quiet",
            "--parent",
            &held_lane,
            "--need",
            "quiet",
        ],
    ));
    let capture = id_of(env.json(&sci, &["add", "Capture", "--need", "quiet", "-p", "4"]));
    as_agent(&env, &sci, "other")
        .args(["start", &capture])
        .assert()
        .success();
    let waiting_lane = id_of(env.json(&sci, &["add", "Waiting lane", "--lane", "-p", "2"]));
    let review = id_of(env.json(&sci, &["add", "Review", "--parent", &waiting_lane]));
    as_agent(&env, &sci, "agent-a")
        .args(["park", &review, "look at it", "--waiting-on", "user"])
        .assert()
        .success();
    let empty_lane = id_of(env.json(&sci, &["add", "Empty lane", "--lane", "-p", "3"]));
    let paused_lane = id_of(env.json(&sci, &["add", "Paused lane", "--lane", "-p", "4"]));
    let running = id_of(env.json(&sci, &["add", "Running", "--parent", &paused_lane]));
    as_agent(&env, &sci, "other")
        .args(["start", &running])
        .assert()
        .success();
    env.json(&sci, &["block", &paused_lane, "the host is busy"]);
    let shelved_lane = id_of(env.json(&sci, &["add", "Shelved lane", "--lane"]));
    env.json(
        &sci,
        &["shelve", &shelved_lane, "--defer", "30d", "next quarter"],
    );

    let view = json_as(&env, &sci, "me", &["lanes"]);
    let rows = view["lanes"].as_array().unwrap();
    let order: Vec<&str> = rows
        .iter()
        .map(|row| row["lane"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        order,
        [
            ready_lane.as_str(),
            held_lane.as_str(),
            waiting_lane.as_str(),
            empty_lane.as_str(),
            paused_lane.as_str()
        ],
        "lane order; the shelved lane is absent"
    );

    let ready = &rows[0];
    assert_eq!(ready["state"], "ready");
    assert_eq!(
        ready["pick"]["id"], resumed,
        "parked candidates first, as next takes them"
    );
    assert_eq!(ready["steps"], 1);
    assert_eq!(
        ready["guidance"],
        "Ship the captures. First milestone: one clean run."
    );
    assert!(
        ready.get("held").is_none() && ready.get("causes").is_none(),
        "{ready}"
    );
    assert_eq!(
        json_as(&env, &sci, "me", &["next", "--under", &ready_lane])["next"]["task"]["id"],
        resumed
    );

    let held = &rows[1];
    assert_eq!(held["state"], "held");
    assert_eq!(held["pick"], serde_json::Value::Null);
    assert_eq!(
        held["held"],
        serde_json::json!([{"id": waits, "need": "quiet", "holder": capture, "by": "claim"}])
    );
    assert_eq!(held["causes"], serde_json::json!({"held": 1}));
    assert_eq!(held["steps"], 0, "a held step counts under held only");

    assert_eq!(rows[2]["state"], "waiting");
    assert_eq!(rows[2]["causes"], serde_json::json!({"user": 1}));
    assert_eq!(rows[3]["state"], "empty");
    assert_eq!(
        rows[3]["guidance"],
        serde_json::Value::Null,
        "an empty body"
    );

    let paused = &rows[4];
    assert_eq!(paused["state"], "paused");
    assert_eq!(paused["pick"], serde_json::Value::Null);
    assert_eq!(paused["active"][0]["id"], running);
    assert!(paused.get("causes").is_none(), "{paused}");

    let out = as_agent(&env, &sci, "me")
        .args(["--pretty", "lanes"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains(&format!("ready → {resumed} Resumed step")),
        "{text}"
    );
    assert!(
        text.contains("        guide:  Ship the captures. First milestone: one clean run."),
        "{text}"
    );
    assert!(text.contains(&format!("held: quiet ← {capture}")), "{text}");
    assert!(text.contains("waiting: 1 user"), "{text}");
    assert!(
        text.contains(&format!("        active: {running} Running @")),
        "{text}"
    );

    env.json(&sci, &["unblock", &paused_lane]);
    let view = json_as(&env, &sci, "me", &["lanes"]);
    assert_eq!(view["lanes"][4]["state"], "waiting");
    assert_eq!(view["lanes"][4]["causes"], serde_json::json!({"active": 1}));
}

#[test]
fn lanes_view_counts_every_live_descendant_once_including_recurrences() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let due_lane = id_of(env.json(&sci, &["add", "Due lane", "--lane", "-p", "0"]));
    let due = id_of(env.json(&sci, &["add", "Due sweep", "--parent", &due_lane]));
    env.json(&sci, &["done", &due]);
    env.json(&sci, &["edit", &due, "--every", "30d"]);
    let soon_lane = id_of(env.json(&sci, &["add", "Soon lane", "--lane", "-p", "1"]));
    let soon = id_of(env.json(
        &sci,
        &[
            "add",
            "Soon sweep",
            "--parent",
            &soon_lane,
            "--every",
            "30d",
        ],
    ));
    env.json(&sci, &["start", &soon]);
    env.json(&sci, &["done", &soon]);
    let gone_lane = id_of(env.json(&sci, &["add", "Gone lane", "--lane", "-p", "2"]));
    let gone = id_of(env.json(
        &sci,
        &[
            "add",
            "Gone sweep",
            "--parent",
            &gone_lane,
            "--every",
            "30d",
        ],
    ));
    env.json(&sci, &["drop", &gone, "retired"]);
    let deep_lane = id_of(env.json(&sci, &["add", "Deep lane", "--lane", "-p", "3"]));
    let deep_goal = id_of(env.json(&sci, &["add", "Deep goal", "--parent", &deep_lane]));
    let deep_step = id_of(env.json(&sci, &["add", "Deep step", "--parent", &deep_goal]));

    let mixed = id_of(env.json(&sci, &["add", "Mixed lane", "--lane", "-p", "4"]));
    let first = id_of(env.json(&sci, &["add", "First", "--parent", &mixed, "-p", "0"]));
    env.json(&sci, &["add", "Second", "--parent", &mixed, "-p", "1"]);
    let sub = id_of(env.json(&sci, &["add", "Sub-goal", "--parent", &mixed, "-p", "1"]));
    env.json(&sci, &["add", "Sub step", "--parent", &sub, "-p", "2"]);
    let blocked = id_of(env.json(&sci, &["add", "Blocked", "--parent", &mixed]));
    env.json(&sci, &["block", &blocked, "why"]);
    let both = id_of(env.json(&sci, &["add", "Deferred and blocked", "--parent", &mixed]));
    env.json(&sci, &["block", &both, "why"]);
    env.json(&sci, &["edit", &both, "--defer", "2099-01-01"]);
    env.json(
        &sci,
        &["add", "Depends", "--parent", &mixed, "--depends", &blocked],
    );
    env.json(
        &sci,
        &["add", "Idea", "--parent", &mixed, "--status", "idea"],
    );
    let closed = id_of(env.json(&sci, &["add", "Closed", "--parent", &mixed]));
    env.json(&sci, &["done", &closed, "landed"]);
    let shelved = id_of(env.json(
        &sci,
        &["add", "Shelved", "--parent", &mixed, "--status", "idea"],
    ));
    env.json(&sci, &["shelve", &shelved, "--defer", "30d", "later"]);

    let view = env.json(&sci, &["lanes"]);
    let rows = view["lanes"].as_array().unwrap();
    assert_eq!(rows[0]["state"], "ready", "{view}");
    assert_eq!(rows[0]["pick"]["id"], due, "a due recurrence is the pick");
    assert_eq!(rows[1]["state"], "waiting");
    assert_eq!(
        rows[1]["causes"],
        serde_json::json!({"periodic": 1}),
        "not empty"
    );
    assert_eq!(
        rows[2]["state"], "empty",
        "a dropped recurrence is not live"
    );
    assert_eq!(
        rows[3]["pick"]["id"], deep_step,
        "picked from inside the sub-goal"
    );
    assert_eq!(rows[3]["causes"], serde_json::json!({"goal": 1}));

    let row = &rows[4];
    assert_eq!(row["lane"]["id"], mixed);
    assert_eq!(row["pick"]["id"], first);
    assert_eq!(row["steps"], 2, "Second and Sub step");
    assert_eq!(
        row["causes"],
        serde_json::json!({"deferred": 1, "blocked": 1, "depends": 1, "goal": 1, "other": 1}),
        "deferred-and-blocked counts once, under deferred; closed and shelved are absent"
    );
}

#[test]
fn lanes_view_reports_the_session_gates_as_causes() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    declare_needs(&sci, &[("owner", "the owner judges", false)]);
    let lane = id_of(env.json(&sci, &["add", "Lane", "--lane", "-p", "1"]));
    env.json(
        &sci,
        &[
            "add",
            "Needs the owner",
            "--parent",
            &lane,
            "-p",
            "0",
            "--need",
            "owner",
            "--complexity",
            "low",
        ],
    );
    env.json(&sci, &["add", "Unrated", "--parent", &lane, "-p", "1"]);
    env.json(
        &sci,
        &[
            "add",
            "Below the halt",
            "--parent",
            &lane,
            "-p",
            "3",
            "--complexity",
            "low",
        ],
    );
    env.json(&sci, &["add", "Stop the line", "-p", "0", "--tag", "halt"]);

    let view = env.json(
        &sci,
        &["lanes", "--without", "owner", "--max-complexity", "low"],
    );
    assert_eq!(view["lanes"][0]["state"], "waiting", "{view}");
    assert_eq!(
        view["lanes"][0]["causes"],
        serde_json::json!({"without": 1, "cutoff": 1, "halt": 1})
    );
    assert_eq!(env.json(&sci, &["lanes"])["lanes"][0]["state"], "ready");
    assert_eq!(
        env.fail(&sci, &["lanes", "--without", "nope"]),
        "unknown_need"
    );
}

#[test]
fn lanes_across_projects_name_their_own_lane() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let sci_lane = id_of(env.json(&sci, &["add", "Sci lane", "--lane", "-p", "1"]));
    env.json(&sci, &["add", "Sci step", "--parent", &sci_lane]);
    let fam_lane = id_of(env.json(&fam, &["add", "Fam lane", "--lane", "-p", "0"]));
    let fam_goal = id_of(env.json(&fam, &["add", "Fam goal", "--parent", &fam_lane]));
    let fam_step = id_of(env.json(&fam, &["add", "Fam step", "--parent", &fam_goal]));

    let view = env.json(&sci, &["lanes", "--all-projects"]);
    let rows = view["lanes"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{view}");
    assert_eq!(
        rows[0]["lane"]["id"], fam_lane,
        "priority orders across projects"
    );
    assert_eq!(rows[0]["lane"]["in_lane"], fam_lane);
    assert_eq!(rows[0]["pick"]["id"], fam_step);
    assert_eq!(rows[0]["pick"]["in_lane"], fam_lane);
    assert_eq!(rows[1]["pick"]["in_lane"], sci_lane);

    assert_eq!(
        env.json(&sci, &["lanes"])["lanes"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        env.json(&sci, &["lanes", "--project", "fam"])["lanes"][0]["lane"]["id"],
        fam_lane
    );
}

#[test]
fn lanes_view_reads_holds_only_where_a_project_declares_an_exclusive_need() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let _fam = env.init("fam");
    let lane = id_of(env.json(&sci, &["add", "Lane", "--lane"]));
    env.json(&sci, &["add", "Step", "--parent", &lane]);
    let store = env.claim_store("fam");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "claims = [not toml").unwrap();
    let unknown = |view: &serde_json::Value| {
        warnings_of(view)
            .iter()
            .filter(|w| w.starts_with("hold state unknown for fam"))
            .count()
    };

    let view = env.json(&sci, &["lanes"]);
    assert_eq!(view["lanes"][0]["state"], "ready", "{view}");
    assert_eq!(
        unknown(&view),
        0,
        "no exclusive need: no claim store is read: {view}"
    );

    declare_needs(&sci, &[("quiet", "an idle host", true)]);
    let view = env.json(&sci, &["lanes"]);
    assert_eq!(view["lanes"][0]["state"], "ready", "{view}");
    assert_eq!(unknown(&view), 1, "{view}");
}
