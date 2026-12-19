//! End-to-end CLI tests for `sample` pool selection, seeding, and curation flags.

use crate::cli_env::stamp;
use crate::common::{TestEnv, id_of, write_claim};

/// A task backdated far enough to be in the default sample pool.
fn old_task(env: &TestEnv, dir: &std::path::Path, title: &str, status_args: &[&str]) -> String {
    let mut args = vec!["add", title, "-p", "2"];
    args.extend_from_slice(status_args);
    let id = id_of(env.json(dir, &args));
    stamp(dir, &id, "2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z");
    id
}

fn sampled_ids(v: &serde_json::Value) -> Vec<String> {
    v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn sample_counts_the_same_pool_and_draw_by_project() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let empty = env.init("empty");
    env.json(&sci, &["group", "set", "both", "sci", "fam"]);
    old_task(&env, &sci, "S", &[]);
    env.json(&sci, &["add", "Too recent"]);
    let flagged = id_of(env.json(&fam, &["add", "F", "--tag", "needs-curation"]));
    let v = env.json(
        &sci,
        &["sample", "--group", "both", "-n", "1", "--seed", "7"],
    );
    assert_eq!(sampled_ids(&v), [flagged]);
    assert_eq!(
        v["sample"],
        serde_json::json!({"sci":{"eligible":1,"drawn":0},"fam":{"eligible":1,"drawn":1}})
    );
    let all = env.json(&sci, &["sample", "--all-projects", "--seed", "7"]);
    assert_eq!(all["sample"]["sci"]["drawn"], 1);
    assert_eq!(all["sample"]["fam"]["drawn"], 1);
    assert_eq!(
        all["sample"]["empty"],
        serde_json::json!({"eligible":0,"drawn":0})
    );
    assert_eq!(all["warnings"].as_array().unwrap().len(), 1);
    assert!(env.json(&sci, &["list"]).get("sample").is_none());
    assert_eq!(
        env.json(&empty, &["sample"])["sample"]["empty"]["eligible"],
        0
    );
}

#[test]
fn sample_and_ready_omit_an_interrupted_curation_log() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(
        &dir,
        &[
            "add",
            "Curation runs",
            "--source",
            "curation:log",
            "--status",
            "idea",
            "--defer",
            "36500d",
        ],
    );
    assert!(sampled_ids(&env.json(&dir, &["sample", "--older-than", "0d"])).is_empty());
    assert!(sampled_ids(&env.json(&dir, &["ready"])).is_empty());
}

#[test]
fn sample_prioritizes_flagged_tasks_until_a_keep_clears_the_flag() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let ordinary = old_task(&env, &dir, "Ordinary candidate", &[]);
    let flagged = id_of(env.json(&dir, &["add", "Check premise"]));
    let reason = "curation requested: check whether the premise still holds";
    env.json(&dir, &["note", &flagged, reason]);
    env.json(&dir, &["edit", &flagged, "--tag", "needs-curation"]);

    let sample = |limit| sampled_ids(&env.json(&dir, &["sample", "-n", limit, "--seed", "7"]));
    assert_eq!(sample("1"), std::slice::from_ref(&flagged));
    assert_eq!(sample("2"), [flagged.clone(), ordinary.clone()]);

    let second = id_of(env.json(&dir, &["add", "Second check", "--tag", "needs-curation"]));
    let both = sample("3");
    assert_eq!(both[2], ordinary);
    assert!(both[..2].contains(&flagged) && both[..2].contains(&second));
    assert_eq!(sample("1"), both[..1]);
    assert_eq!(sample("3"), both);

    // Revalidate the unchanged task, then record the sampled keep by clearing its tag.
    let reviewed = env.json(&dir, &["show", &flagged]);
    let rechecked = env.json(&dir, &["show", &flagged]);
    assert_eq!(reviewed["task_revision"], rechecked["task_revision"]);
    assert!(rechecked.get("claim").is_none());
    assert_eq!(rechecked["task"]["status"], "todo");
    env.json(&dir, &["edit", &flagged, "--rm-tag", "needs-curation"]);
    let kept = env.json(&dir, &["show", &flagged]);
    assert!(kept["task"]["tags"].as_array().is_none_or(Vec::is_empty));
    assert!(
        kept["task"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["text"] == reason)
    );
    assert_eq!(sample("3"), [second, ordinary]);
}

#[test]
fn sample_flag_does_not_bypass_other_eligibility_checks() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let ordinary = old_task(&env, &dir, "Ordinary candidate", &[]);
    let flagged = |title| id_of(env.json(&dir, &["add", title, "--tag", "needs-curation"]));
    let deferred = flagged("Deferred");
    env.json(&dir, &["edit", &deferred, "--defer", "2099-01-02"]);
    let dropped = flagged("Dropped");
    env.json(&dir, &["drop", &dropped, "Retired"]);
    let legacy = flagged("Legacy proposal");
    env.json(&dir, &["note", &legacy, "curate: stale; proposal: drop"]);
    let named = flagged("Named decision");
    env.json(
        &dir,
        &[
            "decision", "open", &named, "--kind", "question", "--origin", "workflow", "--text",
            "Proceed?",
        ],
    );
    let claimed = flagged("Claimed");
    write_claim(&env, "sci", &claimed, "other-session", true);

    let result = env.json(&dir, &["sample", "-n", "10", "--seed", "7"]);
    assert_eq!(sampled_ids(&result), [ordinary]);
    let warnings = result["warnings"].to_string();
    assert!(
        warnings.contains(&format!("{legacy} pending: drop")),
        "{result}"
    );
    assert!(
        warnings.contains(&format!("{named} pending: [question] Proceed?")),
        "{result}"
    );
    assert!(
        warnings.contains(&claimed) && warnings.contains("other-session"),
        "{result}"
    );
}

#[test]
fn sample_draws_only_from_the_curable_pool() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let idea = old_task(&env, &dir, "Idea", &["--status", "idea"]);
    let todo = old_task(&env, &dir, "Todo", &[]);
    let blocked = id_of(env.json(&dir, &["add", "Blocked", "-p", "2"]));
    env.json(&dir, &["block", &blocked, "waiting"]);
    stamp(
        &dir,
        &blocked,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    let doing = old_task(&env, &dir, "Doing", &[]);
    env.json(&dir, &["start", &doing]);
    stamp(&dir, &doing, "2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z");
    let done = old_task(&env, &dir, "Done", &[]);
    env.json(&dir, &["done", &done]);
    stamp(&dir, &done, "2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z");
    let dropped = old_task(&env, &dir, "Dropped", &[]);
    env.json(&dir, &["drop", &dropped, "not needed"]);
    stamp(
        &dir,
        &dropped,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    let recent = id_of(env.json(&dir, &["add", "Recent", "-p", "2"]));
    let live = old_task(&env, &dir, "Live claim", &[]);
    write_claim(&env, "sci", &live, "other-session", true);
    // a curate note whose proposal the human has not answered keeps the task out; a
    // curate note without one, or any later note, does not
    let pending = old_task(&env, &dir, "Pending", &[]);
    env.json(
        &dir,
        &[
            "note",
            &pending,
            "curate: stale; body tightened; proposal: drop, landed in abc1234",
        ],
    );
    stamp(
        &dir,
        &pending,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    let kept = old_task(&env, &dir, "Kept", &[]);
    env.json(&dir, &["note", &kept, "curate: keep; nothing to change"]);
    stamp(&dir, &kept, "2026-01-01T00:00:00Z", "2026-01-01T00:00:00Z");
    let answered = old_task(&env, &dir, "Answered", &[]);
    env.json(
        &dir,
        &["note", &answered, "curate: duplicate; proposal: merge"],
    );
    env.json(&dir, &["note", &answered, "declined: they differ in scope"]);
    stamp(
        &dir,
        &answered,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    // last: `note` prunes dead claims from the store, so a stale claim written earlier
    // would be swept before the draw
    let stale = old_task(&env, &dir, "Stale claim", &[]);
    write_claim(&env, "sci", &stale, "gone-session", false);

    let v = env.json(&dir, &["sample", "-n", "10", "--seed", "1"]);
    let mut ids = sampled_ids(&v);
    ids.sort();
    let mut expected = vec![
        idea.clone(),
        todo.clone(),
        blocked.clone(),
        stale.clone(),
        kept.clone(),
        answered.clone(),
    ];
    expected.sort();
    assert_eq!(ids, expected, "{v}");
    for absent in [&doing, &done, &dropped, &recent, &live, &pending] {
        assert!(!ids.contains(absent), "{absent} must not be drawn: {v}");
    }
    let warnings = v["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| {
            let w = w.as_str().unwrap();
            w.contains(&live) && w.contains("omitted") && w.contains("other-session")
        }),
        "{v}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap() == format!("{pending} pending: drop, landed in abc1234")),
        "{v}"
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap().contains("pool holds 6")),
        "{v}"
    );
    // rows are list rows: the same keys, with the claim reported on the stale one
    let row = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == stale)
        .unwrap();
    assert_eq!(row["claim"]["live"], false, "{row}");
    assert!(row.get("child_count").is_some(), "{row}");
}

#[test]
fn sample_treats_a_scope_proposal_like_a_curate_proposal() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let pending = old_task(&env, &dir, "Pending", &["--status", "idea"]);
    env.json(
        &dir,
        &[
            "note",
            &pending,
            "scope: drop; landed in abc1234; proposal: drop, abc1234",
        ],
    );
    stamp(
        &dir,
        &pending,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    let readmitted = old_task(&env, &dir, "Readmitted", &["--status", "idea"]);
    env.json(
        &dir,
        &["note", &readmitted, "scope: drop; proposal: drop, dup of x"],
    );
    env.json(&dir, &["note", &readmitted, "declined: keep it"]);
    stamp(
        &dir,
        &readmitted,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );
    let briefed = old_task(&env, &dir, "Briefed", &["--status", "idea"]);
    env.json(
        &dir,
        &[
            "note",
            &briefed,
            "scope: briefed; brief: docs/notes/x-brief.md",
        ],
    );
    stamp(
        &dir,
        &briefed,
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z",
    );

    let v = env.json(&dir, &["sample", "-n", "10", "--seed", "1"]);
    let mut ids = sampled_ids(&v);
    ids.sort();
    let mut expected = vec![readmitted.clone(), briefed.clone()];
    expected.sort();
    assert_eq!(
        ids, expected,
        "a scope verdict without a proposal stays in the pool"
    );
    let warnings = v["warnings"].as_array().unwrap();
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().unwrap() == format!("{pending} pending: drop, abc1234")),
        "{warnings:?}"
    );
}

#[test]
fn sample_older_than_zero_admits_fresh_tasks_and_goals_stay_in() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let goal = id_of(env.json(&dir, &["add", "Goal", "-p", "2"]));
    let child = id_of(env.json(&dir, &["add", "Child", "-p", "2", "--parent", &goal]));
    // clock skew: a record stamped in the future is "within" every positive window
    let future = id_of(env.json(&dir, &["add", "Future", "-p", "2"]));
    stamp(
        &dir,
        &future,
        "2026-01-01T00:00:00Z",
        "2999-01-01T00:00:00Z",
    );

    let v = env.json(&dir, &["sample", "-n", "10"]);
    assert_eq!(sampled_ids(&v), Vec::<String>::new(), "{v}");
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("not updated in 7 days")),
        "{v}"
    );

    let v = env.json(&dir, &["sample", "-n", "10", "--older-than", "0d"]);
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("any age")),
        "{v}"
    );
    let mut ids = sampled_ids(&v);
    ids.sort();
    let mut expected = vec![goal, child, future];
    expected.sort();
    assert_eq!(ids, expected, "{v}");
}

#[test]
fn sample_bounds_older_than_at_the_cli() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    old_task(&env, &dir, "T", &[]);
    for bad in [
        "7",
        "36501d",
        "5215w",
        "10000000d",
        "18446744073709551615d",
        "0w",
    ] {
        let err = env.usage(&dir, &["sample", "--older-than", bad]);
        assert!(err.contains("--older-than") && err.contains(bad), "{err}");
    }
    // Zero has one spelling; the other zeros name it, and no other rejection does.
    for zero in ["0", "0w"] {
        let err = env.usage(&dir, &["sample", "--older-than", zero]);
        assert!(err.contains("0d skips the age check"), "{err}");
    }
    let err = env.usage(&dir, &["sample", "--older-than", "7"]);
    assert!(!err.contains("0d skips the age check"), "{err}");
    // a leading minus reads as a flag unless attached to the option
    let err = env.usage(&dir, &["sample", "--older-than=-1d"]);
    assert!(err.contains("--older-than") && err.contains("-1d"), "{err}");
    let v = env.json(&dir, &["sample", "--older-than", "36500d"]);
    assert!(sampled_ids(&v).is_empty(), "{v}");
}

/// Pins the seeded draw so a change of generator or generator width is caught. All twenty
/// tasks share one `updated` timestamp, so GCD scaling normalizes every weight to 1 and
/// each slot draws `rng.u64(0..n - i)` over the pool sorted lexically by id — matching the
/// original `fastrand 2.5.0` sequence on every calendar day; on a 32-bit target
/// `Rng::usize` would give different values.
#[test]
fn sample_seeded_draw_is_a_known_answer() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for n in 0..20u32 {
        let id = format!("sci-{n:06x}");
        std::fs::write(
            dir.join(format!("tasks/{id}.md")),
            format!(
                "---\nid: {id}\ntitle: T{n}\nstatus: todo\npriority: 2\n\
                 created: 2026-01-01T00:00:00Z\nupdated: 2026-01-01T00:00:00Z\n\
                 depends: []\ntags: []\n---\n"
            ),
        )
        .unwrap();
    }
    let v = env.json(&dir, &["sample", "--seed", "7"]);
    assert_eq!(
        sampled_ids(&v),
        vec!["sci-00000f", "sci-000005", "sci-00000e"],
        "{v}"
    );
    let v = env.json(&dir, &["sample", "--seed", "8"]);
    assert_eq!(
        sampled_ids(&v),
        vec!["sci-000005", "sci-000002", "sci-000000"],
        "{v}"
    );
    let v = env.json(&dir, &["sample", "-n", "5", "--seed", "7"]);
    assert_eq!(
        sampled_ids(&v),
        vec![
            "sci-00000f",
            "sci-000005",
            "sci-00000e",
            "sci-00000b",
            "sci-000001"
        ],
        "{v}"
    );
}

#[test]
fn sample_is_reproducible_by_seed_and_defaults_to_three() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for n in 0..20 {
        old_task(&env, &dir, &format!("T{n}"), &[]);
    }
    let a = sampled_ids(&env.json(&dir, &["sample", "--seed", "7"]));
    let b = sampled_ids(&env.json(&dir, &["sample", "--seed", "7"]));
    assert_eq!(a, b);
    assert_eq!(a.len(), 3);
    let c = sampled_ids(&env.json(&dir, &["sample", "--seed", "8"]));
    assert_ne!(
        a, c,
        "two seeds over twenty tasks should not draw the same three in order"
    );
    let five = sampled_ids(&env.json(&dir, &["sample", "-n", "5", "--seed", "7"]));
    assert_eq!(five.len(), 5);
    let mut unique = five.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 5, "without replacement");
}

#[test]
fn sample_of_an_empty_pool_is_empty_with_a_warning() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let v = env.json(&dir, &["sample"]);
    assert_eq!(v["tasks"], serde_json::json!([]));
    assert!(
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("pool holds 0")),
        "{v}"
    );
    let out = env.cmd(&dir).args(["--pretty", "sample"]).output().unwrap();
    assert!(out.status.success());
}

#[test]
fn sample_scopes_like_the_other_read_commands() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let fam = env.init("fam");
    let nowhere = tempfile::tempdir().unwrap();
    let s = old_task(&env, &sci, "S", &[]);
    let f = old_task(&env, &fam, "F", &[]);

    let v = env.json(&sci, &["sample", "-n", "10", "--project", "fam"]);
    assert_eq!(sampled_ids(&v), vec![f.clone()], "{v}");

    let v = env.json(
        nowhere.path(),
        &["sample", "-n", "10", "--all-projects", "--seed", "1"],
    );
    let mut ids = sampled_ids(&v);
    ids.sort();
    let mut expected = vec![s.clone(), f.clone()];
    expected.sort();
    assert_eq!(ids, expected, "{v}");

    let out = env
        .cmd(&sci)
        .args(["sample", "--project", "fam", "--all-projects"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "clap conflict");

    let out = env
        .cmd(&sci)
        .args(["--pretty", "sample", "-n", "10", "--project", "fam"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&f) && text.contains("F"), "{text}");
}

fn days_ago_stamp(days: i64) -> String {
    let ts =
        (time::OffsetDateTime::now_utc() - time::Duration::days(days) - time::Duration::hours(1))
            .replace_nanosecond(0)
            .unwrap();
    ts.format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

fn stamped_task(env: &TestEnv, dir: &std::path::Path, title: &str, updated: &str) -> String {
    let id = id_of(env.json(dir, &["add", title, "-p", "2"]));
    stamp(dir, &id, "2026-01-01T00:00:00Z", updated);
    id
}

#[test]
fn sample_weights_draws_by_days_since_updated() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let old = stamped_task(&env, &dir, "Long untouched", &days_ago_stamp(180));
    let recent_stamp = days_ago_stamp(8);
    let recents: Vec<String> = (0..5)
        .map(|i| stamped_task(&env, &dir, &format!("Recent {i}"), &recent_stamp))
        .collect();

    let mut old_draws = 0usize;
    let mut recent_draws = 0usize;
    for seed in 1..=40u64 {
        let seed_arg = seed.to_string();
        let v = env.json(&dir, &["sample", "-n", "1", "--seed", &seed_arg]);
        let ids = sampled_ids(&v);
        assert_eq!(ids.len(), 1, "{v}");
        if ids[0] == old {
            old_draws += 1;
        } else if recents.contains(&ids[0]) {
            recent_draws += 1;
        } else {
            panic!("unexpected id {ids:?}");
        }
    }
    assert!(
        old_draws >= 25,
        "expected long-untouched task (180d vs 5x8d) to dominate across 40 seeds, got old={old_draws} recent={recent_draws}"
    );
    assert!(
        recent_draws > 0,
        "recent tasks should retain a nonzero chance, got old={old_draws} recent={recent_draws}"
    );

    let zero = env.json(&dir, &["sample", "-n", "0", "--seed", "7"]);
    assert!(sampled_ids(&zero).is_empty(), "{zero}");
    assert_eq!(
        zero["sample"]["sci"],
        serde_json::json!({"eligible": 6, "drawn": 0})
    );
}

#[test]
fn sample_gives_floor_weight_to_zero_day_and_future_records() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let older = stamped_task(&env, &dir, "Older", &days_ago_stamp(10));
    let today = stamped_task(&env, &dir, "Today", &days_ago_stamp(0));
    let future = stamped_task(&env, &dir, "Future", "2999-01-01T00:00:00Z");

    let mut older_draws = 0usize;
    let mut today_draws = 0usize;
    let mut future_draws = 0usize;
    for seed in 1..=60u64 {
        let seed_arg = seed.to_string();
        let v = env.json(
            &dir,
            &[
                "sample",
                "-n",
                "1",
                "--older-than",
                "0d",
                "--seed",
                &seed_arg,
            ],
        );
        let ids = sampled_ids(&v);
        assert_eq!(ids.len(), 1, "{v}");
        if ids[0] == older {
            older_draws += 1;
        } else if ids[0] == today {
            today_draws += 1;
        } else if ids[0] == future {
            future_draws += 1;
        } else {
            panic!("unexpected id {ids:?}");
        }
    }
    assert!(
        older_draws >= 35 && older_draws > today_draws && older_draws > future_draws,
        "10d task should dominate 0d/future floor-weight tasks: older={older_draws} today={today_draws} future={future_draws}"
    );
    assert!(
        today_draws > 0 && future_draws > 0,
        "0d and future-dated records must keep nonzero floor weight: older={older_draws} today={today_draws} future={future_draws}"
    );
}

#[test]
fn sample_weights_flagged_group_while_preserving_flag_priority() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let old_flagged = id_of(env.json(
        &dir,
        &["add", "Old flagged", "-p", "2", "--tag", "needs-curation"],
    ));
    stamp(
        &dir,
        &old_flagged,
        "2026-01-01T00:00:00Z",
        &days_ago_stamp(180),
    );
    let fresh_flagged = id_of(env.json(
        &dir,
        &["add", "Fresh flagged", "-p", "2", "--tag", "needs-curation"],
    ));
    stamp(
        &dir,
        &fresh_flagged,
        "2026-01-01T00:00:00Z",
        &days_ago_stamp(0),
    );
    let ancient_ordinary = stamped_task(&env, &dir, "Ancient ordinary", &days_ago_stamp(500));

    let mut old_draws = 0usize;
    let mut fresh_draws = 0usize;
    for seed in 1..=30u64 {
        let seed_arg = seed.to_string();
        let v = env.json(&dir, &["sample", "-n", "1", "--seed", &seed_arg]);
        let ids = sampled_ids(&v);
        assert_eq!(ids.len(), 1, "{v}");
        assert_ne!(
            ids[0], ancient_ordinary,
            "flagged tasks must still draw ahead of older ordinary tasks"
        );
        if ids[0] == old_flagged {
            old_draws += 1;
        } else if ids[0] == fresh_flagged {
            fresh_draws += 1;
        } else {
            panic!("unexpected id {ids:?}");
        }
    }
    assert!(
        old_draws >= 25,
        "within flagged group, 180d task should dominate 0d floor task: old={old_draws} fresh={fresh_draws}"
    );

    let all = sampled_ids(&env.json(&dir, &["sample", "-n", "3", "--seed", "7"]));
    assert_eq!(all.len(), 3);
    assert_eq!(all[2], ancient_ordinary);
    assert!(all[..2].contains(&old_flagged) && all[..2].contains(&fresh_flagged));
}

#[test]
fn sample_help_describes_activity_weighted_draw() {
    let env = TestEnv::new();
    let dir = tempfile::tempdir().unwrap();
    let out = env
        .cmd(dir.path())
        .args(["sample", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(
        help.contains("weighted") && help.contains("updated"),
        "expected sample --help to describe activity-weighted draw:\n{help}"
    );
}
