//! A park's ref pins at the commands that hand work out or start it: an invalidated pin
//! keeps a park out of the pickers and refuses `start` and both `edit` routes to `doing`.
//! The claim store is seeded directly, so this runs ahead of the `park --pin` flag.

mod common;

use common::{TestEnv, editor_script, git_fixture, id_of};
use serde_json::Value;
use std::path::PathBuf;

/// A project that is also a Git checkout, so its parks can pin `main`.
struct Fixture {
    env: TestEnv,
    dir: PathBuf,
}

impl Fixture {
    fn new() -> Fixture {
        let mut env = TestEnv::new();
        let dir = env.init("pc");
        let fixture = Fixture { env, dir };
        fixture.git(&["init", "-q", "-b", "main"]);
        git_fixture::assert_repo(fixture.env.home.path(), &fixture.dir);
        fixture.write_source("v1");
        fixture.git(&["add", "src/a.rs"]);
        fixture.git(&["commit", "-qm", "seed"]);
        fixture
    }

    fn git(&self, args: &[&str]) -> String {
        let out = git_fixture::command(self.env.home.path(), &self.dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn write_source(&self, text: &str) {
        std::fs::create_dir_all(self.dir.join("src")).unwrap();
        std::fs::write(self.dir.join("src/a.rs"), text).unwrap();
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    /// An ordinary commit on `main`: every pin on it is past.
    fn advance(&self) {
        self.write_source("v2");
        self.git(&["commit", "-qam", "advance"]);
    }

    fn add(&self, title: &str) -> String {
        id_of(
            self.env
                .json(&self.dir, &["add", title, "--status", "todo"]),
        )
    }

    fn json(&self, args: &[&str]) -> Value {
        self.env.json(&self.dir, args)
    }

    /// Parks as the store holds them: each `(task, waiting_on, host)` pins `main` at
    /// `commit`; a user park is a quiet one.
    fn seed_parks(&self, commit: &str, parks: &[(&str, &str, &str)]) {
        let store = self.env.claim_store("pc");
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        let text: String = parks
            .iter()
            .map(|(id, waiting_on, host)| {
                let reason = if *waiting_on == "user" {
                    "reason = \"quiet\"\n"
                } else {
                    ""
                };
                format!(
                    "[parks.\"{id}\"]\nowner = \"tester\"\nsession = \"test:park\"\nhost = {host:?}\n\
                     worktree = {:?}\nat = \"2026-12-06T00:00:00Z\"\nnext_step = \"rerun the build\"\n\
                     waiting_on = \"{waiting_on}\"\n{reason}title = \"Queued\"\n\
                     pins = [{{ ref = \"main\", commit = \"{commit}\" }}]\n\n",
                    self.dir.display().to_string()
                )
            })
            .collect();
        std::fs::write(store, text).unwrap();
    }

    /// The error a failing command printed.
    fn error(&self, args: &[&str]) -> Value {
        self.error_with(args, None)
    }

    fn error_with(&self, args: &[&str], editor: Option<&str>) -> Value {
        let mut command = self.env.cmd(&self.dir);
        if let Some(editor) = editor {
            command.env("EDITOR", editor);
        }
        let out = command.args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "tasks {args:?}: {out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        let error: Value = serde_json::from_slice(&out.stderr).expect("json error on stderr");
        error["error"].clone()
    }
}

fn host() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .unwrap()
        .trim()
        .to_string()
}

fn warned(output: &Value, needle: &str) -> bool {
    output["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains(needle))
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

fn note_texts(show: &Value) -> Vec<String> {
    show["task"]["notes"]
        .as_array()
        .map(|notes| {
            notes
                .iter()
                .map(|note| note["text"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn start_and_edit_refuse_invalidated_park_pin() {
    let fx = Fixture::new();
    let queued = fx.add("Queued run");
    let other = fx.add("Other work");
    let editor = editor_script(
        fx.env.home.path(),
        "sed -i 's/status: todo/status: doing/' \"$1\"",
    );
    fx.seed_parks(&fx.head(), &[(queued.as_str(), "agent", &host())]);
    assert_eq!(
        fx.json(&["show", &queued, "--no-fetch"])["park"]["validity"]["status"],
        "valid",
        "the pin holds until main moves"
    );
    fx.advance();

    // The stale park is out of every picker, with a warning, while `--force` has not yet
    // cleared it: these reads come first.
    let show = fx.json(&["show", &queued, "--no-fetch"]);
    assert_eq!(show["park"]["validity"]["status"], "invalidated");
    let pick_up = show["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|action| action["action"] == "pick_up")
        .unwrap();
    assert_eq!(pick_up["available"], false);
    assert!(
        pick_up["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|reason| reason["code"] == "park_invalidated"),
        "{pick_up}"
    );
    let next = fx.json(&["next"]);
    assert_eq!(next["next"]["task"]["id"], other.as_str(), "{next}");
    assert!(
        warned(&next, &queued) && warned(&next, "ref_moved"),
        "{next}"
    );
    let ready = fx.json(&["ready"]);
    assert!(!ids(&ready["tasks"]).contains(&queued.as_str()), "{ready}");
    assert!(warned(&ready, &queued), "{ready}");

    // `start` and both `edit` routes to doing refuse and point at the override.
    let refused = fx.error(&["start", &queued]);
    assert_eq!(refused["kind"], "park_invalidated", "{refused}");
    let message = refused["detail"].as_str().unwrap();
    assert!(message.contains("main @ "), "{message}");
    assert!(
        message.contains(&format!("tasks start {queued} --force --reason")),
        "{message}"
    );
    let no_reason = fx.error(&["start", &queued, "--force"]);
    assert_eq!(no_reason["kind"], "validation", "{no_reason}");
    assert!(
        no_reason["detail"].as_str().unwrap().contains("--reason"),
        "{no_reason}"
    );
    assert_eq!(
        fx.error(&["edit", &queued, "--status", "doing"])["kind"],
        "park_invalidated"
    );
    assert_eq!(
        fx.error_with(&["edit", &queued, "--editor"], Some(&editor))["kind"],
        "park_invalidated"
    );
    let still = fx.json(&["show", &queued, "--no-fetch"]);
    assert_eq!(still["task"]["status"], "todo");
    assert_eq!(still["park"]["validity"]["status"], "invalidated");

    // The override starts it, leaves a stamped note, and clears the park.
    fx.json(&["start", &queued, "--force", "--reason", "rebasing"]);
    let started = fx.json(&["show", &queued, "--no-fetch"]);
    assert_eq!(started["task"]["status"], "doing");
    assert!(started["park"].is_null(), "{started}");
    let notes = note_texts(&started);
    assert!(
        notes.iter().any(|note| note
            .starts_with("park pin override: started past invalidated pin main @ ")
            && note.ends_with(": rebasing")),
        "{notes:?}"
    );
}

#[test]
fn unverifiable_pin_warns_on_start_and_still_starts() {
    let fx = Fixture::new();
    let queued = fx.add("Queued run");
    fx.seed_parks(&fx.head(), &[(queued.as_str(), "agent", "another-host")]);
    fx.advance();
    let show = fx.json(&["show", &queued, "--no-fetch"]);
    assert_eq!(show["park"]["validity"]["status"], "unknown");
    let next = fx.json(&["next"]);
    assert_eq!(
        next["next"]["task"]["id"],
        queued.as_str(),
        "an unknown pin stays offered: {next}"
    );
    let started = fx.json(&["start", &queued]);
    assert!(
        warned(&started, &queued) && warned(&started, "other_host"),
        "{started}"
    );
    assert_eq!(
        fx.json(&["show", &queued, "--no-fetch"])["task"]["status"],
        "doing"
    );
}

#[test]
fn lanes_count_an_invalidated_park_and_frontier_stops_asking_for_its_window() {
    let fx = Fixture::new();
    let lane = id_of(fx.json(&["add", "Lane", "--lane", "-p", "0"]));
    let queued = id_of(fx.json(&["add", "Queued run", "--parent", &lane]));
    let waiting = id_of(fx.json(&["add", "Window run", "--parent", &lane]));
    fx.seed_parks(
        &fx.head(),
        &[
            (queued.as_str(), "agent", &host()),
            (waiting.as_str(), "user", &host()),
        ],
    );
    fx.advance();

    let lanes = fx.json(&["lanes"]);
    let causes = &lanes["lanes"][0]["causes"];
    assert_eq!(causes["invalidated"], 1, "{lanes}");
    assert_eq!(causes["user"], 1, "{lanes}");
    assert!(lanes["lanes"][0]["pick"].is_null(), "{lanes}");

    let report = fx.json(&["tree", &waiting, "--deps", "--frontier"]);
    let kinds = |section: &str| -> Vec<String> {
        report[section]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["subject"] == waiting.as_str())
            .map(|row| row["kind"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(
        !kinds("actions").contains(&"host_condition".to_string()),
        "{report}"
    );
    assert!(
        kinds("waits").contains(&"park_invalidated".to_string()),
        "{report}"
    );
    let wait = report["waits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "park_invalidated")
        .unwrap();
    assert_eq!(wait["owner"], "agent");
    assert_eq!(report["coverage"]["complete"], true, "{report}");
}
