//! A park's run conditions and ref pins at the commands that write and read them: `park
//! --require` / `--pin`, the `quiet` filters, and completion; and an invalidated pin keeps a
//! park out of the pickers and refuses `start` and both `edit` routes to `doing`. The
//! pickers' tests seed the claim store directly so they can pin another host.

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

    /// One more ordinary commit after `advance`.
    fn advance_again(&self) {
        self.write_source("v3");
        self.git(&["commit", "-qam", "advance again"]);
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

impl Fixture {
    /// Parks `id` as a quiet park waiting on the user, with `extra` flags after `--minutes`.
    fn quiet_park(&self, id: &str, extra: &[&str]) -> Value {
        let mut args = vec![
            "park",
            id,
            "run it",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "30",
        ];
        args.extend_from_slice(extra);
        self.json(&args)
    }

    /// The ids `tasks quiet <args>` lists, in order.
    fn quiet(&self, args: &[&str]) -> Vec<String> {
        let mut argv = vec!["quiet"];
        argv.extend_from_slice(args);
        self.json(&argv)["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_string())
            .collect()
    }

    fn park_of(&self, id: &str) -> Value {
        self.json(&["show", id, "--no-fetch"])["park"].clone()
    }
}

fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

#[test]
fn bare_quiet_park_defaults_note_and_overnight() {
    let fx = Fixture::new();
    let id = fx.add("Bare quiet");
    fx.quiet_park(&id, &[]);
    let park = fx.park_of(&id);
    assert_eq!(
        park["conditions"],
        serde_json::json!({
            "presence": "unattended",
            "display": "any",
            "host_load": "idle",
            "host_scope": { "kind": "current" },
        }),
        "{park}"
    );
    assert!(park.get("needs").is_none(), "{park}");
    let notes = note_texts(&fx.json(&["show", &id, "--no-fetch"]));
    assert!(
        notes
            .iter()
            .any(|note| note == "parked (waiting on user, quiet; idle, 30 min): run it"),
        "{notes:?}"
    );
    assert_eq!(fx.quiet(&["--overnight"]), [id.as_str()]);
    assert_eq!(fx.quiet(&["--require", "idle"]), [id.as_str()]);
}

#[test]
fn rich_conditions_badges_and_quiet_filters() {
    let fx = Fixture::new();
    let rich = fx.add("Rich");
    let bare = fx.add("Bare");
    let records = fx.add("Records");
    let wayland = fx.add("Wayland");
    fx.quiet_park(
        &rich,
        &[
            "--require",
            "idle",
            "--require",
            "user-present",
            "--require",
            "tty",
            "--require",
            "sessions-exited=claude-code,codex",
            "--require",
            "stop-service=dropbox",
        ],
    );
    fx.quiet_park(&bare, &[]);
    fx.quiet_park(&records, &["--require", "records-exclusive"]);
    fx.quiet_park(&wayland, &["--require", "wayland"]);

    assert_eq!(
        fx.park_of(&rich)["conditions"],
        serde_json::json!({
            "presence": "user_present",
            "display": "tty",
            "host_load": "idle",
            "sessions": { "exited": { "scope": "harnesses", "harnesses": ["claude-code", "codex"] } },
            "stop_services": ["dropbox"],
            "host_scope": { "kind": "current" },
        })
    );
    let non_compute = |id: &str| fx.park_of(id)["conditions"].clone();
    assert_eq!(non_compute(&records)["host_load"], "any");
    assert_eq!(non_compute(&records)["records_exclusive"], true);
    assert_eq!(non_compute(&wayland)["host_load"], "any");
    assert_eq!(non_compute(&wayland)["display"], "wayland");

    let pretty = fx.env.pretty(&fx.dir, &["quiet"]);
    assert!(
        pretty.contains("idle, tty, user-present, sessions-exited=claude-code,codex, stop:dropbox"),
        "{pretty}"
    );

    assert_eq!(fx.quiet(&["--require", "tty"]), [rich.as_str()]);
    assert_eq!(
        fx.quiet(&["--require", "sessions-exited=codex"]),
        [rich.as_str()]
    );
    assert_eq!(
        fx.quiet(&["--require", "idle", "--require", "user-present"]),
        [rich.as_str()],
        "the filters are all-of"
    );
    assert_eq!(
        fx.quiet(&["--require", "records-exclusive"]),
        [records.as_str()]
    );
    assert_eq!(
        sorted(fx.quiet(&["--host", &host()])),
        sorted(vec![
            rich.clone(),
            bare.clone(),
            records.clone(),
            wayland.clone()
        ]),
        "each park was written here"
    );
    assert!(fx.quiet(&["--host", "elsewhere"]).is_empty());
    let overnight = sorted(fx.quiet(&["--overnight"]));
    assert_eq!(overnight, sorted(vec![bare.clone(), records.clone()]));

    // --require on park belongs to a quiet park, and every value is checked.
    let plain = fx.add("Plain");
    let refusal = fx.error(&["park", &plain, "x", "--require", "idle"]);
    assert_eq!(refusal["kind"], "validation", "{refusal}");
    assert!(
        refusal["detail"]
            .as_str()
            .unwrap()
            .contains("--require on park needs --reason quiet"),
        "{refusal}"
    );
    for bad in ["sometimes", "tty", "sessions-idle=bogus"] {
        let mut args = vec![
            "park",
            plain.as_str(),
            "x",
            "--reason",
            "quiet",
            "--minutes",
            "5",
            "--require",
        ];
        args.push(bad);
        if bad == "tty" {
            args.extend(["--require", "wayland"]);
        }
        let error = fx.error(&args);
        assert_eq!(error["kind"], "validation", "{bad}: {error}");
        assert!(
            error["detail"].as_str().unwrap().contains("--require"),
            "{error}"
        );
    }
    assert!(
        fx.park_of(&plain).is_null(),
        "a refused park writes nothing"
    );
    let conflicts = fx.env.usage(&fx.dir, &["quiet", "--stale", "--valid-only"]);
    assert!(
        conflicts.contains("--stale") && conflicts.contains("--valid-only"),
        "{conflicts}"
    );
    let conflicts = fx.env.usage(&fx.dir, &["quiet", "--stale", "--overnight"]);
    assert!(
        conflicts.contains("--stale") && conflicts.contains("--overnight"),
        "{conflicts}"
    );
}

#[test]
fn overnight_excludes_sessions_exited_all_but_keeps_scoped_and_idle() {
    let fx = Fixture::new();
    let zero = fx.add("Zero sessions");
    let scoped = fx.add("Scoped exit");
    let quiescent = fx.add("Quiescent sessions");
    let mixed = fx.add("Quiescent and scoped");
    fx.quiet_park(
        &zero,
        &["--require", "idle", "--require", "sessions-exited=all"],
    );
    fx.quiet_park(
        &scoped,
        &["--require", "idle", "--require", "sessions-exited=codex"],
    );
    fx.quiet_park(
        &quiescent,
        &["--require", "idle", "--require", "sessions-idle=all"],
    );
    fx.quiet_park(
        &mixed,
        &[
            "--require",
            "idle",
            "--require",
            "sessions-idle=all",
            "--require",
            "sessions-exited=codex",
        ],
    );
    assert_eq!(
        fx.park_of(&zero)["conditions"]["presence"],
        "unattended",
        "no presence flag was given"
    );
    assert_eq!(
        sorted(fx.quiet(&["--overnight"])),
        sorted(vec![scoped, quiescent, mixed]),
    );
    assert_eq!(
        fx.quiet(&["--require", "sessions-exited=all"]),
        [zero.as_str()]
    );
    // The two session requirements that cannot hold together are refused outright.
    let other = fx.add("Contradiction");
    let error = fx.error(&[
        "park",
        &other,
        "x",
        "--reason",
        "quiet",
        "--minutes",
        "5",
        "--require",
        "sessions-exited=all",
        "--require",
        "sessions-idle=all",
    ]);
    assert_eq!(error["kind"], "validation", "{error}");
}

#[test]
fn park_pin_write_validation_and_quiet_stale_valid_only() {
    let fx = Fixture::new();
    let first = fx.head();
    fx.advance();
    let moved_past = fx.head();
    let pinned = fx.add("Pinned run");
    let plain = fx.add("Unpinned run");
    fx.quiet_park(&plain, &[]);

    // A pin on a commit the ref has already left is refused, and nothing is written.
    let refused = fx.error(&[
        "park",
        &pinned,
        "run it",
        "--reason",
        "quiet",
        "--minutes",
        "30",
        "--pin",
        &format!("main@{first}"),
    ]);
    assert_eq!(refused["kind"], "validation", "{refused}");
    let detail = refused["detail"].as_str().unwrap();
    assert!(
        detail.contains("ref_moved") && detail.contains("main"),
        "{detail}"
    );
    assert!(fx.park_of(&pinned).is_null());

    // Unknown commits, missing refs, duplicates and unregistered projects are refused too.
    for (spec, needle) in [
        (format!("main@{}", "0".repeat(40)), "commit"),
        (format!("nosuch@{moved_past}"), "nosuch"),
        (format!("ghost:main@{moved_past}"), "not registered"),
    ] {
        let error = fx.error(&["park", &pinned, "x", "--pin", &spec]);
        assert_eq!(error["kind"], "validation", "{spec}: {error}");
        assert!(
            error["detail"].as_str().unwrap().contains(needle),
            "{spec}: {error}"
        );
    }
    let dup = fx.error(&[
        "park",
        &pinned,
        "x",
        "--pin",
        &format!("main@{moved_past}"),
        "--pin",
        &format!("main@{moved_past}:src/a.rs"),
    ]);
    assert_eq!(dup["kind"], "validation", "{dup}");

    // A short commit expands to the full one; any park reason may pin.
    fx.quiet_park(&pinned, &["--pin", &format!("main@{}", &moved_past[..10])]);
    let park = fx.park_of(&pinned);
    assert_eq!(park["pins"][0]["commit"], moved_past.as_str(), "{park}");
    assert_eq!(park["pins"][0]["ref"], "main");
    assert_eq!(park["validity"]["status"], "valid", "{park}");
    let notes = note_texts(&fx.json(&["show", &pinned, "--no-fetch"]));
    assert!(
        notes
            .iter()
            .any(|note| note.contains("; pin main@") && note.contains("30 min")),
        "{notes:?}"
    );
    let waiting = fx.add("Agent wait");
    fx.json(&[
        "park",
        &waiting,
        "later",
        "--pin",
        &format!("main@{moved_past}"),
    ]);
    assert_eq!(fx.park_of(&waiting)["validity"]["status"], "valid");

    assert_eq!(
        sorted(fx.quiet(&["--valid-only"])),
        sorted(vec![pinned.clone(), plain.clone()])
    );
    assert!(fx.quiet(&["--stale"]).is_empty());

    fx.advance_again();
    let stale = fx.park_of(&pinned);
    assert_eq!(stale["validity"]["status"], "invalidated", "{stale}");
    assert_eq!(stale["validity"]["checks"][0]["reason"], "ref_moved");
    assert_eq!(fx.quiet(&["--stale"]), [pinned.as_str()]);
    assert_eq!(fx.quiet(&["--valid-only"]), [plain.as_str()]);
    assert_eq!(fx.quiet(&["--overnight"]), [plain.as_str()]);
    assert_eq!(
        sorted(fx.quiet(&[])),
        sorted(vec![pinned.clone(), plain.clone()]),
        "unfiltered quiet still shows the stale one, flagged"
    );
    assert!(fx.env.pretty(&fx.dir, &["quiet"]).contains("[STALE]"));
}

#[test]
fn require_completes_tokens_and_harnesses() {
    let fx = Fixture::new();
    let id = fx.add("Completion");
    let complete = |current: &str| -> Vec<String> {
        fx.env.complete_values(
            &fx.dir,
            "bash",
            5,
            &["tasks", "park", &id, "x", "--require", current],
        )
    };
    assert_eq!(complete("sessions-exited=co"), ["sessions-exited=codex"]);
    assert_eq!(
        complete("sessions-idle=claude-code,c"),
        ["sessions-idle=claude-code,codex"]
    );
    assert_eq!(complete("sessions-idle=p"), ["sessions-idle=pi"]);
    assert!(complete("sessions-exited=zzz").is_empty());
    assert_eq!(
        complete("t"),
        ["tty", "tty-preferred"],
        "static tokens match by prefix"
    );
    assert_eq!(complete("host="), ["host=current", "host=all"]);
    let all = complete("");
    for token in [
        "idle",
        "unattended",
        "user-present",
        "tty",
        "tty-preferred",
        "wayland",
        "records-exclusive",
        "sessions-idle",
        "sessions-exited",
        "stop-service=",
        "host=current",
        "host=all",
    ] {
        assert!(
            all.iter().any(|candidate| candidate == token),
            "{token}: {all:?}"
        );
    }
    let quiet = fx.env.complete_values(
        &fx.dir,
        "bash",
        3,
        &["tasks", "quiet", "--require", "sessions-exited=o"],
    );
    assert_eq!(quiet, ["sessions-exited=opencode"]);
}
