//! A park's run conditions and ref pins at the commands that write and read them: `park
//! --require` / `--pin`, the `quiet` filters, and completion; and an invalidated pin keeps a
//! park out of the pickers and refuses `start` and both `edit` routes to `doing`. The
//! pickers' tests seed the claim store directly so they can pin another host. The
//! boundary suite at the end runs each failure mode across every command that reads
//! conditions and pins, over real Git repositories.

mod common;

use common::{TestEnv, editor_script, git_fixture, id_of};
use serde_json::Value;
use std::path::{Path, PathBuf};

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
        git_in(self.env.home.path(), &self.dir, args)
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

/// Runs Git in `dir` under the isolated fixture environment and returns its trimmed output.
fn git_in(home: &Path, dir: &Path, args: &[&str]) -> String {
    let out = git_fixture::command(home, dir).args(args).output().unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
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
    fx.git(&["branch", "topic"]);
    fx.quiet_park(&pinned, &["--pin", &format!("topic@{}", &moved_past[..10])]);
    let park = fx.park_of(&pinned);
    assert_eq!(park["pins"][0]["commit"], moved_past.as_str(), "{park}");
    assert_eq!(park["pins"][0]["ref"], "topic");
    assert_eq!(park["validity"]["status"], "valid", "{park}");
    let notes = note_texts(&fx.json(&["show", &pinned, "--no-fetch"]));
    assert!(
        notes
            .iter()
            .any(|note| note.contains("; pin topic@") && note.contains("30 min")),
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
    fx.git(&["branch", "-f", "topic", "HEAD"]);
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

// The boundary suite: each test below runs a failure mode of the park conditions across
// every command that reads them, over real Git repositories and the real claim store.

impl Fixture {
    fn write(&self, rel: &str, text: &str) {
        let path = self.dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// Stages `paths` and commits them on the checked-out branch.
    fn commit_files(&self, message: &str, paths: &[&str]) -> String {
        let mut add = vec!["add", "--"];
        add.extend_from_slice(paths);
        self.git(&add);
        self.git(&["commit", "-qm", message]);
        self.head()
    }

    /// A task parked `waiting_on: agent` behind `--pin <spec>`.
    fn pin_task(&self, title: &str, spec: &str) -> String {
        let id = self.add(title);
        self.json(&[
            "park",
            &id,
            "wait for the base",
            "--waiting-on",
            "agent",
            "--pin",
            spec,
        ]);
        id
    }

    fn validity(&self, id: &str) -> Value {
        self.park_of(id)["validity"].clone()
    }

    /// Another registered project that is its own Git checkout, with `main` committed.
    fn sibling(&mut self, prefix: &str) -> PathBuf {
        let dir = self.env.init(prefix);
        let home = self.env.home.path().to_path_buf();
        git_in(&home, &dir, &["init", "-q", "-b", "main"]);
        git_fixture::assert_repo(&home, &dir);
        std::fs::write(dir.join("README"), "one").unwrap();
        git_in(&home, &dir, &["add", "README"]);
        git_in(&home, &dir, &["commit", "-qm", "seed"]);
        dir
    }

    /// Adds park entries to the project's claim store as written, keeping the others.
    fn append_parks(&self, entries: &[String]) {
        let store = self.env.claim_store("pc");
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        let mut text = std::fs::read_to_string(&store).unwrap_or_default();
        for entry in entries {
            text.push_str(entry);
            text.push('\n');
        }
        std::fs::write(store, text).unwrap();
    }

    /// Puts a `git` ahead of the real one on the commands' `PATH` that logs every call the
    /// tracker makes (those with `GIT_OPTIONAL_LOCKS=0`, which the fixture's own Git runs
    /// never set) and fails the calls named by `GitShim::inject`.
    fn install_git_shim(&self) -> GitShim {
        let fake_bin = self.env.fake_bin();
        let real = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("git"))
            .find(|candidate| candidate.is_file() && !candidate.starts_with(&fake_bin))
            .expect("git on PATH");
        let shim = GitShim {
            log: self.env.home.path().join("git-shim.log"),
            inject: self.env.home.path().join("git-shim.inject"),
        };
        let script = format!(
            "#!/bin/sh\n\
             if [ \"$GIT_OPTIONAL_LOCKS\" = 0 ]; then\n\
             printf '%s\\n' \"$*\" >> '{log}'\n\
             if [ -f '{inject}' ]; then\n\
             while IFS= read -r needle; do\n\
             case \"$*\" in *\"$needle\"*) echo 'fatal: injected failure' >&2; exit 128;; esac\n\
             done < '{inject}'\n\
             fi\n\
             fi\n\
             exec '{real}' \"$@\"\n",
            log = shim.log.display(),
            inject = shim.inject.display(),
            real = real.display(),
        );
        let path = fake_bin.join("git");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        shim
    }
}

/// The logging, failure-injecting `git` that `Fixture::install_git_shim` installed.
struct GitShim {
    log: PathBuf,
    inject: PathBuf,
}

impl GitShim {
    /// The argument lines of every tracker Git call since the last `clear`.
    fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn clear(&self) {
        let _ = std::fs::remove_file(&self.log);
    }

    /// From now on, any tracker Git call whose arguments contain a needle fails with 128.
    fn inject(&self, needles: &[&str]) {
        std::fs::write(&self.inject, format!("{}\n", needles.join("\n"))).unwrap();
    }

    fn heal(&self) {
        let _ = std::fs::remove_file(&self.inject);
    }
}

/// Asserts the roll-up status of `validity` and the reason of its only check.
#[track_caller]
fn assert_verdict(validity: &Value, status: &str, reason: Option<&str>) {
    assert_eq!(validity["status"], status, "{validity}");
    assert_eq!(
        validity["checks"][0]["reason"],
        reason.map_or(Value::Null, Value::from),
        "{validity}"
    );
}

#[track_caller]
fn changed_paths(validity: &Value) -> Vec<&str> {
    validity["checks"][0]["changed_paths"]
        .as_array()
        .map(|paths| paths.iter().map(|path| path.as_str().unwrap()).collect())
        .unwrap_or_default()
}

/// The row of `id` in a `{"tasks": [...]}` listing.
#[track_caller]
fn row<'a>(listing: &'a Value, id: &str) -> &'a Value {
    listing["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} missing from {listing}"))
}

/// The reason codes of one projected action.
#[track_caller]
fn reason_codes(row: &Value, action: &str) -> Vec<String> {
    let action = row["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|candidate| candidate["action"] == action)
        .unwrap_or_else(|| panic!("no {action} on {row}"));
    assert_eq!(action["available"], false, "{action}");
    action["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason["code"].as_str().unwrap().to_string())
        .collect()
}

/// The `kind` of every row of a frontier section about `subject`.
fn frontier_kinds(report: &Value, section: &str, subject: &str) -> Vec<String> {
    report[section]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["subject"] == subject)
        .map(|row| row["kind"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn exact_pin_full_cross_command_lifecycle() {
    let fx = Fixture::new();
    let lane = id_of(fx.json(&["add", "Lane", "--lane", "-p", "0"]));
    let window = id_of(fx.json(&["add", "Window run", "--parent", &lane]));
    let queued = id_of(fx.json(&["add", "Queued run", "--parent", &lane]));
    let other = fx.add("Other work");
    let pinned = fx.head();
    fx.git(&["branch", "topic"]);
    fx.quiet_park(
        &window,
        &["--require", "idle", "--pin", &format!("topic@{pinned}")],
    );
    fx.json(&[
        "park",
        &queued,
        "rerun",
        "--waiting-on",
        "agent",
        "--pin",
        &format!("main@{pinned}"),
    ]);

    // While both branches stay put, both pins hold and the quiet entry is offered overnight.
    assert_verdict(&fx.validity(&window), "valid", None);
    assert_verdict(&fx.validity(&queued), "valid", None);
    assert_eq!(fx.quiet(&["--overnight"]), [window.as_str()]);
    assert_eq!(fx.quiet(&["--valid-only"]), [window.as_str()]);
    assert!(fx.quiet(&["--stale"]).is_empty());

    fx.advance();
    fx.git(&["branch", "-f", "topic", "HEAD"]);
    let moved = fx.head();

    // Every reader reports the same invalidation.
    let quiet = fx.json(&["quiet"]);
    let listed = &row(&quiet, &window)["park"]["validity"];
    assert_verdict(listed, "invalidated", Some("ref_moved"));
    assert_eq!(listed["checks"][0]["observed_commit"], moved.as_str());
    for id in [&window, &queued] {
        let show = fx.json(&["show", id, "--no-fetch"]);
        assert_verdict(&show["park"]["validity"], "invalidated", Some("ref_moved"));
    }
    let list = fx.json(&["list", "--actions"]);
    for id in [&window, &queued] {
        assert_verdict(
            &row(&list, id)["park"]["validity"],
            "invalidated",
            Some("ref_moved"),
        );
    }
    let parked = fx.json(&["list", "--parked", "--actions"]);

    // The stale park blocks both ways back in, on `show` and in both listings, and the
    // quiet park's host window evidence carries what was asked for and the verdict.
    let show = fx.json(&["show", &window, "--no-fetch"]);
    for (listing, name) in [(&list, "list"), (&parked, "list --parked")] {
        for id in [&window, &queued] {
            let row = row(listing, id);
            for action in ["pick_up", "resume"] {
                assert!(
                    reason_codes(row, action).contains(&"park_invalidated".to_string()),
                    "{name} {id} {action}: {row}"
                );
            }
        }
    }
    for action in ["pick_up", "resume"] {
        let row = &show;
        assert!(
            reason_codes(row, action).contains(&"park_invalidated".to_string()),
            "show {action}: {row}"
        );
        let condition = row["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|candidate| candidate["action"] == action)
            .unwrap()["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .find(|reason| reason["code"] == "host_condition")
            .unwrap_or_else(|| panic!("no host_condition on {action}: {row}"))["evidence"]
            .clone();
        assert_eq!(condition["validity_status"], "invalidated", "{condition}");
        assert_eq!(condition["conditions"]["host_load"], "idle", "{condition}");
    }
    // The agent park has no window to wait for, so only the pin blocks it.
    let queued_row = row(&list, &queued);
    assert_eq!(
        reason_codes(queued_row, "pick_up"),
        ["park_invalidated"],
        "{queued_row}"
    );

    // Pickers and lanes skip the stale agent park and say why; `quiet` filters by it.
    let lanes = fx.json(&["lanes"]);
    let causes = &lanes["lanes"][0]["causes"];
    assert_eq!(causes["invalidated"], 1, "{lanes}");
    assert!(lanes["lanes"][0]["pick"].is_null(), "{lanes}");
    let next = fx.json(&["next"]);
    assert_ne!(next["next"]["task"]["id"], queued.as_str(), "{next}");
    assert!(warned(&next, &queued), "{next}");
    let ready = fx.json(&["ready"]);
    assert!(!ids(&ready["tasks"]).contains(&queued.as_str()), "{ready}");
    assert!(warned(&ready, &queued), "{ready}");
    assert!(ids(&ready["tasks"]).contains(&other.as_str()), "{ready}");
    assert_eq!(fx.quiet(&["--stale"]), [window.as_str()]);
    assert!(fx.quiet(&["--valid-only"]).is_empty());
    assert!(fx.quiet(&["--overnight"]).is_empty());
    assert_eq!(
        fx.quiet(&[]),
        [window.as_str()],
        "unfiltered quiet flags it"
    );

    // `start` and `edit` refuse until the override, which leaves its note.
    assert_eq!(fx.error(&["start", &queued])["kind"], "park_invalidated");
    assert_eq!(
        fx.error(&["edit", &queued, "--status", "doing"])["kind"],
        "park_invalidated"
    );
    assert_eq!(fx.park_of(&queued)["validity"]["status"], "invalidated");
    fx.json(&[
        "start",
        &queued,
        "--force",
        "--reason",
        "rebasing onto main",
    ]);
    let started = fx.json(&["show", &queued, "--no-fetch"]);
    assert!(started["park"].is_null(), "{started}");
    assert!(
        note_texts(&started)
            .iter()
            .any(|note| note.starts_with("park pin override:")
                && note.ends_with("rebasing onto main")),
        "{:?}",
        note_texts(&started)
    );
}

impl Fixture {
    /// A quiet park written as the store holds it, for a task the store alone knows (or no
    /// task id at all): `pins` is the TOML inline-table list of its pins, and its
    /// conditions are the unattended idle default, so only the pin keeps it from
    /// `--overnight`.
    fn store_only_quiet_park(&self, key: &str, host: &str, pins: &str) -> String {
        format!(
            "[parks.{key:?}]\nowner = \"tester\"\nsession = \"test:park\"\nhost = {host:?}\n\
             worktree = \"/gone\"\nat = \"2026-12-06T00:00:00Z\"\nnext_step = \"run it\"\n\
             waiting_on = \"user\"\nreason = \"quiet\"\nminutes = 30\ntitle = \"Ghost {key}\"\n\
             conditions = {{ presence = \"unattended\", display = \"any\", host_load = \"idle\", \
             host_scope = {{ kind = \"current\" }} }}\n\
             pins = {pins}\n"
        )
    }
}

#[test]
fn stale_quiet_park_frontier_and_store_only_rows() {
    let mut fx = Fixture::new();

    // (a) Under a goal, a stale quiet park stops asking the user for a window. The task's
    // own open decision stays answerable, and the wait is the agent's, not a gap.
    let goal = id_of(fx.json(&["add", "Goal", "--lane", "-p", "0"]));
    let window = id_of(fx.json(&["add", "Window run", "--parent", &goal]));
    let queued = id_of(fx.json(&["add", "Queued run", "--parent", &goal]));
    let pinned = fx.head();
    fx.git(&["branch", "topic"]);
    fx.quiet_park(&window, &["--pin", &format!("topic@{pinned}")]);
    fx.json(&[
        "park",
        &queued,
        "rerun",
        "--waiting-on",
        "agent",
        "--pin",
        &format!("main@{pinned}"),
    ]);
    fx.json(&[
        "decision",
        "open",
        &window,
        "--kind",
        "question",
        "--origin",
        "workflow",
        "--text",
        "Which window suits?",
    ]);
    let frontier = || fx.json(&["tree", &goal, "--deps", "--frontier"]);
    let holding = frontier();
    assert!(
        frontier_kinds(&holding, "actions", &window).contains(&"host_condition".to_string()),
        "while the pin holds the user is asked for the window: {holding}"
    );
    assert!(frontier_kinds(&holding, "actions", &window).contains(&"answer".to_string()));
    assert!(
        frontier_kinds(&holding, "waits", &window).is_empty(),
        "{holding}"
    );

    fx.advance();
    fx.git(&["branch", "-f", "topic", "HEAD"]);
    let stale = frontier();
    assert_eq!(
        frontier_kinds(&stale, "actions", &window),
        ["answer"],
        "no window is asked for, the decision still is: {stale}"
    );
    for id in [&window, &queued] {
        assert_eq!(
            frontier_kinds(&stale, "waits", id),
            ["park_invalidated"],
            "{id}: {stale}"
        );
    }
    for wait in stale["waits"].as_array().unwrap() {
        if wait["kind"] == "park_invalidated" {
            assert_eq!(wait["owner"], "agent", "{wait}");
        }
    }
    assert_eq!(stale["coverage"]["complete"], true, "{stale}");

    // (b) Store-only pinned quiet parks (the task file is absent from every checkout):
    // the read carries their validity, the filters honor it, and a key that is no task id
    // cannot be checked at all.
    let other = fx.sibling("ot");
    let home = fx.env.home.path().to_path_buf();
    let moved = git_in(&home, &other, &["rev-parse", "HEAD"]);
    git_in(&home, &other, &["branch", "steady"]);
    let steady = moved.clone();
    std::fs::write(other.join("README"), "two").unwrap();
    git_in(&home, &other, &["commit", "-qam", "advance ot"]);
    let here = host();
    fx.append_parks(&[
        fx.store_only_quiet_park(
            "pc-0000f1",
            &here,
            &format!("[{{ project = \"ot\", ref = \"main\", commit = \"{moved}\" }}]"),
        ),
        fx.store_only_quiet_park(
            "pc-0000f2",
            &here,
            &format!("[{{ project = \"ot\", ref = \"steady\", commit = \"{steady}\" }}]"),
        ),
        fx.store_only_quiet_park(
            "not-a-task",
            &here,
            &format!("[{{ project = \"ot\", ref = \"main\", commit = \"{moved}\" }}]"),
        ),
    ]);
    let rows = fx.json(&["quiet"]);
    assert_verdict(
        &row(&rows, "pc-0000f1")["park"]["validity"],
        "invalidated",
        Some("ref_moved"),
    );
    assert_verdict(&row(&rows, "pc-0000f2")["park"]["validity"], "valid", None);
    assert_verdict(
        &row(&rows, "not-a-task")["park"]["validity"],
        "unknown",
        Some("repo_unreachable"),
    );
    // `window` is still stale from part (a).
    assert_eq!(
        sorted(fx.quiet(&["--stale"])),
        sorted(vec![window.clone(), "pc-0000f1".to_string()])
    );
    let overnight = fx.quiet(&["--overnight"]);
    assert!(
        overnight.contains(&"pc-0000f2".to_string()),
        "{overnight:?}"
    );
    assert!(
        !overnight.contains(&"pc-0000f1".to_string()),
        "a stale store-only park is not offered overnight: {overnight:?}"
    );
    let valid_only = fx.quiet(&["--valid-only"]);
    assert!(
        !valid_only.contains(&"pc-0000f1".to_string()),
        "{valid_only:?}"
    );
    assert!(
        valid_only.contains(&"pc-0000f2".to_string()),
        "{valid_only:?}"
    );
    let pretty = fx.env.pretty(&fx.dir, &["quiet"]);
    assert!(pretty.contains("[STALE]"), "{pretty}");
}

#[test]
fn path_scoped_pin_history_reverts_merges_and_literal_paths() {
    let fx = Fixture::new();
    fx.write("src/b.rs", "b1");
    fx.write("src/[a].rs", "g1");
    fx.write("docs/x.md", "x1");
    fx.commit_files("more files", &["src", "docs"]);
    let paths_changed = Some("paths_changed");

    // Work that never touched the watched file keeps the pin valid, whether it lands on
    // `main` or comes in by a clean merge of a branch cut before the pin.
    let cut = fx.head();
    fx.git(&["checkout", "-qb", "older-side", &cut]);
    fx.write("docs/x.md", "x-side");
    fx.commit_files("older side work", &["docs"]);
    fx.git(&["checkout", "-q", "main"]);
    fx.advance();
    let unrelated = fx.pin_task("Unrelated work", &format!("main@{}:src/a.rs", fx.head()));
    assert_verdict(&fx.validity(&unrelated), "valid", None);
    fx.write("src/b.rs", "b2");
    let after_b = fx.commit_files("advance b", &["src/b.rs"]);
    let validity = fx.validity(&unrelated);
    assert_verdict(&validity, "valid", None);
    assert_eq!(validity["checks"][0]["observed_commit"], after_b.as_str());
    fx.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "merge older side",
        "older-side",
    ]);
    assert_verdict(&fx.validity(&unrelated), "valid", None);
    assert_eq!(
        fx.validity(&unrelated)["checks"][0]["observed_commit"],
        fx.head().as_str()
    );

    // A direct edit.
    let edit = fx.pin_task("Direct edit", &format!("main@{}:src/a.rs", fx.head()));
    fx.write_source("v3");
    fx.git(&["commit", "-qam", "edit a"]);
    let validity = fx.validity(&edit);
    assert_verdict(&validity, "invalidated", paths_changed);
    assert_eq!(changed_paths(&validity), ["src/a.rs"]);
    assert_eq!(validity["checks"][0]["observed_commit"], fx.head().as_str());

    // Touched and reverted on the mainline.
    let mainline = fx.pin_task("Mainline revert", &format!("main@{}:src/a.rs", fx.head()));
    fx.write_source("tmp");
    fx.git(&["commit", "-qam", "touch a"]);
    fx.write_source("v3");
    fx.git(&["commit", "-qam", "revert a"]);
    let validity = fx.validity(&mainline);
    assert_verdict(&validity, "invalidated", paths_changed);
    assert_eq!(changed_paths(&validity), ["src/a.rs"]);

    // Touched and reverted on a side branch that is then merged.
    let fork = fx.head();
    let side = fx.pin_task("Side revert", &format!("main@{fork}:src/a.rs"));
    fx.git(&["checkout", "-qb", "side", &fork]);
    fx.write_source("tmp");
    fx.git(&["commit", "-qam", "side touch"]);
    fx.write_source("v3");
    fx.git(&["commit", "-qam", "side revert"]);
    fx.git(&["checkout", "-q", "main"]);
    fx.write("src/b.rs", "b3");
    fx.commit_files("main work", &["src/b.rs"]);
    fx.git(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
    let validity = fx.validity(&side);
    assert_verdict(&validity, "invalidated", paths_changed);
    assert_eq!(changed_paths(&validity), ["src/a.rs"]);

    // Two merges: one takes an older unrelated branch's content for the file, the next
    // takes the pinned content back, so the file ends exactly as pinned.
    fx.write_source("older");
    fx.git(&["commit", "-qam", "older a"]);
    let older = fx.head();
    fx.write_source("v3");
    fx.git(&["commit", "-qam", "restore a"]);
    let restored = fx.head();
    let two = fx.pin_task("Two merges", &format!("main@{restored}:src/a.rs"));
    fx.git(&["checkout", "-qb", "take-old", &older]);
    fx.write("docs/old.md", "old");
    fx.commit_files("older side work", &["docs/old.md"]);
    fx.git(&["checkout", "-q", "main"]);
    fx.git(&["checkout", "-qb", "take-new", &restored]);
    fx.write("docs/new.md", "new");
    fx.commit_files("newer side work", &["docs/new.md"]);
    fx.git(&["checkout", "-q", "main"]);
    fx.git(&["merge", "-q", "--no-ff", "--no-commit", "take-old"]);
    fx.git(&["checkout", &older, "--", "src/a.rs"]);
    fx.git(&["commit", "-qm", "merge old, taking its a"]);
    fx.git(&["merge", "-q", "--no-ff", "--no-commit", "take-new"]);
    fx.git(&["checkout", &restored, "--", "src/a.rs"]);
    fx.git(&["commit", "-qm", "merge new, restoring a"]);
    assert_eq!(
        fx.git(&["show", "HEAD:src/a.rs"]),
        "v3",
        "the file ends where the pin saw it"
    );
    let validity = fx.validity(&two);
    assert_verdict(&validity, "invalidated", paths_changed);
    assert_eq!(changed_paths(&validity), ["src/a.rs"]);

    // A watched path with glob metacharacters is a literal name.
    let literal = fx.pin_task("Literal path", &format!("main@{}:src/[a].rs", fx.head()));
    fx.write_source("v4");
    fx.git(&["commit", "-qam", "edit a only"]);
    assert_verdict(&fx.validity(&literal), "valid", None);
    fx.write("src/[a].rs", "g2");
    fx.commit_files("edit [a]", &["src/[a].rs"]);
    let validity = fx.validity(&literal);
    assert_verdict(&validity, "invalidated", paths_changed);
    assert_eq!(changed_paths(&validity), ["src/[a].rs"]);

    // A force-reset onto history that no longer contains the pinned commit.
    let doomed = fx.pin_task("Doomed base", &format!("main@{}:src/a.rs", fx.head()));
    fx.git(&["checkout", "-qb", "alt", "HEAD~1"]);
    fx.write("docs/x.md", "x-alt");
    fx.commit_files("alternate history", &["docs"]);
    fx.git(&["checkout", "-q", "main"]);
    fx.git(&["reset", "-q", "--hard", "alt"]);
    assert_verdict(
        &fx.validity(&doomed),
        "invalidated",
        Some("history_diverged"),
    );
}

#[test]
fn repo_identity_dangling_ref_later_error_and_cross_project() {
    let mut fx = Fixture::new();
    let home = fx.env.home.path().to_path_buf();
    let head = fx.head();
    let unreachable = Some("repo_unreachable");
    let check_failed = Some("check_failed");

    // A removed worktree whose path is recreated as a plain directory inside the enclosing
    // repository is not that worktree, so the enclosing repository's `main` is never read.
    let worktree = fx.dir.join("wt");
    fx.git(&[
        "worktree",
        "add",
        "-q",
        "-b",
        "wt-branch",
        worktree.to_str().unwrap(),
    ]);
    let gone = fx.add("Worktree gone");
    fx.append_parks(&[format!(
        "[parks.\"{gone}\"]\nowner = \"tester\"\nsession = \"test:park\"\nhost = {:?}\n\
         worktree = {:?}\nat = \"2026-12-06T00:00:00Z\"\nnext_step = \"rerun\"\n\
         waiting_on = \"agent\"\ntitle = \"Gone\"\n\
         pins = [{{ ref = \"main\", commit = \"{head}\" }}]\n",
        host(),
        worktree.display().to_string()
    )]);
    assert_verdict(&fx.validity(&gone), "valid", None);
    fx.git(&["worktree", "remove", "--force", worktree.to_str().unwrap()]);
    std::fs::create_dir(&worktree).unwrap();
    assert_verdict(&fx.validity(&gone), "unknown", unreachable);

    // Another project's pin resolves through the registry; a corrupt HEAD there fails at
    // the checkout-root check, and a moved ref is a verdict once it reads again.
    let other = fx.sibling("ot");
    let other_head = git_in(&home, &other, &["rev-parse", "HEAD"]);
    let cross = fx.pin_task("Cross-project", &format!("ot:main@{other_head}"));
    assert_eq!(fx.park_of(&cross)["pins"][0]["project"], "ot");
    assert_verdict(&fx.validity(&cross), "valid", None);
    std::fs::write(other.join(".git/HEAD"), "garbage\n").unwrap();
    assert_verdict(&fx.validity(&cross), "unknown", unreachable);
    std::fs::write(other.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    assert_verdict(&fx.validity(&cross), "valid", None);
    std::fs::write(other.join("README"), "two").unwrap();
    git_in(&home, &other, &["commit", "-qam", "advance ot"]);
    let validity = fx.validity(&cross);
    assert_verdict(&validity, "invalidated", Some("ref_moved"));
    assert_eq!(
        validity["checks"][0]["observed_commit"],
        git_in(&home, &other, &["rev-parse", "HEAD"]).as_str()
    );
    assert_eq!(validity["checks"][0]["project"], "ot");

    // A park from another host cannot be checked here.
    let elsewhere = fx.add("Parked elsewhere");
    fx.append_parks(&[format!(
        "[parks.\"{elsewhere}\"]\nowner = \"tester\"\nsession = \"test:park\"\nhost = \"alpha\"\n\
         worktree = {:?}\nat = \"2026-12-06T00:00:00Z\"\nnext_step = \"rerun\"\n\
         waiting_on = \"agent\"\ntitle = \"Elsewhere\"\n\
         pins = [{{ ref = \"main\", commit = \"{head}\" }}]\n",
        fx.dir.display().to_string()
    )]);
    assert_verdict(&fx.validity(&elsewhere), "unknown", Some("other_host"));

    // A branch deleted after the pin is a confirmed missing ref.
    fx.git(&["branch", "topic"]);
    let absent = fx.pin_task("Absent ref", &format!("topic@{head}"));
    assert_verdict(&fx.validity(&absent), "valid", None);
    fx.git(&["branch", "-D", "topic"]);
    assert_verdict(&fx.validity(&absent), "invalidated", Some("ref_missing"));

    // A branch ref that names an object the repository lacks is unreadable, not missing:
    // it only warns, and `start` goes ahead.
    fx.git(&["branch", "dangling"]);
    let dangling = fx.pin_task("Dangling ref", &format!("dangling@{head}"));
    std::fs::write(
        fx.dir.join(".git/refs/heads/dangling"),
        "0123456789abcdef0123456789abcdef01234567\n",
    )
    .unwrap();
    assert_verdict(&fx.validity(&dangling), "unknown", check_failed);

    // A later Git failure in a checkout that was verified is unknown too, with the observed
    // tip kept when it was read, and it heals when Git does.
    let shim = fx.install_git_shim();
    let exact = fx.pin_task("Exact pin", &format!("main@{head}"));
    let watched = fx.pin_task("Watched path", &format!("main@{head}:src/a.rs"));
    fx.advance();
    let tip = fx.head();
    for (needles, observed) in [
        (&["^{commit}"][..], None),
        (&["merge-base"][..], Some(tip.as_str())),
        (&["log"][..], Some(tip.as_str())),
    ] {
        shim.inject(needles);
        let validity = fx.validity(&watched);
        assert_verdict(&validity, "unknown", check_failed);
        assert_eq!(
            validity["checks"][0]["observed_commit"],
            observed.map_or(Value::Null, Value::from),
            "{needles:?}: {validity}"
        );
    }
    shim.inject(&["^{commit}"]);
    assert_verdict(&fx.validity(&exact), "unknown", check_failed);
    shim.heal();
    assert_verdict(&fx.validity(&exact), "invalidated", Some("ref_moved"));
    assert_verdict(&fx.validity(&watched), "invalidated", Some("paths_changed"));

    // None of the unknowns refuses `start`; each warns and starts.
    for (id, reason) in [(&dangling, "check_failed"), (&elsewhere, "other_host")] {
        let started = fx.json(&["start", id]);
        assert!(
            warned(&started, id) && warned(&started, reason),
            "{started}"
        );
        assert_eq!(
            fx.json(&["show", id, "--no-fetch"])["task"]["status"],
            "doing"
        );
    }
}

#[test]
fn linked_project_local_pin_resolves_code_checkout() {
    let env = TestEnv::new();
    let home = env.home.path().to_path_buf();
    let holder = tempfile::tempdir().unwrap();
    let base = holder.path().canonicalize().unwrap();
    let git = |dir: &Path, args: &[&str]| {
        let mut full = vec!["-c", "init.defaultBranch=main"];
        full.extend_from_slice(args);
        git_in(&home, dir, &full)
    };
    // The records overlay is a repository of its own, with a `main` of its own.
    let overlay = base.join("overlay");
    std::fs::create_dir_all(&overlay).unwrap();
    git(&overlay, &["init", "-q"]);
    git_fixture::assert_repo(&home, &overlay);
    // The code checkout the overlay's project is linked to.
    let code = base.join("code");
    std::fs::create_dir_all(&code).unwrap();
    git(&code, &["init", "-q"]);
    git_fixture::assert_repo(&home, &code);
    std::fs::write(code.join("README"), "code one").unwrap();
    git(&code, &["add", "README"]);
    git(&code, &["commit", "-qm", "code seed"]);
    let nexc = overlay.join("nexc");
    std::fs::create_dir_all(&nexc).unwrap();
    env.json(&nexc, &["init", "--prefix", "nexc"]);
    let config = nexc.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[checkout]\npath = \"../../code\"\n");
    std::fs::write(&config, text).unwrap();
    let nexc = nexc.canonicalize().unwrap();
    std::fs::write(overlay.join("README"), "overlay").unwrap();
    git(&overlay, &["add", "-A"]);
    git(&overlay, &["commit", "-qm", "overlay seed"]);
    let id = id_of(env.json(&nexc, &["add", "Linked run", "--status", "todo"]));
    let code_head = git(&code, &["rev-parse", "HEAD"]);
    let overlay_head = git(&overlay, &["rev-parse", "HEAD"]);
    assert_ne!(code_head, overlay_head);

    // Parked by full id from a directory that is no part of either tree: the pin is checked
    // against the code checkout when written, and the stored pin names the code commit.
    env.json(
        &home,
        &[
            "park",
            &id,
            "wait for the base",
            "--waiting-on",
            "agent",
            "--pin",
            &format!("main@{code_head}"),
        ],
    );
    let validity_from = |dir: &Path| {
        let show = env.json(dir, &["show", &id, "--no-fetch"]);
        assert_eq!(show["park"]["pins"][0]["commit"], code_head.as_str());
        show["park"]["validity"].clone()
    };
    for dir in [&nexc, &code, &home] {
        assert_verdict(&validity_from(dir), "valid", None);
    }

    // And at read time: the code checkout's `main` moving is what invalidates it.
    std::fs::write(code.join("README"), "code two").unwrap();
    git(&code, &["commit", "-qam", "code advance"]);
    let moved = git(&code, &["rev-parse", "HEAD"]);
    for dir in [&nexc, &code, &home] {
        let validity = validity_from(dir);
        assert_verdict(&validity, "invalidated", Some("ref_moved"));
        assert_eq!(validity["checks"][0]["observed_commit"], moved.as_str());
    }
    // The overlay's own commits are no part of it.
    std::fs::write(overlay.join("README"), "overlay two").unwrap();
    git(&overlay, &["commit", "-qam", "overlay advance"]);
    assert_verdict(&validity_from(&nexc), "invalidated", Some("ref_moved"));
}

#[test]
fn legacy_claim_store_unrelated_save_preserves_headless() {
    let fx = Fixture::new();
    let headless = fx.add("Headless run");
    let idle = fx.add("Idle run");
    let unrelated = fx.add("Unrelated work");
    let legacy = |id: &str, needs: &str| {
        format!(
            "[parks.\"{id}\"]\nowner = \"tester\"\nsession = \"test:park\"\nhost = \"alpha\"\n\
             worktree = {:?}\nat = \"2026-12-06T00:00:00Z\"\nnext_step = \"run it\"\n\
             waiting_on = \"user\"\nreason = \"quiet\"\nneeds = \"{needs}\"\nminutes = 20\n\
             title = \"Legacy {needs}\"\n",
            fx.dir.display().to_string()
        )
    };
    fx.append_parks(&[legacy(&headless, "headless"), legacy(&idle, "idle")]);
    let conditions = |id: &str| fx.park_of(id)["conditions"].clone();
    assert_eq!(conditions(&headless)["display"], "tty");

    // A mutation of another task in the same prefix rewrites the whole store.
    fx.json(&["park", &unrelated, "later", "--waiting-on", "agent"]);
    let store = std::fs::read_to_string(fx.env.claim_store("pc")).unwrap();
    assert!(!store.contains("needs"), "{store}");
    for id in [&headless, &idle, &unrelated] {
        assert!(store.contains(id.as_str()), "{id} kept: {store}");
    }
    let park = fx.park_of(&headless);
    assert!(park.get("needs").is_none(), "{park}");
    assert_eq!(park["conditions"]["display"], "tty", "{park}");
    assert_eq!(park["conditions"]["host_load"], "idle", "{park}");
    let park = fx.park_of(&idle);
    assert_eq!(park["conditions"]["display"], "any", "{park}");
    assert_eq!(park["conditions"]["host_load"], "idle", "{park}");
    assert_eq!(fx.quiet(&["--require", "tty"]), [headless.as_str()]);
    assert_eq!(
        sorted(fx.quiet(&["--require", "idle"])),
        sorted(vec![headless.clone(), idle.clone()])
    );

    // A second unrelated write (a claim) leaves them as they are.
    fx.json(&["start", &unrelated]);
    assert_eq!(fx.park_of(&headless)["conditions"]["display"], "tty");
    assert_eq!(fx.quiet(&["--require", "tty"]), [headless.as_str()]);
}

#[test]
fn shared_checkout_ref_two_park_subprocess_budget() {
    let fx = Fixture::new();
    let first = fx.add("First run");
    let second = fx.add("Second run");
    let shim = fx.install_git_shim();
    let reads: [&[&str]; 3] = [
        &["quiet"],
        &["list", "--parked", "--actions"],
        &["list", "--actions"],
    ];

    // Parks without pins never ask Git about a pin.
    fx.quiet_park(&first, &[]);
    fx.quiet_park(&second, &[]);
    for args in reads {
        shim.clear();
        let listing = fx.json(args);
        assert!(
            row(&listing, &first)["park"].get("validity").is_none(),
            "{args:?}: {listing}"
        );
        assert_eq!(shim.calls(), Vec::<String>::new(), "{args:?}");
    }

    // Two parks pinning one checkout and one ref cost one checkout-root check and one ref
    // lookup between them, whichever read lists them, and stay two once the ref has moved.
    let pinned = fx.head();
    fx.seed_parks(
        &pinned,
        &[
            (first.as_str(), "user", &host()),
            (second.as_str(), "user", &host()),
        ],
    );
    let two = vec![
        "rev-parse --show-toplevel".to_string(),
        "rev-parse --verify --quiet main^{commit}".to_string(),
    ];
    for state in ["valid", "invalidated"] {
        if state == "invalidated" {
            fx.advance();
        }
        for args in reads {
            shim.clear();
            let listing = fx.json(args);
            for id in [&first, &second] {
                assert_eq!(
                    row(&listing, id)["park"]["validity"]["status"],
                    state,
                    "{args:?}: {listing}"
                );
            }
            assert_eq!(shim.calls(), two, "{state} {args:?}");
        }
    }
}

// Detached projects share an isolated records directory. All holds here are disposable.
fn detached(env: &TestEnv, prefix: &str) -> PathBuf {
    let home = env.home.path();
    let dir = home.join(prefix);
    let records = home.join("records");
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir_all(&records).unwrap();
    git_in(home, &dir, &["init", "-q", "-b", "main"]);
    git_fixture::assert_repo(home, &dir);
    git_in(home, &dir, &["commit", "--allow-empty", "-qm", "base"]);
    env.json(
        &dir,
        &[
            "init",
            "--prefix",
            prefix,
            "--records",
            records.to_str().unwrap(),
        ],
    );
    dir
}

impl Fixture {
    fn detached() -> Self {
        let env = TestEnv::new();
        let dir = detached(&env, "pc");
        Self { env, dir }
    }

    fn hold(&self, run: &str, project: &Path) -> String {
        let id = id_of(self.env.json(
            project,
            &[
                "add",
                "Hold local main",
                "--related",
                run,
                "--tag",
                "merge-hold",
            ],
        ));
        self.env
            .json(project, &["block", &id, "Wait for the last read"]);
        id
    }

    fn refuse_pin(&self, run: &str, pins: &[&str], quiet: bool) {
        let task = self
            .env
            .home
            .path()
            .join(format!("records/pc/tasks/{run}.md"));
        let store = self.env.claim_store("pc");
        let snapshot = || {
            (
                std::fs::read(&task).unwrap(),
                std::fs::read(&store).unwrap(),
            )
        };
        let before = snapshot();
        let mut args = vec!["park", run, "replace it"];
        if quiet {
            args.extend(["--reason", "quiet", "--minutes", "5"]);
        }
        for pin in pins {
            args.extend(["--pin", pin]);
        }
        let err = self.error(&args);
        assert_eq!(err["kind"], "validation", "{err}");
        assert!(err["detail"].as_str().unwrap().contains("--pin"), "{err}");
        assert_eq!(before, snapshot(), "{args:?}");
    }
}

#[test]
fn quiet_main_requires_the_right_hold_before_writing() {
    let fx = Fixture::detached();
    let run = fx.add("Read live main");
    let head = fx.head();
    fx.git(&["branch", "topic"]);
    fx.git(&["symbolic-ref", "refs/heads/alias", "refs/heads/main"]);
    let topic = format!("topic@{head}");
    let pin = format!("main@{head}");
    let hold = fx.hold(&run, &fx.dir);
    let other = fx.add("Another job");
    let unrelated = fx.hold(&other, &fx.dir);
    let untagged = id_of(fx.json(&["add", "Missing tag", "--related", &run]));
    fx.json(&["block", &untagged]);
    let open = id_of(fx.json(&[
        "add",
        "Not blocked",
        "--tag",
        "merge-hold",
        "--related",
        &run,
    ]));
    let closed = fx.hold(&run, &fx.dir);
    fx.json(&["done", &closed, "Released"]);
    detached(&fx.env, "ot");
    let moved = fx.hold(&run, &fx.dir);
    fx.json(&["move", &moved, "--to", "ot"]);
    let broken = fx.hold(&run, &fx.dir);
    let record = fx
        .env
        .home
        .path()
        .join(format!("records/pc/tasks/{broken}.md"));
    let good = std::fs::read(&record).unwrap();
    let held = format!("{pin}+hold={hold}");
    fx.json(&["start", &run]);
    for repark in [false, true] {
        if repark {
            fx.quiet_park(&run, &["--pin", &topic]);
        }
        for bad in [
            &run,
            &unrelated,
            &moved,
            &untagged,
            &open,
            &closed,
            "pc-000000",
            "ot-123456",
            "bad",
            "",
            "pc-123",
            "pc-123456+hold=pc-123456",
        ] {
            fx.refuse_pin(&run, &[&topic, &format!("{pin}+hold={bad}")], true);
        }
        for bad in [
            &pin,
            &format!("refs/heads/main@{head}"),
            &format!("{held}:src"),
            &format!("{topic}+hold={hold}"),
        ] {
            fx.refuse_pin(&run, &[bad], true);
        }
        fx.refuse_pin(&run, &[&held], false);
        fx.refuse_pin(
            &run,
            &[&held, &format!("pc:refs/heads/main@{head}:src")],
            true,
        );
        for name in [
            "HEAD",
            "alias",
            "refs/heads/alias",
            "main^0",
            "main~0",
            "main^{}",
        ] {
            fx.refuse_pin(&run, &[&format!("{name}@{head}")], true);
        }
        std::fs::write(&record, b"invalid record").unwrap();
        fx.refuse_pin(&run, &[&format!("{pin}+hold={broken}")], true);
        std::fs::write(&record, &good).unwrap();
    }
    fx.git(&["tag", "main"]);
    fx.refuse_pin(&run, &[&held], true);
    fx.quiet_park(
        &run,
        &[
            "--pin",
            &format!("refs/tags/main@{head}"),
            "--pin",
            &format!("refs/heads/main@{head}:src/+hold=literal"),
        ],
    );
    assert_eq!(fx.park_of(&run)["pins"][1]["paths"][0], "src/+hold=literal");
}

#[test]
fn held_main_round_trip_release_and_foreign_target() {
    let fx = Fixture::detached();
    let run = fx.add("Measure live input");
    let hold = fx.hold(&run, &fx.dir);
    let head = fx.head();
    let pin = format!("main@{}+hold={hold}", &head[..8]);
    fx.quiet_park(&run, &["--pin", &pin]);
    fx.json(&["start", &fx.add("Unrelated write")]);
    let park = fx.park_of(&run);
    assert_eq!(park["pins"][0]["hold"], hold);
    assert_eq!(park["pins"][0]["commit"], head);
    assert_eq!(park["next_step"], "run it");
    assert_eq!(
        row(&fx.json(&["quiet"]), &run)["park"]["pins"],
        park["pins"]
    );
    assert!(
        note_texts(&fx.json(&["show", &run]))
            .iter()
            .any(|n| n.contains(&pin))
    );
    for stale in [false, true] {
        if stale {
            fx.git(&["commit", "--allow-empty", "-qm", "drift"]);
        }
        for args in [&["quiet"][..], &["show", &run]] {
            let pretty = fx.env.pretty(&fx.dir, args);
            assert!(pretty.contains(&hold), "{pretty}");
        }
    }
    fx.refuse_pin(&run, &[&pin], true);
    let foreign = detached(&fx.env, "ot");
    let other = fx.hold(&run, &foreign);
    let target = git_in(fx.env.home.path(), &foreign, &["rev-parse", "HEAD"]);
    let base = format!("ot:refs/heads/main@{target}");
    fx.refuse_pin(&run, &[&format!("{base}+hold={hold}")], true);
    let held = format!("{base}+hold={other}");
    fx.quiet_park(&run, &["--pin", &held]);
    assert_eq!(fx.park_of(&run)["pins"][0]["hold"], other);
    fx.env.json(&foreign, &["done", &other, "Released"]);
    assert_eq!(fx.park_of(&run)["validity"]["status"], "valid");
    fx.refuse_pin(&run, &[&held], true);
}

#[test]
fn prime_keeps_open_hold_warnings_when_bounded() {
    let fx = Fixture::detached();
    let job = fx.add("Run");
    let first = fx.hold(&job, &fx.dir);
    let second = fx.hold(&job, &fx.dir);
    let foreign = detached(&fx.env, "ot");
    for n in 0..7 {
        fx.add(&format!("Ready item {n}"));
    }
    for args in [&["prime"][..], &["prime", "--summary"]] {
        let prime = fx.json(args);
        for id in [&first, &second] {
            assert!(
                prime["warnings"].as_array().unwrap().iter().any(|w| {
                    let text = w.as_str().unwrap();
                    text.contains(id) && text.contains("Hold local main")
                }),
                "{id}"
            );
            if !args.contains(&"--summary") {
                let pretty = fx
                    .env
                    .cmd(&fx.dir)
                    .arg("--pretty")
                    .args(args)
                    .output()
                    .unwrap();
                assert!(pretty.status.success());
                assert!(String::from_utf8_lossy(&pretty.stderr).contains(id));
            }
            assert!(!warned(&fx.env.json(&foreign, args), id));
        }
    }
    fx.json(&["done", &first, "Released"]);
    let after = fx.json(&["prime", "--summary"]);
    assert!(!warned(&after, &first));
    assert!(warned(&after, &second));
}

#[test]
fn exact_quiet_main_refuses_in_tree_records() {
    let fx = Fixture::new();
    let run = fx.add("Live read");
    let hold = fx.hold(&run, &fx.dir);
    let error = fx.error(&[
        "park",
        &run,
        "next",
        "--reason",
        "quiet",
        "--minutes",
        "5",
        "--pin",
        &format!("main@{}+hold={hold}", fx.head()),
    ]);
    assert!(
        error["detail"].as_str().unwrap().contains("detached"),
        "{error}"
    );
    assert!(fx.park_of(&run).is_null());
}
