//! A quiet job's declaration at the commands that write and read it: `park --declaration`
//! refuses a malformed file by field, the binding outlives `start`, and `quiet-check` and
//! `quiet` answer the same rows. `fixtures/quiet_job/` holds the example documents, which
//! the window's other tools copy: valid and invalid declarations, and the answer for each
//! state of each row, parked and claimed.

mod common;

use common::{TestEnv, git_fixture, id_of};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

const SESSION: &str = "test:preparer";
const DECISION: &str = "00000000-0000-4000-8000-000000000001";
const OTHER_DECISION: &str = "00000000-0000-4000-8000-000000000002";
const THIRD_DECISION: &str = "00000000-0000-4000-8000-000000000003";
/// The commit, file and decision the example documents name.
const EXAMPLE_COMMIT: &str = "1111111111111111111111111111111111111111";
const TABLES: &str = "tables";
const PLAN: &str = "the approved plan";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/quiet_job")
}

fn sha256(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// A project that is also a Git checkout, with the files the example documents name.
struct Fixture {
    env: TestEnv,
    dir: PathBuf,
    id: String,
    commit: String,
}

impl Fixture {
    fn new() -> Fixture {
        let mut env = TestEnv::new();
        let dir = env.init("qj");
        let mut fixture = Fixture {
            env,
            dir,
            id: String::new(),
            commit: String::new(),
        };
        fixture.git(&["init", "-q", "-b", "main"]);
        git_fixture::assert_repo(fixture.env.home.path(), &fixture.dir);
        fixture.write("tables.txt", TABLES);
        fixture.write("small.txt", TABLES);
        fixture.write("plan.md", PLAN);
        fixture.git(&["add", "tables.txt", "small.txt", "plan.md"]);
        fixture.git(&["commit", "-qm", "seed"]);
        fixture.commit = fixture.git(&["rev-parse", "HEAD"]);
        fixture.id = id_of(fixture.json(&["add", "Queued run", "--status", "todo"]));
        fixture
    }

    /// A project in a subdirectory of the repository, as records shared by projects are.
    fn nested() -> Fixture {
        let outer = Fixture::new();
        let dir = outer.dir.join("sub");
        std::fs::create_dir(&dir).unwrap();
        outer.env.json(&dir, &["init", "--prefix", "sub"]);
        let id = id_of(
            outer
                .env
                .json(&dir, &["add", "Queued run", "--status", "todo"]),
        );
        Fixture { dir, id, ..outer }
    }

    /// A project whose records are in another repository than its code.
    fn detached() -> Fixture {
        let mut fixture = Fixture::new();
        let home = fixture.env.home.path().canonicalize().unwrap();
        let (code, records) = (home.join("code"), home.join("records"));
        let root = records.to_str().unwrap();
        fixture.git(&["init", "-q", "-b", "main", root]);
        git_fixture::assert_repo(&home, &records);
        fixture.git(&["-C", root, "commit", "-q", "--allow-empty", "-m", "seed"]);
        fixture.git(&["clone", "-q", ".", code.to_str().unwrap()]);
        fixture.dir = code;
        fixture.json(&["init", "--prefix", "dt", "--records", root]);
        fixture.id = id_of(fixture.json(&["add", "Queued run", "--status", "todo"]));
        fixture
    }

    /// `sm`, a submodule holding one file, `a`.
    fn submodule(&mut self) {
        self.submodule_at("sm");
    }

    fn submodule_at(&mut self, path: &str) {
        let library = self.env.home.path().canonicalize().unwrap().join("library");
        let shown = library.to_str().unwrap();
        self.git(&["init", "-q", "-b", "main", shown]);
        git_fixture::assert_repo(self.env.home.path(), &library);
        std::fs::write(library.join("a"), "one").unwrap();
        self.git(&["-C", shown, "add", "a"]);
        self.git(&["-C", shown, "commit", "-qm", "seed"]);
        let local = ["-c", "protocol.file.allow=always", "submodule", "--quiet"];
        self.git(&[&local[..], &["add", shown, path]].concat());
        self.git(&["commit", "-qm", "submodule"]);
        self.commit = self.git(&["rev-parse", "HEAD"]);
    }

    /// The approval rows of `text` once parked.
    fn approvals_of(&self, text: &str) -> Vec<String> {
        self.park(text);
        states(&self.check(), "approval")
    }

    /// The job's directory moved to a new worktree of the project.
    fn worktree(&self) -> PathBuf {
        let path = self.env.home.path().canonicalize().unwrap().join("wt");
        let shown = path.display().to_string();
        self.git(&["worktree", "add", "-q", "-b", "job", &shown]);
        path
    }

    fn in_directory(&self, text: &str, dir: &Path) -> String {
        let own = format!("cwd = {:?}", self.dir);
        assert!(text.contains(&own));
        text.replace(&own, &format!("cwd = {dir:?}"))
    }

    fn git(&self, args: &[&str]) -> String {
        let out = git_fixture::command(self.env.home.path(), &self.dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.dir.join(name), text).unwrap();
    }

    fn advance(&self) {
        self.write("tables.txt", "later tables");
        self.git(&["commit", "-qam", "advance"]);
    }

    fn json(&self, args: &[&str]) -> Value {
        self.env.json(&self.dir, args)
    }

    /// As `SESSION`, held live by this test's own process.
    fn as_session(&self, args: &[&str]) -> Value {
        let out = self
            .env
            .cmd(&self.dir)
            .env("TASKS_SESSION", SESSION)
            .env("TASKS_SESSION_PID", std::process::id().to_string())
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "tasks {args:?}: {out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }

    /// An example document, naming this fixture's task, directory and commit.
    fn example(&self, name: &str) -> String {
        std::fs::read_to_string(fixtures().join(name))
            .unwrap()
            .replace("qj-000001", &self.id)
            .replace("/work/project", &self.dir.display().to_string())
            .replace(EXAMPLE_COMMIT, &self.commit)
    }

    fn shareable(&self) -> String {
        self.example("valid/shareable.toml")
    }

    fn file(&self, text: &str) -> String {
        let path = self.env.home.path().join("job.toml");
        std::fs::write(&path, text).unwrap();
        path.display().to_string()
    }

    fn park(&self, text: &str) -> Value {
        self.park_with(text, &[])
    }

    fn park_with(&self, text: &str, extra: &[&str]) -> Value {
        let file = self.file(text);
        let mut args = vec!["park", &self.id, "run it", "--reason", "quiet"];
        args.extend(["--declaration", &file]);
        args.extend(extra);
        self.as_session(&args)
    }

    /// The message of a refused park.
    fn refused(&self, args: &[&str]) -> String {
        let out = self.env.cmd(&self.dir).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "tasks {args:?}: {out:?}");
        let error: Value = serde_json::from_slice(&out.stderr).unwrap();
        error["error"].to_string()
    }

    fn refused_file(&self, text: &str) -> String {
        let file = self.file(text);
        self.refused(&[
            "park",
            &self.id,
            "run it",
            "--reason",
            "quiet",
            "--declaration",
            &file,
        ])
    }

    fn start(&self) {
        self.as_session(&["start", &self.id]);
    }

    fn check(&self) -> Value {
        self.json(&["quiet-check", &self.id])
    }

    fn record(&self) -> PathBuf {
        self.dir.join(format!("tasks/{}.md", self.id))
    }

    fn bound(&self) -> PathBuf {
        PathBuf::from(self.check()["declaration"]["path"].as_str().unwrap())
    }

    fn approve(&self, decision: &str, path: &str, digest: &str) {
        self.json(&[
            "decision",
            "open",
            &self.id,
            "--id",
            decision,
            "--kind",
            "approval",
            "--origin",
            "workflow",
            "--text",
            "Approve this?",
            "--artifact-path",
            path,
            "--artifact-sha256",
            digest,
        ]);
    }

    fn approve_commit(&self, decision: &str, repo: &str, path: &str, commit: &str) {
        let what = [
            "--kind",
            "approval",
            "--origin",
            "workflow",
            "--text",
            "Approve this?",
        ];
        let pin = [
            "--artifact-repo",
            repo,
            "--artifact-path",
            path,
            "--artifact-commit",
            commit,
        ];
        let open = ["decision", "open", &self.id, "--id", decision];
        self.json(&[&open[..], &what[..], &pin[..]].concat());
    }

    fn answer(&self, decision: &str, outcome: &str) {
        self.json(&[
            "decision",
            "answer",
            &self.id,
            decision,
            outcome,
            "for one attempt only",
        ]);
    }

    /// Rewrites this host's claim on the task.
    fn edit_claim(&self, key: &str, value: toml::Value) {
        let path = self.env.claim_store("qj");
        let mut store: toml::Value =
            toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        store["claims"][&self.id]
            .as_table_mut()
            .unwrap()
            .insert(key.into(), value);
        std::fs::write(path, toml::to_string(&store).unwrap()).unwrap();
    }

    /// `value` with everything that differs between runs replaced by the example
    /// documents' own names.
    fn normal(&self, value: &Value) -> Value {
        let mut names = vec![
            (self.dir.display().to_string(), "/work/project".to_string()),
            (self.id.clone(), "qj-000001".into()),
            (self.commit.clone(), EXAMPLE_COMMIT.into()),
            (self.commit[..8].to_string(), EXAMPLE_COMMIT[..8].into()),
            (format!("pid {}", std::process::id()), "pid 4242".into()),
        ];
        let head = self.git(&["rev-parse", "HEAD"]);
        if head != self.commit {
            names.push((head.clone(), "2".repeat(40)));
            names.push((head[..8].to_string(), "2".repeat(8)));
        }
        let bound = &self.check()["declaration"];
        if let (Some(name), Some(digest)) = (bound["name"].as_str(), bound["sha256"].as_str()) {
            names.push((name.to_string(), "quiet-job-abababababab.toml".into()));
            names.push((digest.to_string(), "ab".repeat(32)));
        }
        normalized(value, &names)
    }
}

fn normalized(value: &Value, names: &[(String, String)]) -> Value {
    match value {
        Value::String(text) => names
            .iter()
            .fold(text.clone(), |text, (from, to)| text.replace(from, to))
            .into(),
        Value::Array(items) => items.iter().map(|item| normalized(item, names)).collect(),
        Value::Object(fields) => fields
            .iter()
            .map(|(key, item)| {
                let item = match key.as_str() {
                    "at" | "bound_at" | "answered_at" | "started" | "seen" => {
                        "2026-01-01T00:00:00Z".into()
                    }
                    "host" => "host-a".into(),
                    "pid" => 4242.into(),
                    _ => normalized(item, names),
                };
                (key.clone(), item)
            })
            .collect::<Map<_, _>>()
            .into(),
        other => other.clone(),
    }
}

fn rows<'a>(answer: &'a Value, check: &str) -> Vec<&'a Value> {
    answer["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["check"] == check)
        .collect()
}

/// `status/reason` of every row of one check.
fn states(answer: &Value, check: &str) -> Vec<String> {
    rows(answer, check)
        .iter()
        .map(|row| {
            format!(
                "{}/{}",
                row["status"].as_str().unwrap(),
                row["reason"].as_str().unwrap()
            )
        })
        .collect()
}

fn warned(output: &Value, needle: &str) -> bool {
    output["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning.as_str().unwrap().contains(needle))
}

/// Compares with the committed answer. `TASKS_WRITE_EXAMPLES=1` rewrites it instead, for a
/// deliberate change of the contract.
fn matches_example(name: &str, actual: &Value) {
    let path = fixtures().join("answers").join(name);
    let text = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if std::env::var_os("TASKS_WRITE_EXAMPLES").is_some() {
        std::fs::write(path, text).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, committed, "{}", path.display());
}

/// The rows of one check in every state, as `{state of the task: {reason: row}}`.
struct Examples {
    check: &'static str,
    parked: Map<String, Value>,
    claimed: Map<String, Value>,
}

impl Examples {
    fn new(check: &'static str) -> Examples {
        Examples {
            check,
            parked: Map::new(),
            claimed: Map::new(),
        }
    }

    fn collect(&mut self, fixture: &Fixture, claimed: bool) {
        let answer = fixture.normal(&fixture.check());
        let into = if claimed {
            &mut self.claimed
        } else {
            &mut self.parked
        };
        for row in rows(&answer, self.check) {
            into.entry(row["reason"].as_str().unwrap())
                .or_insert_with(|| row.clone());
        }
    }

    /// The task parked, then the same task claimed.
    fn both(&mut self, fixture: &Fixture) {
        self.collect(fixture, false);
        fixture.start();
        self.collect(fixture, true);
    }

    fn compare(self, parked: &[&str], claimed: &[&str]) {
        fn sorted(names: &[&str]) -> Vec<String> {
            let mut names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
            names.sort();
            names
        }
        assert_eq!(
            self.parked.keys().cloned().collect::<Vec<_>>(),
            sorted(parked)
        );
        assert_eq!(
            self.claimed.keys().cloned().collect::<Vec<_>>(),
            sorted(claimed)
        );
        matches_example(
            &format!("{}.json", self.check),
            &serde_json::json!({ "parked": self.parked, "claimed": self.claimed }),
        );
    }
}

fn examples_in(dir: &str) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(fixtures().join(dir))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    paths
}

#[test]
fn every_invalid_example_is_refused_naming_its_field() {
    let fx = Fixture::new();
    for path in examples_in("invalid") {
        let name = format!("invalid/{}", path.file_name().unwrap().to_str().unwrap());
        let text = fx.example(&name);
        let refused = text
            .lines()
            .next()
            .unwrap()
            .strip_prefix("# refused: ")
            .unwrap();
        let error = fx.refused_file(&text);
        // The error is JSON inside a string comparison, so quote the expectation alike.
        let expected = Value::String(refused.into()).to_string();
        assert!(
            error.contains(expected.trim_matches('"')),
            "{name}: {error}"
        );
    }
    let shown = fx.json(&["show", &fx.id, "--no-fetch"]);
    assert!(shown["park"].is_null(), "a refused park leaves no trace");
    assert!(!shown.to_string().contains("quiet-job"), "{shown}");
    assert!(!fx.dir.join("tasks/files").exists());
}

#[test]
fn every_valid_example_binds_and_answers_pass() {
    for path in examples_in("valid") {
        let name = format!("valid/{}", path.file_name().unwrap().to_str().unwrap());
        let fx = Fixture::new();
        if name.contains("approvals") {
            fx.approve(DECISION, "plan.md", &sha256(PLAN));
            fx.answer(DECISION, "--accept");
        } else if name.contains("approval-by-commit") {
            fx.approve_commit(DECISION, "code", "plan.md", &fx.commit);
            fx.answer(DECISION, "--accept");
        }
        let text = fx.example(&name);
        fx.park(&text);
        let answer = fx.check();
        assert_eq!(answer["declaration"]["sha256"], sha256(&text), "{name}");
        assert_eq!(std::fs::read_to_string(fx.bound()).unwrap(), text);
        for row in answer["rows"].as_array().unwrap() {
            assert!(
                row["status"] == "pass" || row["status"] == "not_applicable",
                "{name}: {row}"
            );
        }
        let declared: toml::Value = toml::from_str(&text).unwrap();
        let minutes: i64 = declared["phase"]
            .as_array()
            .unwrap()
            .iter()
            .map(|phase| phase["expected_minutes"].as_integer().unwrap())
            .sum();
        assert_eq!(answer["park"]["minutes"], minutes, "{name}");
    }
}

#[test]
fn a_ready_job_answers_in_full_parked_and_claimed() {
    let fx = Fixture::new();
    fx.park(&fx.example("valid/exclusive-then-shareable.toml"));
    matches_example("ready-parked.json", &fx.normal(&fx.check()));
    fx.start();
    matches_example("ready-claimed.json", &fx.normal(&fx.check()));
}

#[test]
fn declaration_row_in_each_state() {
    let mut examples = Examples::new("declaration");
    let undeclared = Fixture::new();
    undeclared.json(&[
        "park",
        &undeclared.id,
        "run it",
        "--reason",
        "quiet",
        "--minutes",
        "5",
    ]);
    examples.both(&undeclared);
    let bound = Fixture::new();
    bound.park(&bound.shareable());
    examples.both(&bound);

    let broken: [fn(&Fixture, &Path); 5] = [
        |_, path| std::fs::remove_file(path).unwrap(),
        |_, path| {
            std::fs::remove_file(path).unwrap();
            std::os::unix::fs::symlink("/dev/null", path).unwrap();
        },
        |_, path| std::fs::write(path, "schema = 1\n").unwrap(),
        // The last two rebind by hand what no command would: a record edited elsewhere.
        |fx, path| {
            let later = fx.shareable().replace("quiet-job.v1", "quiet-job.v2");
            rebind(fx, path, &later);
        },
        |fx, path| {
            let other = fx.shareable().replace(&fx.id, "qj-ffffff");
            rebind(fx, path, &other);
        },
    ];
    for damage in broken {
        let fx = Fixture::new();
        fx.park(&fx.shareable());
        damage(&fx, &fx.bound());
        examples.both(&fx);
    }
    let all = [
        "undeclared",
        "bound",
        "attachment_missing",
        "attachment_unreadable",
        "hash_changed",
        "invalid",
        "other_task",
    ];
    examples.compare(&all, &all);
}

/// Puts `text` in the bound attachment and its digest in the binding note.
fn rebind(fx: &Fixture, path: &Path, text: &str) {
    let before = sha256(std::fs::read(path).unwrap());
    std::fs::write(path, text).unwrap();
    let record = std::fs::read_to_string(fx.record()).unwrap();
    assert!(record.contains(&before));
    std::fs::write(fx.record(), record.replace(&before, &sha256(text))).unwrap();
}

/// A shareable job citing one approval of `path` at `digest`.
fn citing(fx: &Fixture, decision: &str, path: &str, digest: &str) -> String {
    format!(
        "{}\n[[approval]]\ndecision = \"{decision}\"\n\
         subject = {{ path = \"{path}\", sha256 = \"{digest}\" }}\n\
         attempts = {{ allowed = 1, used = 0, evidence = \"none yet\" }}\n",
        fx.shareable()
    )
}

#[test]
fn approval_row_in_each_state() {
    let mut examples = Examples::new("approval");
    let plan = sha256(PLAN);
    let with = |prepare: &dyn Fn(&Fixture)| {
        let fx = Fixture::new();
        prepare(&fx);
        fx
    };
    let fixtures = [
        with(&|fx| {
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "job.toml", &sha256(fx.shareable()));
            fx.answer(DECISION, "--accept");
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--accept");
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--accept");
            let minutes = ["--reason", "quiet", "--minutes", "5"];
            fx.json(&[&["park", &fx.id, "run it"], &minutes[..]].concat());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--accept");
            fx.park(&citing(fx, DECISION, "plan.md", &sha256("another plan")));
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--accept");
            fx.park(&citing(fx, DECISION, "plan.md", &plan));
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--accept");
            fx.park(&citing(fx, DECISION, "plan.md", &plan));
            fx.write("plan.md", "a revised plan");
        }),
        with(&|fx| {
            fx.approve(DECISION, "elsewhere.md", &plan);
            fx.answer(DECISION, "--accept");
            fx.park(&citing(fx, DECISION, "elsewhere.md", &plan));
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--decline");
            fx.park(&citing(fx, DECISION, "plan.md", &plan));
        }),
        with(&|fx| {
            fx.approve(DECISION, "job.toml", &sha256(fx.shareable()));
            fx.answer(DECISION, "--decline");
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            fx.answer(DECISION, "--decline");
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.approve(DECISION, "plan.md", &plan);
            let reason = ["--reason", "asked again elsewhere"];
            fx.json(&[&["decision", "withdraw", &fx.id, DECISION], &reason[..]].concat());
            fx.park(&fx.shareable());
        }),
        with(&|fx| {
            fx.park(&citing(fx, OTHER_DECISION, "plan.md", &plan));
        }),
        with(&|fx| {
            for (decision, text) in [
                (DECISION, "an earlier job"),
                (OTHER_DECISION, &fx.shareable()),
            ] {
                fx.approve(decision, "job.toml", &sha256(text));
                fx.answer(decision, "--accept");
            }
            fx.park(&fx.shareable());
        }),
    ];
    for fx in &fixtures {
        examples.both(fx);
    }
    let all = [
        "none",
        "superseded",
        "unanswered",
        "direct",
        "uncited",
        "no_declaration",
        "subject_mismatch",
        "carried",
        "subject_changed",
        "subject_unreadable",
        "cited_not_accepted",
        "declined",
        "declined_other",
        "withdrawn",
        "not_found",
    ];
    examples.compare(&all, &all);
}

type Change<'a> = &'a dyn Fn(&Fixture);

/// A shareable job with one input, `fields` giving its check.
fn needing(fx: &Fixture, fields: &str) -> String {
    format!(
        "{}\n[[input]]\nname = \"tables\"\nwhen = \"both\"\n{fields}\n",
        fx.shareable()
    )
}

#[test]
fn input_row_in_each_state() {
    let mut examples = Examples::new("input");
    let file = |name: &str| {
        format!(
            "file = \"{name}\"\nsha256 = \"{}\"",
            sha256(TABLES.as_bytes())
        )
    };
    let undeclared = Fixture::new();
    let minutes = ["--reason", "quiet", "--minutes", "5"];
    undeclared.json(&[&["park", &undeclared.id, "run it"], &minutes[..]].concat());
    examples.both(&undeclared);
    let none = Fixture::new();
    none.park(&none.shareable());
    examples.both(&none);

    // Each state is reached after the park: the change a later reader has to see.
    let cases: [(&str, Change); 9] = [
        (&file("tables.txt"), &|_| {}),
        (&file("tables.txt"), &|fx| fx.write("tables.txt", "other")),
        (&file("tables.txt"), &|fx| {
            std::fs::remove_file(fx.dir.join("tables.txt")).unwrap();
        }),
        (&file("tables.txt"), &|fx| {
            std::fs::remove_file(fx.dir.join("tables.txt")).unwrap();
            std::fs::create_dir(fx.dir.join("tables.txt")).unwrap();
        }),
        (&file("tables.txt"), &|fx| {
            let locked = std::os::unix::fs::PermissionsExt::from_mode(0o000);
            std::fs::set_permissions(fx.dir.join("tables.txt"), locked).unwrap();
        }),
        (
            &format!("pin = \"HEAD@{EXAMPLE_COMMIT}\""),
            &Fixture::advance,
        ),
        (
            &format!("pin = \"HEAD@{EXAMPLE_COMMIT}:tables.txt\""),
            &Fixture::advance,
        ),
        (&format!("pin = \"zz:main@{EXAMPLE_COMMIT}\""), &|_| {}),
        (&format!("pin = \"HEAD@{EXAMPLE_COMMIT}\""), &|fx| {
            fx.write("tables.txt", "an uncommitted edit");
        }),
    ];
    for (fields, change) in cases {
        let fx = Fixture::new();
        fx.park(&needing(&fx, &fields.replace(EXAMPLE_COMMIT, &fx.commit)));
        change(&fx);
        examples.both(&fx);
    }
    let mut within = Fixture::new();
    within.submodule();
    within.park(&needing(
        &within,
        &format!("pin = \"HEAD@{}:sm/a\"", within.commit),
    ));
    examples.both(&within);
    let elsewhere = Fixture::new();
    let gone = elsewhere.dir.join("gone").display().to_string();
    elsewhere.park(&needing(&elsewhere, &file("tables.txt")).replace(
        &format!("cwd = {:?}", elsewhere.dir),
        &format!("cwd = {gone:?}"),
    ));
    examples.both(&elsewhere);
    let all = [
        "no_declaration",
        "none_declared",
        "valid",
        "digest_changed",
        "missing",
        "not_a_file",
        "unreadable",
        "ref_moved",
        "paths_changed",
        "worktree_changed",
        "path_in_submodule",
        "repo_unreachable",
        "cwd_unreachable",
    ];
    examples.compare(&all, &all);
}

#[test]
fn park_pin_claim_and_decision_rows_in_each_state() {
    let mut pins = Examples::new("park_pin");
    let mut claims = Examples::new("claim");
    let plain = Fixture::new();
    plain.park(&plain.shareable());
    pins.both(&plain);
    claims.collect(&plain, true);
    let released = Fixture::new();
    released.park(&released.shareable());
    claims.collect(&released, false);
    for (key, value) in [
        ("pid_view", toml::Value::String("0:1".into())),
        ("boot_id", toml::Value::String("another-boot".into())),
    ] {
        plain.edit_claim(key, value);
        claims.collect(&plain, true);
    }
    claims.compare(&["free"], &["held", "unverifiable", "stale"]);

    let pinned = Fixture::new();
    pinned.park_with(
        &pinned.shareable(),
        &["--pin", &format!("main@{}:tables.txt", pinned.commit)],
    );
    pins.collect(&pinned, false);
    pinned.advance();
    pins.collect(&pinned, false);
    pinned.git(&["branch", "-m", "trunk"]);
    pins.collect(&pinned, false);
    pins.compare(
        &["none_declared", "valid", "paths_changed", "ref_missing"],
        &["not_parked"],
    );

    let mut decisions = Examples::new("decision");
    let quiet = Fixture::new();
    quiet.park(&quiet.shareable());
    decisions.both(&quiet);
    for kind in ["question", "suggestion"] {
        let fx = Fixture::new();
        let common = ["--origin", "workflow", "--text", "Which tables?"];
        let open = ["decision", "open", &fx.id, "--id", DECISION, "--kind", kind];
        fx.json(&[&open[..], &common[..]].concat());
        fx.park(&fx.shareable());
        decisions.both(&fx);
    }
    let all = ["none_open", "open", "open_suggestion"];
    decisions.compare(&all, &all);
}

#[test]
fn a_binding_survives_start_repark_and_replacement() {
    let fx = Fixture::new();
    let first = fx.shareable();
    fx.park(&first);
    let bound = fx.check()["declaration"].clone();
    assert_eq!(bound["sha256"], sha256(&first));
    let notes = |fx: &Fixture| {
        let shown = fx.json(&["show", &fx.id, "--no-fetch"]);
        let notes = shown["task"]["notes"].as_array().unwrap().iter();
        notes
            .map(|note| note["text"].as_str().unwrap().to_string())
            .filter(|note| note.starts_with("quiet-job: ") || note.starts_with("attached: "))
            .collect::<Vec<_>>()
    };
    let name = bound["name"].as_str().unwrap();
    assert_eq!(
        notes(&fx),
        [
            format!(
                "attached: {name} ({} bytes): quiet job declaration",
                first.len()
            ),
            format!("quiet-job: {name} sha256:{}", sha256(&first)),
        ]
    );

    fx.start();
    let claimed = fx.check();
    assert!(claimed["park"].is_null());
    assert_eq!(claimed["declaration"], bound);

    // A re-park without a file, or with the same one, keeps the binding as it is.
    let park = ["park", &fx.id, "run it", "--reason", "quiet"];
    fx.as_session(&[&park[..], &["--minutes", "7"]].concat());
    assert_eq!(fx.check()["declaration"], bound);
    fx.park(&first);
    assert_eq!(fx.check()["declaration"], bound);
    assert_eq!(notes(&fx).len(), 2);

    let second = first.replace("want = 8", "want = 10");
    fx.park(&second);
    let replaced = fx.check()["declaration"].clone();
    assert_eq!(replaced["sha256"], sha256(&second));
    assert_ne!(replaced["name"], bound["name"]);
    assert_eq!(notes(&fx).len(), 4);

    // Returning to the first file binds it again without a second copy.
    fx.park(&first);
    assert_eq!(fx.check()["declaration"]["sha256"], sha256(&first));
    assert_eq!(notes(&fx).len(), 5);
    assert_eq!(fx.env.check(&fx.dir)["errors"], serde_json::json!([]));
}

#[test]
fn a_committing_project_commits_the_declaration_with_its_record() {
    let fx = Fixture::new();
    let config = fx.dir.join("tasks/.config.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{text}\n[git]\ncommit = true\n")).unwrap();
    fx.git(&["add", "tasks"]);
    fx.git(&["commit", "-qm", "adopt"]);
    let out = fx.park(&fx.shareable());
    assert_eq!(out["warnings"], serde_json::json!([]));
    let name = fx.check()["declaration"]["name"]
        .as_str()
        .unwrap()
        .to_string();
    let committed = fx.git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(
        committed.lines().collect::<Vec<_>>(),
        [
            format!("tasks/files/{}/{name}", fx.id),
            format!("tasks/{}.md", fx.id)
        ]
    );
    assert_eq!(fx.git(&["status", "--porcelain", "tasks"]), "");
}

#[test]
fn a_lost_or_changed_attachment_is_repaired_by_parking_again() {
    let fx = Fixture::new();
    let text = fx.shareable();
    fx.park(&text);
    std::fs::remove_file(fx.bound()).unwrap();
    assert_eq!(
        states(&fx.check(), "declaration"),
        ["fail/attachment_missing"]
    );
    fx.park(&text);
    assert_eq!(states(&fx.check(), "declaration"), ["pass/bound"]);

    std::fs::write(fx.bound(), "other bytes").unwrap();
    assert_eq!(states(&fx.check(), "declaration"), ["fail/hash_changed"]);
    let refused = fx.refused_file(&text);
    assert!(refused.contains("attachment_exists"), "{refused}");
    let name = fx.check()["declaration"]["name"].clone();
    fx.json(&["detach", &fx.id, name.as_str().unwrap(), "changed bytes"]);
    fx.park(&text);
    assert_eq!(states(&fx.check(), "declaration"), ["pass/bound"]);
    assert_eq!(fx.env.check(&fx.dir)["errors"], serde_json::json!([]));
}

#[test]
fn an_approval_of_the_declaration_matches_until_the_file_changes() {
    let fx = Fixture::new();
    let first = fx.shareable();
    fx.park(&first);
    fx.approve(DECISION, "job.toml", &sha256(&first));
    assert_eq!(states(&fx.check(), "approval"), ["unknown/unanswered"]);
    fx.answer(DECISION, "--accept");
    let answer = fx.check();
    let row = rows(&answer, "approval")[0];
    assert_eq!(row["reason"], "direct");
    assert_eq!(row["state"], "accepted");
    assert_eq!(row["answer"], "for one attempt only");
    assert_eq!(row["direct"], true);
    assert_eq!(row["cited"], false);
    assert_eq!(std::fs::read_to_string(fx.bound()).unwrap(), first);

    let out = fx.park(&first.replace("want = 8", "want = 10"));
    assert!(warned(&out, "approval: uncited"), "{out}");
    assert_eq!(states(&fx.check(), "approval"), ["fail/uncited"]);
}

#[test]
fn a_park_warns_about_agent_limits_and_what_already_fails() {
    let fx = Fixture::new();
    fx.write("tables.txt", "not the declared tables");
    let text = needing(
        &fx,
        &format!("file = \"tables.txt\"\nsha256 = \"{}\"", sha256(TABLES)),
    ) + "\n[[phase.fixed]]\nname = \"one-model\"\nwhat = \"only one model runs\"\n\
           kind = \"human\"\nbasis = \"agent\"\n";
    let out = fx.park(&text);
    assert!(
        warned(
            &out,
            "fixed \"one-model\" was written by the preparing agent"
        ),
        "{out}"
    );
    assert!(warned(&out, "input: digest_changed"), "{out}");
    let answer = fx.check();
    assert_eq!(states(&answer, "declaration"), ["pass/bound"]);
    assert_eq!(states(&answer, "input"), ["fail/digest_changed"]);
    assert!(
        answer["declaration"]["warnings"][0]
            .as_str()
            .unwrap()
            .contains("one-model")
    );
}

#[test]
fn a_declared_command_is_left_to_the_caller_and_never_run() {
    let fx = Fixture::new();
    let mark = fx.dir.join("ran");
    fx.park(&needing(
        &fx,
        &format!("command = [\"touch\", {:?}]", mark.display().to_string()),
    ));
    let answer = fx.check();
    assert_eq!(states(&answer, "input"), ["not_applicable/none_declared"]);
    assert_eq!(answer["not_answered"][0]["name"], "tables");
    assert_eq!(answer["not_answered"][0]["reason"], "command");
    fx.json(&["quiet"]);
    assert!(!mark.exists());
}

#[test]
fn a_changed_worktree_is_seen_from_the_declared_directory() {
    let fx = Fixture::new();
    let worktree = fx.worktree();
    let shown = worktree.display().to_string();
    let bind = |watched: &str| {
        let pin = format!("pin = \"HEAD@{}{watched}\"", fx.commit);
        fx.park(&fx.in_directory(&needing(&fx, &pin), &worktree));
        states(&fx.check(), "input")
    };
    // The project's own checkout moving says nothing about the job's.
    fx.advance();
    assert_eq!(bind(""), ["pass/valid"]);

    // An edit counts before it is committed, staged or not, on the watched paths alone.
    std::fs::write(worktree.join("plan.md"), "an edited plan").unwrap();
    assert_eq!(bind(""), ["fail/worktree_changed"]);
    assert_eq!(bind(":tables.txt"), ["pass/valid"]);
    assert_eq!(bind(":plan.md"), ["fail/worktree_changed"]);
    let answer = fx.check();
    assert_eq!(
        rows(&answer, "input")[0]["observed"]["changed_paths"],
        serde_json::json!(["plan.md"])
    );
    fx.git(&["-C", &shown, "add", "plan.md"]);
    assert_eq!(bind(":plan.md"), ["fail/worktree_changed"]);

    fx.git(&["-C", &shown, "commit", "-qm", "later"]);
    assert_eq!(bind(""), ["fail/ref_moved"]);
    fx.git(&["worktree", "remove", "--force", &shown]);
    let answer = fx.check();
    assert_eq!(rows(&answer, "input")[0]["status"], "unknown", "{answer}");
}

#[test]
fn a_check_of_the_worktree_leaves_its_index_alone() {
    // Without the refresh, Git's own diff reads a touched file as an edited one.
    let judged = ["true", "false"].map(|refresh| {
        let fx = Fixture::new();
        fx.git(&["config", "diff.autoRefreshIndex", refresh]);
        let pin = format!("pin = \"HEAD@{}\"", fx.commit);
        fx.park(&needing(&fx, &pin));
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        let plan = std::fs::File::open(fx.dir.join("plan.md")).unwrap();
        plan.set_modified(later).unwrap();
        let index = std::fs::read(fx.dir.join(".git/index")).unwrap();
        let answer = states(&fx.check(), "input").remove(0);
        fx.json(&["quiet"]);
        let kept = std::fs::read(fx.dir.join(".git/index")).unwrap() == index;
        (answer, kept)
    });
    assert_eq!(judged, [0; 2].map(|_| ("pass/valid".to_string(), true)));
}

#[test]
fn a_pin_sees_a_submodule_change_or_says_it_cannot() {
    let mut fx = Fixture::new();
    fx.submodule();
    // Settings that hide a submodule's edits from Git's own commands.
    fx.git(&["config", "diff.ignoreSubmodules", "all"]);
    fx.git(&["config", "submodule.sm.ignore", "all"]);
    let bind = |watched: &str| {
        let pin = format!("pin = \"{watched}\"").replace("COMMIT", &fx.commit);
        fx.park(&needing(&fx, &pin));
        states(&fx.check(), "input")
    };
    assert_eq!(bind("HEAD@COMMIT"), ["pass/valid"]);
    assert_eq!(bind("HEAD@COMMIT:sm"), ["pass/valid"]);
    let hidden = ["unknown/path_in_submodule"];
    assert_eq!(bind("HEAD@COMMIT:sm/a"), hidden);
    assert_eq!(bind("main@COMMIT:plan.md,sm/a"), hidden);
    std::fs::write(fx.dir.join("sm/a"), "two").unwrap();
    assert_eq!(bind("HEAD@COMMIT"), ["fail/worktree_changed"]);
    assert_eq!(bind("HEAD@COMMIT:sm"), ["fail/worktree_changed"]);
    assert_eq!(bind("HEAD@COMMIT:plan.md"), ["pass/valid"]);
}

#[test]
fn a_submodule_beside_a_watched_path_is_not_above_it() {
    let mut fx = Fixture::new();
    std::fs::create_dir_all(fx.dir.join("lib/deep/er")).unwrap();
    fx.write("lib/deep/er/x", "one");
    fx.git(&["add", "lib"]);
    fx.submodule_at("lib/sm");
    let bind = |watched: &str| {
        fx.park(&needing(
            &fx,
            &format!("pin = \"{watched}\"").replace("COMMIT", &fx.commit),
        ));
        states(&fx.check(), "input")
    };
    assert_eq!(bind("main@COMMIT:lib/deep/er/x"), ["pass/valid"]);
    assert_eq!(bind("HEAD@COMMIT:lib/deep/er/x"), ["pass/valid"]);
    let hidden = ["unknown/path_in_submodule"];
    assert_eq!(bind("HEAD@COMMIT:lib/deep/er/x,lib/sm/a"), hidden);
    fx.write("lib/deep/er/x", "two");
    let changed = ["fail/worktree_changed"];
    assert_eq!(bind("HEAD@COMMIT:lib/deep/er/x"), changed);
}

#[test]
fn a_check_of_the_worktree_starts_no_file_watcher() {
    let mut fx = Fixture::new();
    fx.submodule();
    let pin = format!("pin = \"HEAD@{}\"", fx.commit);
    fx.park(&needing(&fx, &pin));
    // A hook stands in for the daemon that `true` would leave running.
    let home = fx.env.home.path().canonicalize().unwrap();
    let (hook, ran) = (home.join("watch"), home.join("watched"));
    std::fs::write(&hook, format!("#!/bin/sh\necho ran >> {ran:?}\n")).unwrap();
    let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&hook, runs).unwrap();
    for at in [".", "sm"] {
        let hook = hook.to_str().unwrap();
        fx.git(&["-C", at, "config", "core.fsmonitor", hook]);
        fx.git(&["-C", at, "status"]);
        assert!(ran.exists(), "Git runs the hook in {at}");
        std::fs::remove_file(&ran).unwrap();
    }
    assert_eq!(states(&fx.check(), "input"), ["pass/valid"]);
    fx.json(&["quiet"]);
    assert!(!ran.exists());
}

/// A shareable job citing an approval of `path` at `commit`.
fn citing_commit(fx: &Fixture, repo: &str, path: &str, commit: &str) -> String {
    format!(
        "{}\n[[approval]]\ndecision = \"{DECISION}\"\n\
         subject = {{ repo = \"{repo}\", path = \"{path}\", commit = \"{commit}\" }}\n\
         attempts = {{ allowed = 1, used = 0, evidence = \"none yet\" }}\n",
        fx.shareable()
    )
}

#[test]
fn an_approval_by_commit_is_carried_until_its_document_changes() {
    let fx = Fixture::new();
    fx.approve_commit(DECISION, "code", "plan.md", &fx.commit);
    fx.answer(DECISION, "--accept");
    fx.park(&citing_commit(&fx, "code", "plan.md", &fx.commit));
    let answer = fx.normal(&fx.check());
    assert_eq!(states(&answer, "approval"), ["pass/carried"]);
    matches_example("carried-by-commit.json", rows(&answer, "approval")[0]);
    fx.write("plan.md", "a revised plan");
    assert_eq!(states(&fx.check(), "approval"), ["fail/subject_changed"]);

    // The commit says which repository holds it, so an unfamiliar label costs nothing.
    let labelled = Fixture::new();
    labelled.approve_commit(DECISION, "someone/project", "plan.md", &labelled.commit);
    labelled.answer(DECISION, "--accept");
    let text = citing_commit(&labelled, "someone/project", "plan.md", &labelled.commit);
    labelled.park(&text);
    assert_eq!(states(&labelled.check(), "approval"), ["pass/carried"]);
    let absent = "f".repeat(40);
    let elsewhere = Fixture::new();
    elsewhere.approve_commit(DECISION, "code", "plan.md", &absent);
    elsewhere.answer(DECISION, "--accept");
    elsewhere.park(&citing_commit(&elsewhere, "code", "plan.md", &absent));
    assert_eq!(
        states(&elsewhere.check(), "approval"),
        ["unknown/subject_unreadable"]
    );
}

#[test]
fn an_approved_document_is_read_where_the_job_runs() {
    for form in FORMS {
        let fx = Fixture::new();
        let worktree = fx.worktree();
        let text = fx.in_directory(&form(&fx), &worktree);
        fx.park(&text);
        // The project's checkout moved on; the job still reads the approved copy.
        fx.write("plan.md", "a later plan");
        assert_eq!(states(&fx.check(), "approval"), ["pass/carried"]);
        fx.write("plan.md", PLAN);
        std::fs::write(worktree.join("plan.md"), "a later plan").unwrap();
        assert_eq!(states(&fx.check(), "approval"), ["fail/subject_changed"]);
        // Where the job's directory has no copy, the project's own is the one approved.
        std::fs::remove_file(worktree.join("plan.md")).unwrap();
        assert_eq!(states(&fx.check(), "approval"), ["pass/carried"]);
    }
}

/// The plan approved and cited at the fixture's commit, in each form a pin takes.
const FORMS: [fn(&Fixture) -> String; 2] = [
    |fx| {
        fx.approve(DECISION, "plan.md", &sha256(PLAN));
        fx.answer(DECISION, "--accept");
        citing(fx, DECISION, "plan.md", &sha256(PLAN))
    },
    |fx| {
        fx.approve_commit(DECISION, "code", "plan.md", &fx.commit);
        fx.answer(DECISION, "--accept");
        citing_commit(fx, "code", "plan.md", &fx.commit)
    },
];

const CHANGED: [&str; 1] = ["fail/subject_changed"];
const UNREADABLE: [&str; 1] = ["unknown/subject_unreadable"];
const CARRIED: [&str; 1] = ["pass/carried"];

/// The approval rows a step gives in each of `FORMS`, so that one form cannot hide the other.
fn in_each_form<const N: usize>(
    judge: impl Fn(fn(&Fixture) -> String) -> [Vec<String>; N],
) -> [[Vec<String>; N]; 2] {
    FORMS.map(judge)
}

#[test]
fn an_older_clone_is_judged_by_its_own_copy() {
    // A shallow clone does not have the history that would show it is the same project.
    for depth in [&[][..], &["--depth", "1"]] {
        let judged = in_each_form(|form| {
            let mut fx = Fixture::new();
            let clone = fx.env.home.path().canonicalize().unwrap().join("clone");
            let shown = clone.to_str().unwrap();
            let source = format!("file://{}", fx.dir.display());
            fx.write("plan.md", "the plan before it");
            fx.git(&["commit", "-qam", "before"]);
            fx.git(&[&["clone", "-q"], depth, &[&source, shown]].concat());
            fx.write("plan.md", PLAN);
            fx.git(&["commit", "-qam", "approved"]);
            fx.commit = fx.git(&["rev-parse", "HEAD"]);
            let behind = fx.approvals_of(&fx.in_directory(&form(&fx), &clone));
            fx.git(&["-C", shown, "fetch", "-q"]);
            let fetched = states(&fx.check(), "approval");
            fx.git(&["-C", shown, "merge", "-q", "--ff-only", "@{u}"]);
            [behind, fetched, states(&fx.check(), "approval")]
        });
        assert_eq!(judged, [[CHANGED, CHANGED, CARRIED]; 2], "{depth:?}");
    }
}

#[test]
fn a_copy_outside_git_is_judged_too() {
    let judged = in_each_form(|form| {
        let fx = Fixture::new();
        let exported = fx.env.home.path().canonicalize().unwrap().join("exported");
        std::fs::create_dir(&exported).unwrap();
        std::fs::write(exported.join("plan.md"), "the plan before it").unwrap();
        let below = exported.join("src/deep");
        std::fs::create_dir_all(&below).unwrap();
        let text = form(&fx);
        let at_top = fx.approvals_of(&fx.in_directory(&text, &exported));
        [at_top, fx.approvals_of(&fx.in_directory(&text, &below))]
    });
    assert_eq!(judged, [[CHANGED; 2]; 2]);
}

#[test]
fn a_row_names_where_it_read_a_copy_outside_the_jobs_directory() {
    let detail = |fx: &Fixture, text: &str| {
        assert_eq!(fx.approvals_of(text), CARRIED);
        rows(&fx.check(), "approval")[0]["detail"].to_string()
    };
    let named = |fx: &Fixture| format!("read from {}", fx.dir.canonicalize().unwrap().display());
    for form in FORMS {
        let fx = Fixture::new();
        let scratch = fx.env.home.path().canonicalize().unwrap().join("scratch");
        // A repository of its own, so that the search ends inside the fixture.
        fx.git(&["init", "-q", scratch.to_str().unwrap()]);
        git_fixture::assert_repo(fx.env.home.path(), &scratch);
        let text = form(&fx);
        let read = detail(&fx, &fx.in_directory(&text, &scratch));
        assert!(read.contains(&named(&fx)), "{read}");
        assert!(!detail(&fx, &text).contains("read from"));
    }

    // A tree whose history was started again reads as another project, a known gap: the row
    // is what shows that its own older copy was not the one compared.
    let fx = Fixture::new();
    let restarted = fx.env.home.path().canonicalize().unwrap().join("restarted");
    let shown = restarted.to_str().unwrap();
    fx.git(&["init", "-q", "-b", "main", shown]);
    git_fixture::assert_repo(fx.env.home.path(), &restarted);
    std::fs::write(restarted.join("plan.md"), "the plan before it").unwrap();
    fx.git(&["-C", shown, "add", "plan.md"]);
    fx.git(&["-C", shown, "commit", "-qm", "again"]);
    let text = fx.in_directory(&FORMS[1](&fx), &restarted);
    assert!(detail(&fx, &text).contains(&named(&fx)));
}

/// The plan as Git stores it, checked out with other bytes: line endings, or a link.
const STORED_OTHERWISE: [fn(&mut Fixture); 2] = [
    |fx| {
        fx.write(".gitattributes", "plan.md text eol=crlf\n");
        fx.write("plan.md", "the approved plan\r\n");
        fx.git(&["add", ".gitattributes", "plan.md"]);
    },
    |fx| {
        fx.write("real.md", PLAN);
        std::fs::remove_file(fx.dir.join("plan.md")).unwrap();
        std::os::unix::fs::symlink("real.md", fx.dir.join("plan.md")).unwrap();
        fx.git(&["add", "real.md", "plan.md"]);
    },
];

#[test]
fn a_file_git_stores_with_other_bytes_is_unchanged_until_edited() {
    let judged = STORED_OTHERWISE.map(|store| {
        let mut fx = Fixture::new();
        store(&mut fx);
        fx.git(&["commit", "-qm", "stored otherwise"]);
        fx.commit = fx.git(&["rev-parse", "HEAD"]);
        let kept = fx.approvals_of(&FORMS[1](&fx));
        // Through the link, this edits the file it leads to.
        fx.write("plan.md", "a later plan");
        [kept, states(&fx.check(), "approval")]
    });
    assert_eq!(judged, [[CARRIED, CHANGED]; 2]);
}

/// The filtered plan as the fixture has it on disk, and as Git stores it.
const FILTERED: &str = "the filtered plan";
const STORED: &str = "THE FILTERED PLAN";

/// The plan under a `clean` filter Git must run, committed while its program is there.
fn filtered() -> Fixture {
    let mut fx = Fixture::new();
    fx.write(".gitattributes", "plan.md filter=upper\n");
    fx.git(&["config", "filter.upper.required", "true"]);
    fx.git(&["config", "filter.upper.clean", "tr a-z A-Z"]);
    fx.write("plan.md", FILTERED);
    fx.git(&["add", ".gitattributes", "plan.md"]);
    fx.git(&["commit", "-qm", "filtered"]);
    fx.commit = fx.git(&["rev-parse", "HEAD"]);
    fx
}

fn lose_filter(fx: &Fixture) {
    fx.git(&["config", "filter.upper.clean", "no-such-program"]);
}

#[test]
fn a_filter_git_cannot_run_leaves_the_answer_unknown() {
    let fx = filtered();
    assert_eq!(fx.approvals_of(&FORMS[1](&fx)), CARRIED);
    lose_filter(&fx);
    assert_eq!(states(&fx.check(), "approval"), UNREADABLE);
}

#[test]
fn a_reason_git_gives_in_several_lines_stays_on_one() {
    let fx = filtered();
    fx.park(&FORMS[1](&fx));
    lose_filter(&fx);
    let detail = rows(&fx.check(), "approval")[0]["detail"].clone();
    let detail = detail.as_str().unwrap();
    assert!(!detail.contains('\n'), "{detail:?}");
    // The first line Git prints says why, and the last names the file.
    for said in ["no-such-program", "clean filter 'upper' failed"] {
        assert!(detail.contains(said), "{detail:?}");
    }
    let table = fx.env.pretty(&fx.dir, &["quiet"]);
    let loose = |line: &str| line.starts_with("error:") || line.starts_with("fatal:");
    assert!(!table.lines().any(loose), "{table}");
}

#[test]
fn a_decline_git_cannot_compare_is_unknown_unless_known_bytes_match() {
    // Accepted by its bytes on disk, declined by commit; then the other way round.
    let on_disk = filtered();
    on_disk.approve(DECISION, "plan.md", &sha256(FILTERED));
    on_disk.answer(DECISION, "--accept");
    on_disk.approve_commit(OTHER_DECISION, "code", "plan.md", &on_disk.commit);
    on_disk.answer(OTHER_DECISION, "--decline");
    on_disk.park(&citing(&on_disk, DECISION, "plan.md", &sha256(FILTERED)));
    let by_commit = filtered();
    let text = FORMS[1](&by_commit);
    by_commit.approve(OTHER_DECISION, "plan.md", &sha256(FILTERED));
    by_commit.answer(OTHER_DECISION, "--decline");
    by_commit.park(&text);
    let judged = [on_disk, by_commit].map(|fx| {
        let before = states(&fx.check(), "approval");
        lose_filter(&fx);
        [before, states(&fx.check(), "approval")]
    });
    let both = ["pass/carried", "fail/declined"];
    let unread = "unknown/subject_unreadable";
    assert_eq!(judged[0], [both, ["pass/carried", unread]]);
    assert_eq!(judged[1], [both, [unread, unread]]);

    // Git holds the declined bytes, so a citation of those needs no filter to match.
    let fx = filtered();
    fx.approve(DECISION, "copy.md", &sha256(STORED));
    fx.answer(DECISION, "--accept");
    fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
    fx.answer(OTHER_DECISION, "--decline");
    fx.write("copy.md", STORED);
    lose_filter(&fx);
    let text = citing(&fx, DECISION, "copy.md", &sha256(STORED));
    assert_eq!(fx.approvals_of(&text), both);

    // A declined file that no place still has leaves nothing to compare.
    let fx = filtered();
    fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
    fx.answer(OTHER_DECISION, "--decline");
    std::fs::remove_file(fx.dir.join("plan.md")).unwrap();
    lose_filter(&fx);
    let other = ["not_applicable/declined_other"];
    assert_eq!(fx.approvals_of(&fx.shareable()), other);
}

/// `text` with what `other` cites added.
fn citing_also(fx: &Fixture, text: &str, other: &str) -> String {
    format!("{text}{}", other.strip_prefix(&fx.shareable()).unwrap())
}

const OTHER: &str = "not_applicable/declined_other";
const DECLINED: &str = "fail/declined";
const UNREAD: &str = "unknown/subject_unreadable";
const HOLDS: &str = "pass/carried";

#[test]
fn a_declined_path_that_holds_no_bytes_now_is_absent() {
    type Replace = fn(&Path);
    let directory: Replace = |path| std::fs::create_dir(path).unwrap();
    let dangling: Replace = |path| std::os::unix::fs::symlink("nowhere", path).unwrap();
    let judged = [directory, dangling].map(|replace| {
        let fx = Fixture::new();
        fx.approve_commit(OTHER_DECISION, "code", "small.txt", &fx.commit);
        fx.answer(OTHER_DECISION, "--decline");
        let path = fx.dir.join("small.txt");
        std::fs::remove_file(&path).unwrap();
        replace(&path);
        fx.approvals_of(&FORMS[1](&fx))
    });
    assert_eq!(judged, [[OTHER, HOLDS]; 2]);
}

/// The filtered plan's fixture with `notes.md`, under the same filter, declined by commit.
fn declining_notes() -> Fixture {
    let mut fx = filtered();
    fx.write(".gitattributes", "notes.md filter=upper\n");
    fx.write("notes.md", FILTERED);
    fx.write("plan.md", PLAN);
    fx.git(&["add", "."]);
    fx.git(&["commit", "-qm", "notes"]);
    fx.commit = fx.git(&["rev-parse", "HEAD"]);
    fx.approve_commit(OTHER_DECISION, "code", "notes.md", &fx.commit);
    fx.answer(OTHER_DECISION, "--decline");
    lose_filter(&fx);
    fx
}

#[test]
fn an_uncompared_decline_counts_only_where_its_bytes_are_the_jobs() {
    // Whatever the filter would say, the plan does not have the declined file's bytes.
    let judged = in_each_form(|form| {
        let fx = declining_notes();
        [fx.approvals_of(&form(&fx))]
    });
    assert_eq!(judged, [[[OTHER, HOLDS]]; 2]);
    // The declined file's own bytes under another name.
    let fx = declining_notes();
    fx.write("plan.md", FILTERED);
    fx.approve(DECISION, "plan.md", &sha256(FILTERED));
    fx.answer(DECISION, "--accept");
    let text = citing(&fx, DECISION, "plan.md", &sha256(FILTERED));
    assert_eq!(fx.approvals_of(&text), [UNREAD, HOLDS]);
    // Those bytes as the declaration itself.
    let fx = declining_notes();
    let text = fx.shareable();
    fx.write("notes.md", &text);
    assert_eq!(fx.approvals_of(&text), [UNREAD]);
    // No bytes were read at all, so any could be the declined ones.
    let fx = declining_notes();
    let locked = std::os::unix::fs::PermissionsExt::from_mode(0o000);
    std::fs::set_permissions(fx.dir.join("notes.md"), locked).unwrap();
    assert_eq!(fx.approvals_of(&FORMS[0](&fx)), [UNREAD, HOLDS]);
}

#[test]
fn a_citation_of_a_commit_that_is_nowhere_leaves_a_decline_unknown() {
    let absent = "f".repeat(40);
    let decline = |fx: &Fixture| {
        fx.approve(OTHER_DECISION, "small.txt", &sha256("other text"));
        fx.answer(OTHER_DECISION, "--decline");
    };
    let fx = Fixture::new();
    fx.approve_commit(DECISION, "code", "plan.md", &absent);
    fx.answer(DECISION, "--accept");
    decline(&fx);
    let text = citing_commit(&fx, "code", "plan.md", &absent);
    assert_eq!(fx.approvals_of(&text), [UNREAD; 2]);
}

#[test]
fn a_superseded_citation_leaves_no_decline_unknown() {
    let other = |fx: &Fixture| {
        fx.approve(OTHER_DECISION, "small.txt", &sha256("other text"));
        fx.answer(OTHER_DECISION, "--decline");
    };
    // The earlier plan is in a commit that is nowhere here, or cannot be compared.
    let judged = [true, false].map(|nowhere| {
        let mut fx = filtered();
        let earlier = if nowhere {
            "f".repeat(40)
        } else {
            fx.commit.clone()
        };
        fx.approve_commit(DECISION, "code", "plan.md", &earlier);
        fx.answer(DECISION, "--accept");
        other(&fx);
        fx.write("plan.md", "THE LATER PLAN");
        fx.git(&["commit", "-qam", "later"]);
        fx.commit = fx.git(&["rev-parse", "HEAD"]);
        fx.approve_commit(THIRD_DECISION, "code", "plan.md", &fx.commit);
        fx.answer(THIRD_DECISION, "--accept");
        lose_filter(&fx);
        let text = citing_commit(&fx, "code", "plan.md", &earlier);
        let later = citing_commit(&fx, "code", "plan.md", &fx.commit);
        let later = later.replace(DECISION, THIRD_DECISION);
        fx.approvals_of(&citing_also(&fx, &text, &later))
    });
    assert_eq!(judged, [["not_applicable/superseded", OTHER, HOLDS]; 2]);
}

/// How a host comes to lack the program of a filter that is not `required`.
const LOSE_OPTIONAL: [fn(&Fixture); 2] = [lose_filter, |fx| {
    fx.git(&["config", "--remove-section", "filter.upper"]);
}];

#[test]
fn an_optional_filter_git_cannot_run_hides_no_decline() {
    for lose in LOSE_OPTIONAL {
        let fx = filtered();
        fx.git(&["config", "--unset", "filter.upper.required"]);
        fx.approve(DECISION, "plan.md", &sha256(FILTERED));
        fx.answer(DECISION, "--accept");
        fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
        fx.answer(OTHER_DECISION, "--decline");
        let text = citing(&fx, DECISION, "plan.md", &sha256(FILTERED));
        assert_eq!(fx.approvals_of(&text), [HOLDS, DECLINED]);
        lose(&fx);
        assert_eq!(states(&fx.check(), "approval"), [HOLDS, UNREAD]);

        let fx = filtered();
        fx.git(&["config", "--unset", "filter.upper.required"]);
        let text = FORMS[1](&fx);
        assert_eq!(fx.approvals_of(&text), CARRIED);
        fx.write("plan.md", "a later plan");
        assert_eq!(states(&fx.check(), "approval"), CHANGED);
        fx.write("plan.md", FILTERED);
        lose(&fx);
        assert_eq!(states(&fx.check(), "approval"), UNREADABLE);
    }
}

#[test]
fn a_tree_outside_git_is_compared_by_the_projects_filter() {
    let fx = filtered();
    let exported = fx.env.home.path().canonicalize().unwrap().join("exported");
    std::fs::create_dir(&exported).unwrap();
    for name in [".gitattributes", "plan.md"] {
        std::fs::copy(fx.dir.join(name), exported.join(name)).unwrap();
    }
    let text = fx.in_directory(&FORMS[1](&fx), &exported);
    assert_eq!(fx.approvals_of(&text), CARRIED);
    std::fs::write(exported.join("plan.md"), "a later plan").unwrap();
    assert_eq!(states(&fx.check(), "approval"), CHANGED);
    lose_filter(&fx);
    assert_eq!(states(&fx.check(), "approval"), UNREADABLE);
}

#[test]
fn a_renamed_declined_file_is_known_by_what_git_would_store() {
    type Prepare = fn() -> Fixture;
    // Attributes that name the file, that cover every name, and line endings.
    let prepared: [Prepare; 3] = [
        filtered,
        || {
            let mut fx = filtered();
            fx.write(".gitattributes", "*.md filter=upper\n");
            fx.git(&["commit", "-qam", "every name"]);
            fx.commit = fx.git(&["rev-parse", "HEAD"]);
            fx
        },
        || {
            let mut fx = Fixture::new();
            STORED_OTHERWISE[0](&mut fx);
            fx.git(&["commit", "-qm", "line endings"]);
            fx.commit = fx.git(&["rev-parse", "HEAD"]);
            fx
        },
    ];
    // The renamed file, cited by digest; `edit` is written over it first.
    let judge = |prepare: Prepare, edit: Option<&str>, stays: Option<&str>| {
        let fx = prepare();
        fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
        fx.answer(OTHER_DECISION, "--decline");
        std::fs::rename(fx.dir.join("plan.md"), fx.dir.join("plan2.md")).unwrap();
        if let Some(text) = stays {
            fx.write("plan.md", text);
        }
        if let Some(text) = edit {
            fx.write("plan2.md", text);
        }
        let digest = sha256(std::fs::read(fx.dir.join("plan2.md")).unwrap());
        fx.approve(DECISION, "plan2.md", &digest);
        fx.answer(DECISION, "--accept");
        let row = fx.approvals_of(&citing(&fx, DECISION, "plan2.md", &digest));
        (fx, row)
    };
    for prepare in prepared {
        assert_eq!(judge(prepare, None, None).1, [DECLINED, HOLDS]);
        // Another file took the name since.
        assert_eq!(judge(prepare, None, Some("new")).1, [DECLINED, HOLDS]);
        assert_eq!(judge(prepare, Some("new"), None).1, [OTHER, HOLDS]);
    }
    let (fx, _) = judge(filtered, None, None);
    lose_filter(&fx);
    assert_eq!(states(&fx.check(), "approval"), [UNREAD, HOLDS]);
}

#[test]
fn a_question_of_several_lines_stays_on_one_in_the_list() {
    let fx = Fixture::new();
    let text = "Which cohort?\n- all patients\n- only the trial arm";
    let open = ["decision", "open", &fx.id, "--id", DECISION];
    let what = ["--kind", "question", "--origin", "workflow", "--text", text];
    fx.json(&[&open[..], &what[..]].concat());
    fx.park(&fx.shareable());
    let row = rows(&fx.check(), "decision")[0].clone();
    assert_eq!(row["text"], text);
    assert!(!row["detail"].as_str().unwrap().contains('\n'), "{row}");
    let table = fx.env.pretty(&fx.dir, &["quiet"]);
    assert!(table.contains("all patients"), "{table}");
    assert!(!table.lines().any(|line| line.starts_with("- ")), "{table}");
}

#[test]
fn a_stored_link_is_judged_by_what_it_leads_to() {
    let mut fx = Fixture::new();
    STORED_OTHERWISE[1](&mut fx);
    fx.git(&["commit", "-qm", "a link"]);
    fx.commit = fx.git(&["rev-parse", "HEAD"]);
    let link = fx.dir.join("plan.md");
    let point = |to: &str| {
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(to, &link).unwrap();
    };
    let text = FORMS[1](&fx);
    point("tables.txt");
    assert_eq!(fx.approvals_of(&text), CHANGED);
    // The same link, but nothing in the repository says what it led to.
    let mut fx = Fixture::new();
    let outside = fx.env.home.path().canonicalize().unwrap().join("outside");
    std::fs::write(&outside, PLAN).unwrap();
    std::fs::remove_file(fx.dir.join("plan.md")).unwrap();
    std::os::unix::fs::symlink(&outside, fx.dir.join("plan.md")).unwrap();
    fx.git(&["commit", "-qam", "a link out"]);
    fx.commit = fx.git(&["rev-parse", "HEAD"]);
    let text = FORMS[1](&fx);
    assert_eq!(fx.approvals_of(&text), UNREADABLE);
}

#[test]
fn a_directory_outside_git_is_searched_upward_as_far_as_the_project() {
    // The nearest copy decides, as it does for a file the job opens.
    let judged = in_each_form(|form| {
        let fx = Fixture::new();
        let below = fx.env.home.path().canonicalize().unwrap().join("tree/src");
        std::fs::create_dir_all(&below).unwrap();
        std::fs::write(below.with_file_name("plan.md"), "the plan before it").unwrap();
        std::fs::write(below.join("plan.md"), PLAN).unwrap();
        [fx.approvals_of(&fx.in_directory(&form(&fx), &below))]
    });
    assert_eq!(judged, [[CARRIED]; 2]);

    // A project outside Git ends the search: a file above it is not the project's.
    let mut fx = Fixture::new();
    let above = fx.env.home.path().canonicalize().unwrap().join("above");
    fx.dir = above.join("project");
    std::fs::create_dir_all(&fx.dir).unwrap();
    fx.json(&["init", "--prefix", "yy"]);
    fx.id = id_of(fx.json(&["add", "Queued run", "--status", "todo"]));
    std::fs::write(above.join("plan.md"), PLAN).unwrap();
    fx.write("tables.txt", TABLES);
    let text = FORMS[0](&fx);
    assert_eq!(fx.approvals_of(&text), UNREADABLE);
    fx.write("plan.md", PLAN);
    assert_eq!(states(&fx.check(), "approval"), CARRIED);
}

#[test]
fn a_namesake_in_code_keeps_a_digest_approval_out_until_it_is_renamed() {
    let mut fx = Fixture::detached();
    let top = fx.dir.with_file_name("records");
    let shown = top.to_str().unwrap().to_string();
    git_fixture::assert_repo(fx.env.home.path(), &top);
    let approved = "the plan in records";
    std::fs::write(top.join("plan.md"), approved).unwrap();
    fx.git(&["-C", &shown, "add", "plan.md"]);
    fx.git(&["-C", &shown, "commit", "-qm", "plan"]);
    fx.approve(OTHER_DECISION, "plan.md", &sha256(approved));
    fx.answer(OTHER_DECISION, "--accept");
    fx.commit = fx.git(&["-C", &shown, "rev-parse", "HEAD"]);
    fx.approve_commit(DECISION, &shown, "plan.md", &fx.commit);
    fx.answer(DECISION, "--accept");
    let by_digest = citing(&fx, OTHER_DECISION, "plan.md", &sha256(approved));
    let text = citing_commit(&fx, &shown, "plan.md", &fx.commit);
    let text = format!("{text}{}", by_digest.strip_prefix(&fx.shareable()).unwrap());
    let blocked = ["fail/subject_changed", "pass/carried"];
    assert_eq!(fx.approvals_of(&text), blocked);
    std::fs::rename(fx.dir.join("plan.md"), fx.dir.join("other.md")).unwrap();
    assert_eq!(states(&fx.check(), "approval"), ["pass/carried"; 2]);
}

#[test]
fn a_decline_of_the_checked_out_bytes_counts_against_the_stored_ones() {
    let judged = STORED_OTHERWISE.map(|store| {
        let mut fx = Fixture::new();
        store(&mut fx);
        fx.git(&["commit", "-qm", "stored otherwise"]);
        fx.commit = fx.git(&["rev-parse", "HEAD"]);
        let on_disk = sha256(std::fs::read(fx.dir.join("plan.md")).unwrap());
        let text = FORMS[1](&fx);
        fx.approve(OTHER_DECISION, "plan.md", &on_disk);
        fx.answer(OTHER_DECISION, "--decline");
        let by_digest = fx.approvals_of(&text);

        let mut fx = Fixture::new();
        store(&mut fx);
        fx.git(&["commit", "-qm", "stored otherwise"]);
        fx.commit = fx.git(&["rev-parse", "HEAD"]);
        fx.approve(DECISION, "plan.md", &on_disk);
        fx.answer(DECISION, "--accept");
        let text = citing(&fx, DECISION, "plan.md", &on_disk);
        fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
        fx.answer(OTHER_DECISION, "--decline");
        [by_digest, fx.approvals_of(&text)]
    });
    assert_eq!(judged, [[["pass/carried", "fail/declined"]; 2]; 2]);
}

#[test]
fn a_copy_that_cannot_be_read_is_unknown() {
    let judged = in_each_form(|form| {
        let fx = Fixture::new();
        let worktree = fx.worktree();
        let text = fx.in_directory(&form(&fx), &worktree);
        let copy = worktree.join("plan.md");
        let locked = std::os::unix::fs::PermissionsExt::from_mode(0o000);
        std::fs::set_permissions(&copy, locked).unwrap();
        let locked = fx.approvals_of(&text);
        std::fs::remove_file(&copy).unwrap();
        std::os::unix::fs::symlink("nowhere", &copy).unwrap();
        let dangling = states(&fx.check(), "approval");
        std::fs::remove_file(&copy).unwrap();
        std::fs::create_dir(&copy).unwrap();
        let directory = states(&fx.check(), "approval");
        let gone = fx.in_directory(&fx.shareable(), &fx.dir.join("gone"));
        let gone = text.replace(fx.in_directory(&fx.shareable(), &worktree).as_str(), &gone);
        [locked, dangling, directory, fx.approvals_of(&gone)]
    });
    assert_eq!(judged, [[UNREADABLE; 4]; 2]);
}

#[test]
fn a_directory_in_a_submodule_is_judged_by_the_worktree_around_it() {
    let judged = in_each_form(|form| {
        let mut fx = Fixture::new();
        fx.submodule();
        let worktree = fx.worktree();
        let local = ["-c", "protocol.file.allow=always", "submodule", "--quiet"];
        let at = ["-C", worktree.to_str().unwrap()];
        fx.git(&[&at[..], &local[..], &["update", "--init"]].concat());
        // The submodule's own file of that name is another document.
        std::fs::write(worktree.join("sm/plan.md"), "the library's plan").unwrap();
        let first = fx.approvals_of(&fx.in_directory(&form(&fx), &worktree.join("sm")));
        std::fs::write(worktree.join("plan.md"), "a later plan").unwrap();
        [first, states(&fx.check(), "approval")]
    });
    assert_eq!(judged, [[CARRIED, CHANGED]; 2]);
}

#[test]
fn a_namesake_beside_the_job_does_not_stand_in_for_the_document() {
    let judged = in_each_form(|form| {
        let fx = Fixture::new();
        let worktree = fx.worktree();
        let within = worktree.join("within");
        std::fs::create_dir(&within).unwrap();
        std::fs::write(within.join("plan.md"), PLAN).unwrap();
        std::fs::write(worktree.join("plan.md"), "a later plan").unwrap();
        [fx.approvals_of(&fx.in_directory(&form(&fx), &within))]
    });
    assert_eq!(judged, [[CHANGED]; 2]);
}

#[test]
fn a_checkout_behind_the_labelled_repository_is_compared_with_it() {
    // The label's repository has the commit; the project's own has only its past.
    let mut fx = Fixture::new();
    let ahead = fx.env.home.path().canonicalize().unwrap().join("ahead");
    let shown = ahead.to_str().unwrap();
    fx.git(&["clone", "-q", ".", shown]);
    std::fs::write(ahead.join("plan.md"), "a later plan").unwrap();
    fx.git(&["-C", shown, "commit", "-qam", "later"]);
    fx.commit = fx.git(&["-C", shown, "rev-parse", "HEAD"]);
    fx.approve_commit(DECISION, shown, "plan.md", &fx.commit);
    fx.answer(DECISION, "--accept");
    let text = citing_commit(&fx, shown, "plan.md", &fx.commit);
    assert_eq!(fx.approvals_of(&text), CHANGED);
    fx.write("plan.md", "a later plan");
    assert_eq!(states(&fx.check(), "approval"), CARRIED);
}

#[test]
fn an_unrelated_namesake_does_not_keep_an_approved_job_out() {
    for form in FORMS {
        let fx = Fixture::detached();
        let top = fx.dir.with_file_name("records");
        git_fixture::assert_repo(fx.env.home.path(), &top);
        std::fs::write(top.join("plan.md"), "about something else").unwrap();
        assert_eq!(fx.approvals_of(&form(&fx)), CARRIED);
        fx.write("plan.md", "a later plan");
        assert_eq!(states(&fx.check(), "approval"), CHANGED);
    }

    // Another repository's document, whose name the project's own repository also uses.
    let mut fx = Fixture::new();
    let other = fx.env.init("yy");
    let shown = other.to_str().unwrap().to_string();
    fx.git(&["init", "-q", "-b", "main", &shown]);
    git_fixture::assert_repo(fx.env.home.path(), &other);
    std::fs::write(other.join("plan.md"), "the other project's plan").unwrap();
    fx.git(&["-C", &shown, "add", "plan.md"]);
    fx.git(&["-C", &shown, "commit", "-qm", "theirs"]);
    let theirs = fx.git(&["-C", &shown, "rev-parse", "HEAD"]);
    fx.approve_commit(DECISION, "yy", "plan.md", &theirs);
    fx.answer(DECISION, "--accept");
    let text = citing_commit(&fx, "yy", "plan.md", &theirs);
    assert_eq!(fx.approvals_of(&text), CARRIED);
    std::fs::write(other.join("plan.md"), "revised").unwrap();
    assert_eq!(states(&fx.check(), "approval"), CHANGED);
}

#[test]
fn a_label_naming_the_projects_own_checkout_is_the_project() {
    // The approved revision is on the job's branch alone until it merges.
    let mut fx = Fixture::new();
    let worktree = fx.worktree();
    std::fs::write(worktree.join("plan.md"), "a later plan").unwrap();
    let at = worktree.to_str().unwrap().to_string();
    fx.git(&["-C", &at, "commit", "-qam", "later"]);
    fx.commit = fx.git(&["-C", &at, "rev-parse", "HEAD"]);
    let own = fx.dir.to_str().unwrap().to_string();
    fx.approve_commit(DECISION, &own, "plan.md", &fx.commit);
    fx.answer(DECISION, "--accept");
    let text = citing_commit(&fx, &own, "plan.md", &fx.commit);
    let cwd = format!("cwd = {own:?}");
    let text = text.replacen(&cwd, &format!("cwd = {at:?}"), 1);
    assert_eq!(fx.approvals_of(&text), CARRIED);
}

#[test]
fn a_digest_approval_can_name_its_path_from_the_repository_top() {
    let fx = Fixture::nested();
    fx.write("plan.md", "the nested plan");
    let digest = sha256("the nested plan");
    fx.approve(DECISION, "sub/plan.md", &digest);
    fx.answer(DECISION, "--accept");
    fx.park(&citing(&fx, DECISION, "sub/plan.md", &digest));
    assert_eq!(states(&fx.check(), "approval"), ["pass/carried"]);
    fx.write("plan.md", "a revised plan");
    assert_eq!(states(&fx.check(), "approval"), ["fail/subject_changed"]);
}

#[test]
fn a_later_valid_approval_of_the_same_document_supersedes_an_earlier_one() {
    // The declaration approved, revised in place and approved again.
    let fx = Fixture::new();
    let first = fx.shareable();
    let second = first.replace("want = 8", "want = 10");
    fx.approve(DECISION, "job.toml", &sha256(&first));
    fx.answer(DECISION, "--accept");
    fx.park(&second);
    assert_eq!(states(&fx.check(), "approval"), ["fail/uncited"]);
    fx.approve(OTHER_DECISION, "job.toml", &sha256(&second));
    let waiting = ["fail/uncited", "unknown/unanswered"];
    assert_eq!(states(&fx.check(), "approval"), waiting);
    fx.answer(OTHER_DECISION, "--accept");
    let answer = fx.check();
    let settled = ["not_applicable/superseded", "pass/direct"];
    assert_eq!(states(&answer, "approval"), settled);
    let row = rows(&answer, "approval")[0];
    assert_eq!(row["superseded_by"], OTHER_DECISION);
    assert_eq!(row["state"], "accepted");
    // Only a later approval does it: going back to the first file brings neither back.
    fx.park(&first);
    let returned = ["pass/direct", "fail/uncited"];
    assert_eq!(states(&fx.check(), "approval"), returned);

    // A bound declaration is one document, though each revision's attachment is named by
    // its digest.
    let fx = Fixture::new();
    for (decision, text) in [
        (DECISION, &fx.shareable()),
        (OTHER_DECISION, &{
            fx.shareable().replace("want = 8", "want = 10")
        }),
    ] {
        fx.park(text);
        let bound = fx.bound();
        let path = bound.strip_prefix(&fx.dir).unwrap().to_str().unwrap();
        fx.approve(decision, path, &sha256(text));
        fx.answer(decision, "--accept");
    }
    assert_eq!(states(&fx.check(), "approval"), settled);

    // Another document's approval, or one that is not valid itself, supersedes nothing.
    let fx = Fixture::new();
    fx.approve(DECISION, "plan.md", &sha256("an earlier plan"));
    fx.answer(DECISION, "--accept");
    fx.approve(OTHER_DECISION, "job.toml", &sha256(fx.shareable()));
    fx.answer(OTHER_DECISION, "--accept");
    fx.park(&fx.shareable());
    assert_eq!(
        states(&fx.check(), "approval"),
        ["fail/uncited", "pass/direct"]
    );
    let fx = Fixture::new();
    for (decision, text) in [
        (DECISION, "an earlier plan"),
        (OTHER_DECISION, "a later plan"),
    ] {
        fx.approve(decision, "plan.md", &sha256(text));
        fx.answer(decision, "--accept");
    }
    fx.park(&fx.shareable());
    assert_eq!(
        states(&fx.check(), "approval"),
        ["fail/uncited", "fail/uncited"]
    );
}

#[test]
fn a_cited_approval_supersedes_by_when_it_was_accepted() {
    // The approval opened first is accepted last, so it is the newer word.
    let fx = Fixture::new();
    fx.approve_commit(DECISION, "code", "plan.md", &fx.commit);
    fx.write("plan.md", "a passing revision");
    fx.git(&["commit", "-qam", "revise"]);
    let revised = fx.git(&["rev-parse", "HEAD"]);
    fx.approve_commit(OTHER_DECISION, "code", "plan.md", &revised);
    fx.answer(OTHER_DECISION, "--accept");
    fx.write("plan.md", PLAN);
    fx.park(&citing_commit(&fx, "code", "plan.md", &fx.commit));
    let waiting = ["unknown/unanswered", "fail/uncited"];
    assert_eq!(states(&fx.check(), "approval"), waiting);
    fx.answer(DECISION, "--accept");
    let settled = ["pass/carried", "not_applicable/superseded"];
    assert_eq!(states(&fx.check(), "approval"), settled);
}

#[test]
fn a_decline_of_a_cited_document_counts_however_its_pin_is_spelled() {
    let plan = sha256(PLAN);
    let by_digest = Fixture::new();
    by_digest.approve(DECISION, "plan.md", &plan);
    by_digest.approve(OTHER_DECISION, "copies/plan.md", &plan);
    by_digest.answer(DECISION, "--accept");
    by_digest.answer(OTHER_DECISION, "--decline");
    by_digest.park(&citing(&by_digest, DECISION, "plan.md", &plan));
    let by_commit = Fixture::new();
    by_commit.approve_commit(DECISION, "code", "plan.md", &by_commit.commit);
    by_commit.approve_commit(OTHER_DECISION, "qj", "plan.md", &by_commit.commit);
    by_commit.answer(DECISION, "--accept");
    by_commit.answer(OTHER_DECISION, "--decline");
    by_commit.park(&citing_commit(
        &by_commit,
        "code",
        "plan.md",
        &by_commit.commit,
    ));
    for fx in [by_digest, by_commit] {
        assert_eq!(
            states(&fx.check(), "approval"),
            ["pass/carried", "fail/declined"]
        );
    }
}

#[test]
fn a_decline_of_the_same_bytes_counts_in_either_form() {
    type Refuse = fn(&Fixture);
    let by_digest: Refuse = |fx| fx.approve(OTHER_DECISION, "plan.md", &sha256(PLAN));
    let by_commit: Refuse = |fx| {
        fx.approve_commit(OTHER_DECISION, "code", "plan.md", &fx.commit);
    };
    // The next commit left the document as it was.
    let by_next: Refuse = |fx| {
        fx.advance();
        let next = fx.git(&["rev-parse", "HEAD"]);
        fx.approve_commit(OTHER_DECISION, "code", "plan.md", &next);
    };
    let [digest, commit] = FORMS;
    let judged =
        [(digest, by_commit), (commit, by_digest), (commit, by_next)].map(|(form, refuse)| {
            let fx = Fixture::new();
            let text = form(&fx);
            refuse(&fx);
            fx.answer(OTHER_DECISION, "--decline");
            fx.approvals_of(&text)
        });
    assert_eq!(judged, [["pass/carried", "fail/declined"]; 3]);

    // The bound declaration itself, by the commit that holds it.
    let fx = Fixture::new();
    let text = fx.shareable();
    fx.approve(DECISION, "job.toml", &sha256(&text));
    fx.answer(DECISION, "--accept");
    fx.write("job.toml", &text);
    fx.git(&["add", "job.toml"]);
    fx.git(&["commit", "-qm", "job"]);
    let holds = fx.git(&["rev-parse", "HEAD"]);
    fx.approve_commit(OTHER_DECISION, "code", "job.toml", &holds);
    fx.answer(OTHER_DECISION, "--decline");
    assert_eq!(fx.approvals_of(&text), ["pass/direct", "fail/declined"]);
}

#[test]
fn a_decline_that_cannot_be_read_counts_until_a_later_acceptance() {
    let absent = "f".repeat(40);
    let after = Fixture::new();
    let text = FORMS[0](&after);
    after.approve_commit(OTHER_DECISION, "code", "plan.md", &absent);
    after.answer(OTHER_DECISION, "--decline");
    assert_eq!(
        after.approvals_of(&text),
        ["pass/carried", "unknown/subject_unreadable"]
    );
    let before = Fixture::new();
    before.approve_commit(OTHER_DECISION, "code", "plan.md", &absent);
    before.answer(OTHER_DECISION, "--decline");
    let text = FORMS[1](&before);
    assert_eq!(
        before.approvals_of(&text),
        ["not_applicable/declined_other", "pass/carried"]
    );
}

#[test]
fn a_decline_that_cannot_be_read_outlasts_another_documents_approval() {
    let fx = Fixture::new();
    let text = FORMS[1](&fx);
    fx.approve_commit(OTHER_DECISION, "code", "plan.md", &"f".repeat(40));
    fx.answer(OTHER_DECISION, "--decline");
    fx.approve(THIRD_DECISION, "small.txt", &sha256(TABLES));
    fx.answer(THIRD_DECISION, "--accept");
    let other = citing(&fx, THIRD_DECISION, "small.txt", &sha256(TABLES));
    let text = format!("{text}{}", other.strip_prefix(&fx.shareable()).unwrap());
    let unread = ["pass/carried", "unknown/subject_unreadable", "pass/carried"];
    assert_eq!(fx.approvals_of(&text), unread);

    // The declaration rests on all it cites, so accepting it answers the decline.
    let fx = Fixture::new();
    fx.approve_commit(OTHER_DECISION, "code", "plan.md", &"f".repeat(40));
    fx.answer(OTHER_DECISION, "--decline");
    let text = fx.shareable();
    fx.approve(DECISION, "job.toml", &sha256(&text));
    fx.answer(DECISION, "--accept");
    let settled = ["not_applicable/declined_other", "pass/direct"];
    assert_eq!(fx.approvals_of(&text), settled);
}

#[test]
fn an_unchosen_alternative_is_not_said_to_block_the_job() {
    let fx = Fixture::new();
    fx.approve(DECISION, "plan.md", &sha256(PLAN));
    fx.answer(DECISION, "--accept");
    std::fs::remove_file(fx.dir.join("small.txt")).unwrap();
    let out = fx.park(&fx.example("valid/approvals-and-questions.toml"));
    assert!(!warned(&out, "no window admits this yet"), "{out}");
    assert!(
        warned(&out, "alternative \"small\" cannot run yet: input: missing"),
        "{out}"
    );
    let answer = fx.check();
    assert_eq!(states(&answer, "input"), ["pass/valid", "fail/missing"]);
    let table = fx.env.pretty(&fx.dir, &["quiet"]);
    assert!(!table.contains("job:"), "{table}");
}

#[test]
fn quiet_check_leaves_the_claim_store_as_it_is() {
    let fx = Fixture::new();
    fx.park(&fx.shareable());
    let park = ["park", &fx.id, "ask", "--waiting-on", "user", "--reason"];
    let link = ["decision", "--decision-kind", "question"];
    let ask = ["--decision-origin", "workflow", "--decision-text", "Which?"];
    fx.as_session(&[&park[..], &link[..], &ask[..]].concat());
    let parked = std::fs::read(fx.env.claim_store("qj")).unwrap();
    let shown = fx.json(&["show", &fx.id, "--no-fetch"]);
    let decision = shown["park"]["decision_id"].as_str().unwrap().to_string();
    fx.json(&[
        "decision",
        "answer",
        &fx.id,
        &decision,
        "--reply",
        "the first",
    ]);
    // As on a host that has the answer from a sync and still holds the park.
    std::fs::write(fx.env.claim_store("qj"), &parked).unwrap();
    assert_eq!(states(&fx.check(), "decision"), ["pass/none_open"]);
    assert_eq!(std::fs::read(fx.env.claim_store("qj")).unwrap(), parked);
}

#[test]
fn quiet_lists_the_same_rows_and_names_an_undeclared_job() {
    let fx = Fixture::new();
    fx.park(&fx.shareable());
    let undeclared = id_of(fx.json(&["add", "No file", "--status", "todo"]));
    let minutes = ["--reason", "quiet", "--minutes", "5"];
    fx.json(&[&["park", &undeclared, "run it"], &minutes[..]].concat());
    let listed = fx.json(&["quiet"]);
    let row = |id: &str| {
        listed["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
    };
    let checked = fx.check();
    for field in ["declaration", "job", "rows", "not_answered"] {
        assert_eq!(row(&fx.id)["readiness"][field], checked[field], "{field}");
    }
    assert_eq!(
        states(&row(&undeclared)["readiness"], "declaration"),
        ["fail/undeclared"]
    );
    let table = fx.env.pretty(&fx.dir, &["quiet"]);
    assert_eq!(table.matches("undeclared").count(), 1, "{table}");
    let pretty = fx.env.pretty(&fx.dir, &["quiet-check", &undeclared]);
    assert!(pretty.contains("undeclared"), "{pretty}");
    // The other lists of parked work do not carry it.
    let parked = fx.json(&["list", "--parked"]);
    assert!(!parked.to_string().contains("\"readiness\""));
}

#[test]
fn park_refuses_a_declaration_it_cannot_bind() {
    let fx = Fixture::new();
    let file = fx.file(&fx.shareable());
    let without = fx.refused(&["park", &fx.id, "run it", "--declaration", &file]);
    assert!(
        without.contains("--declaration on park needs --reason quiet"),
        "{without}"
    );
    let neither = fx.refused(&["park", &fx.id, "run it", "--reason", "quiet"]);
    assert!(neither.contains("--declaration <file>"), "{neither}");
    let other = fx.refused_file(&fx.shareable().replace(&fx.id, "qj-ffffff"));
    assert!(other.contains("qj-ffffff is not"), "{other}");
    let absent = fx.dir.join("absent.toml").display().to_string();
    let quiet = ["park", &fx.id, "run it", "--reason", "quiet"];
    let missing = fx.refused(&[&quiet[..], &["--declaration", &absent]].concat());
    assert!(missing.contains("absent.toml"), "{missing}");
    let reserved = fx.refused(&["note", &fx.id, "quiet-job: by hand"]);
    assert!(reserved.contains("reserved_note"), "{reserved}");
    assert!(fx.json(&["show", &fx.id, "--no-fetch"])["park"].is_null());
}
