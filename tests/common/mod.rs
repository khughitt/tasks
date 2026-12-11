#![allow(dead_code)]
pub mod decayed;
pub mod docs;
pub mod git_fixture;
pub mod hooks;
pub mod multipart;
pub mod observer;
pub mod retained;
pub mod retained_migration;
use assert_cmd::Command;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// The palette every test child sees; its cyan paints today as `38;2;0;215;255` and its
/// magenta paints P1 as `38;2;215;95;215`.
pub const TEST_PALETTE: &str = "fg=#e5e3d7 bg=#13140d cyan=#00d7ff magenta=#d75fd7";

fn has_executable(dir: &Path, name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    dir.join(name)
        .metadata()
        .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
}

fn test_path(home: &Path) -> std::ffi::OsString {
    let host_path = std::env::var_os("PATH").expect("PATH is set");
    let mut entries = vec![home.join(".fake-bin")];
    for entry in std::env::split_paths(&host_path) {
        if has_executable(&entry, "relay") {
            assert!(
                !has_executable(&entry, "git") && !has_executable(&entry, "sh"),
                "dropped host PATH entry {} holds relay alongside git or sh",
                entry.display()
            );
            continue;
        }
        entries.push(entry);
    }
    std::env::join_paths(entries).expect("valid test PATH entries")
}

/// The environment every test subprocess starts from, built key by key: nothing of the
/// invoking process leaks in, and a failing case cannot print a credential. `PATH` puts
/// `<home>/.fake-bin` first and drops host entries holding `relay`, `HOME` is the test home,
/// git gets an identity and no global or system config, and `GIT_CEILING_DIRECTORIES` and
/// `TMPDIR` are copied when set, `TZ` is UTC. `TASKS_PALETTE` keeps the child from querying the terminal
/// of whoever runs the suite.
pub fn isolated_env(home: &Path) -> Vec<(&'static str, std::ffi::OsString)> {
    let mut vars: Vec<(&'static str, std::ffi::OsString)> = vec![
        ("PATH", test_path(home)),
        ("HOME", home.into()),
        ("XDG_CONFIG_HOME", home.join(".config").into()),
        ("XDG_STATE_HOME", home.join(".local/state").into()),
        ("USER", "tester".into()),
        ("LC_ALL", "C".into()),
        // Pretty dates are the viewer's local days; a fixed zone keeps them the UTC days
        // the assertions compute, whatever the host's zone.
        ("TZ", "UTC".into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        // Detached maintenance can change .git while a fixture snapshots it.
        ("GIT_CONFIG_COUNT", "3".into()),
        ("GIT_CONFIG_KEY_0", "maintenance.auto".into()),
        ("GIT_CONFIG_VALUE_0", "false".into()),
        ("GIT_CONFIG_KEY_1", "maintenance.autoDetach".into()),
        ("GIT_CONFIG_VALUE_1", "false".into()),
        ("GIT_CONFIG_KEY_2", "gc.autoDetach".into()),
        ("GIT_CONFIG_VALUE_2", "false".into()),
        ("GIT_AUTHOR_NAME", "t".into()),
        ("GIT_AUTHOR_EMAIL", "t@t".into()),
        ("GIT_COMMITTER_NAME", "t".into()),
        ("GIT_COMMITTER_EMAIL", "t@t".into()),
        ("TASKS_PALETTE", TEST_PALETTE.into()),
    ];
    for key in ["GIT_CEILING_DIRECTORIES", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            vars.push((key, value));
        }
    }
    vars
}

pub struct TestEnv {
    pub home: TempDir,
    dirs: Vec<TempDir>,
}

impl TestEnv {
    pub fn new() -> TestEnv {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join(".fake-bin")).unwrap();
        TestEnv {
            home,
            dirs: Vec::new(),
        }
    }

    pub fn fake_bin(&self) -> PathBuf {
        self.home.path().join(".fake-bin")
    }

    pub fn fake_relay(&self, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = self.fake_bin();
        std::fs::create_dir_all(&dir).unwrap();
        let tmp = dir.join(".relay.tmp");
        let dest = dir.join("relay");
        std::fs::write(&tmp, script).unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&tmp, &dest).unwrap();
        dest
    }

    /// Put the frozen relay on this test's PATH. It answers `relay whoami --json` from the
    /// registry under `RELAY_STATE_DIR` and the caller's real ancestry.
    pub fn frozen_relay(&self) -> PathBuf {
        self.fake_relay(concat!(
            "#!/bin/sh\nexec node '",
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/relay/whoami.mjs' \"$@\"\n"
        ))
    }

    pub fn cmd(&self, dir: &Path) -> Command {
        let mut c = Command::cargo_bin("tasks").unwrap();
        c.env_clear();
        for (key, value) in isolated_env(self.home.path()) {
            c.env(key, value);
        }
        c.current_dir(dir);
        c
    }

    pub fn raw(&self, dir: &Path) -> std::process::Command {
        let mut c = std::process::Command::new(assert_cmd::cargo::cargo_bin("tasks"));
        c.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .env_clear();
        for (key, value) in isolated_env(self.home.path()) {
            c.env(key, value);
        }
        c.current_dir(dir);
        c
    }

    pub fn claim_store(&self, prefix: &str) -> PathBuf {
        self.home
            .path()
            .join(format!(".local/state/tasks/claims/{prefix}.toml"))
    }

    /// New temp project directory, `tasks init --prefix <prefix>` already run.
    pub fn init(&mut self, prefix: &str) -> PathBuf {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        self.dirs.push(dir);
        self.json(&path, &["init", "--prefix", prefix]);
        path
    }

    /// A second project root under an already-registered prefix — a worktree, as far as a
    /// prefix-keyed claim store is concerned.
    pub fn init_forced(&mut self, prefix: &str) -> PathBuf {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        self.dirs.push(dir);
        self.json(&path, &["init", "--prefix", prefix, "--force"]);
        path
    }

    pub fn json(&self, dir: &Path, args: &[&str]) -> serde_json::Value {
        let out = self.cmd(dir).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "tasks {:?} failed:\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "bad json from {args:?}: {e}\n{}",
                String::from_utf8_lossy(&out.stdout)
            )
        })
    }

    /// `tasks check` as its report. A clean check prints nothing, which is the empty
    /// report; findings print as JSON. Exit 1 (errors) is the caller's to assert on `cmd`.
    pub fn check(&self, dir: &Path) -> serde_json::Value {
        let out = self.cmd(dir).args(["check"]).output().unwrap();
        assert!(
            out.status.success(),
            "tasks check failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if out.stdout.is_empty() {
            return serde_json::json!({"errors": [], "warnings": []});
        }
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "bad json from check: {e}\n{}",
                String::from_utf8_lossy(&out.stdout)
            )
        })
    }

    pub fn pretty(&self, dir: &Path, args: &[&str]) -> String {
        let mut all = vec!["--pretty"];
        all.extend_from_slice(args);
        let out = self.cmd(dir).args(&all).output().unwrap();
        assert!(
            out.status.success(),
            "tasks --pretty {:?} failed:\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    pub fn fail(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.cmd(dir).args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(1),
            "tasks {:?} should exit 1:\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stdout.is_empty(), "stdout must be empty on error");
        let v: serde_json::Value =
            serde_json::from_slice(&out.stderr).expect("json error on stderr");
        v["error"]["kind"].as_str().expect("error.kind").to_string()
    }

    /// A usage error: exit 2, nothing on stdout, and the problem plus at most the usage
    /// line on stderr. Returns stderr for the caller to check the option and value named.
    pub fn usage(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.cmd(dir).args(args).output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "tasks {:?} should exit 2:\nstdout: {}\nstderr: {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stdout.is_empty(),
            "stdout must be empty on a usage error"
        );
        let err = String::from_utf8_lossy(&out.stderr).into_owned();
        assert!(
            err.lines().count() <= 2,
            "a usage error is the problem and the usage line: {err}"
        );
        err
    }

    pub fn read(&self, dir: &Path, rel: &str) -> String {
        std::fs::read_to_string(dir.join(rel)).unwrap()
    }

    /// One completion request over the `CompleteEnv` transport. The shell invokes
    /// `tasks -- <words…>` with the cursor on `index`; `words[0]` is the binary name, so
    /// `complete(dir, "bash", 2, &["tasks", "show", "sci-"])` completes `sci-`.
    /// Returns one string per candidate; under `"zsh"` each is `value:description`.
    pub fn complete(&self, dir: &Path, shell: &str, index: usize, words: &[&str]) -> Vec<String> {
        let out = self
            .cmd(dir)
            .env("TASKS_COMPLETE", shell)
            .env("_CLAP_COMPLETE_INDEX", index.to_string())
            .arg("--")
            .args(words)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "completion for {words:?} failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.stderr.is_empty(),
            "completion wrote to stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    }

    /// Like `complete`, but drops the still-available global flags (`-C`, `--json`,
    /// `--pretty`, `--color`, `--help`) that clap_complete appends after the real candidates when
    /// completing a bare positional with an empty word. Use this whenever the assertion
    /// checks the candidate list itself (equality, emptiness) rather than membership.
    pub fn complete_values(
        &self,
        dir: &Path,
        shell: &str,
        index: usize,
        words: &[&str],
    ) -> Vec<String> {
        self.complete(dir, shell, index, words)
            .into_iter()
            .filter(|candidate| !candidate.starts_with('-'))
            .collect()
    }
}
/// Run `script` under a process whose `comm` is `comm`, so the `tasks` it launches has a
/// recognized harness ancestor. A symlink to `/bin/sh` supplies the comm: the kernel takes
/// `comm` from the basename of the path passed to `execve`, not from the resolved target,
/// so a link named `codex` runs `sh` under the comm `codex`. It must be a link rather than
/// a copy — a copy opens an executable for writing, and a sibling test thread that forks
/// between the copy's open and its close inherits that writable descriptor, which makes the
/// `execve` here fail with `ETXTBSY`. Nothing is `exec`ed from the script either: `exec`
/// would replace the shim with `tasks`, which would inherit the shim's pid and its parent,
/// destroying the ancestry under test.
///
/// `exit $?` is appended for the same reason: `sh -c` optimizes away the fork for the
/// *last* command of its script and `execve`s it in place, so a script ending in the
/// command under test would silently replace the shim with `tasks` — leaving `tasks` with
/// the shim's own pid and the test runner as its parent, and no harness ancestor at all.
/// Making a builtin the last command keeps every invocation a real child, and `$?` carries
/// the script's status out unchanged.
pub fn harness_shim(dir: &Path, home: &Path, comm: &str, script: &str) -> std::process::Output {
    let shim = home.join(comm);
    if !shim.exists() {
        std::os::unix::fs::symlink("/bin/sh", &shim).unwrap();
    }
    harness_shim_at(&shim, dir, home, script)
}

/// `harness_shim` for a shell already at `program`, whose basename becomes the `comm`.
pub fn harness_shim_at(
    program: &Path,
    dir: &Path,
    home: &Path,
    script: &str,
) -> std::process::Output {
    shim_command(program, dir, home)
        .arg("-c")
        .arg(format!("{script}\nexit $?\n"))
        .output()
        .unwrap()
}

/// Run `script` under `program` with `word` as its `argv[1]`. `sh -c` cannot put a chosen
/// word there, so the script is a *file* named `word`, run by that relative name from its
/// own directory; it `cd`s to `dir` first. The file is read by the shell, never
/// `execve`d, so writing it cannot cause the `ETXTBSY` race `harness_shim` documents.
pub fn shim_with_argument(
    program: &Path,
    word: &str,
    dir: &Path,
    home: &Path,
    script: &str,
) -> std::process::Output {
    let scripts = home.join("shim-scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    std::fs::write(
        scripts.join(word),
        format!("cd '{}' || exit 90\n{script}\nexit $?\n", dir.display()),
    )
    .unwrap();
    shim_command(program, &scripts, home)
        .arg(word)
        .output()
        .unwrap()
}

/// A copy of `sh` at `<home>/.local/share/claude/versions/<version>`: its `comm` is the
/// version and its `exe` ends in the versions path, as a background Claude Code session's
/// does. Unlike `harness_shim`, this has to be a copy, since a symlink's `exe` resolves to
/// `/bin/sh`'s target. The copy is made by a `cp` child process, so the writable descriptor
/// lives only in that child and no sibling test thread can inherit it across a fork.
pub fn claude_version_binary(home: &Path, version: &str) -> std::path::PathBuf {
    let dir = home.join(".local/share/claude/versions");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(version);
    if !path.exists() {
        let status = std::process::Command::new("cp")
            .arg("/bin/sh")
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success(), "cp /bin/sh {}", path.display());
    }
    path
}

fn shim_command(program: &Path, dir: &Path, home: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command
        .current_dir(dir)
        .env_clear()
        .envs(isolated_env(home))
        .env("TASKS_BIN", assert_cmd::cargo::cargo_bin("tasks"));
    command
}

/// Shell function that writes a one-agent registry naming the *shim's own* process, with
/// the private mode relay requires, then leaves `$TASKS_BIN` ready to run.
///
/// The start token must come from `/proc/$$/stat`, the shim's own stat file. Reading
/// `/proc/self/stat` inside a `$(…)` substitution reads the *substituting* process — a
/// different process with a different start token — and pairing that with `$$` produces a
/// handle that matches only if two processes happened to start within one clock tick.
/// `SCOPE` (default `session`) and `ROOT_ID` (adds `root`) let a test write a Codex worker row.
pub const WRITE_REGISTRY: &str = r#"
write_registry() {
  start=$(awk '{print $22}' "/proc/$$/stat")
  boot=$(cat /proc/sys/kernel/random/boot_id)
  host=$(cat /proc/sys/kernel/hostname)
  root_field=""
  if [ -n "${ROOT_ID:-}" ]; then root_field=",\"root\":\"$ROOT_ID\""; fi
  mkdir -p "$RELAY_STATE_DIR"
  chmod 700 "$RELAY_STATE_DIR"
  cat > "$RELAY_STATE_DIR/agents.json" <<EOF
{"schema":2,"generation":"11111111-2222-4333-8444-555555555555","revision":1,
 "agents":{"$AGENT_ID":{"id":"$AGENT_ID","harness":"$HARNESS","sessionId":"$SESSION",
  "scope":"${SCOPE:-session}"$root_field,"cwd":"/w","repoRoot":null,"remote":null,"projectKey":"k",
  "project":"p","state":"idle","updatedAt":1,
  "process":{"platform":"linux","host":"$host","bootId":"$boot","pid":$$,"start":"$start"}}}}
EOF
  chmod 600 "$RELAY_STATE_DIR/agents.json"
}
"#;

pub fn write_doc(dir: &std::path::Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// Moves `id`'s whole notes section into a synthetic note-archive segment attachment
/// (`crlf` rewrites its line endings first) and leaves one inline `attached:` note for it.
/// Returns the segment's file name and bytes. Constructs physical records directly, since
/// no public command produces archives yet.
pub fn archive_inline(root: &Path, id: &str, crlf: bool) -> (String, Vec<u8>) {
    use sha2::{Digest, Sha256};
    let record = root.join(format!("tasks/{id}.md"));
    let raw = std::fs::read_to_string(&record).unwrap();
    let split = raw.find("## Notes").unwrap();
    let section = if crlf {
        raw[split..].replace('\n', "\r\n")
    } else {
        raw[split..].to_string()
    };
    let count = section
        .lines()
        .filter(|line| line.starts_with("- "))
        .count();
    let hash = format!("{:x}", Sha256::digest(section.as_bytes()));
    let name = format!("notes-{hash}.notes");
    let descriptor = format!("v1:{hash}:{count}");
    let mut prefix = raw[..split].to_string();
    if let Some(line) = prefix
        .lines()
        .find(|line| line.starts_with("note_archives: "))
    {
        let replacement = format!("{}, \"{descriptor}\"]", line.strip_suffix(']').unwrap());
        prefix = prefix.replacen(line, &replacement, 1);
    } else {
        prefix = prefix.replacen(
            "\n---\n",
            &format!("\nnote_archives: [\"{descriptor}\"]\n---\n"),
            1,
        );
    }
    let dir = root.join(format!("tasks/files/{id}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(&name), &section).unwrap();
    let active = format!(
        "{prefix}## Notes\n\n- 2026-10-31T00:00:00Z (fixture): attached: {name} ({} bytes)\n",
        section.len()
    );
    std::fs::write(&record, active).unwrap();
    (name, section.into_bytes())
}

pub fn id_of(value: serde_json::Value) -> String {
    value["id"].as_str().unwrap().to_string()
}

/// Run git with a temporary HOME and an isolated environment, asserting success.
pub fn git(dir: &std::path::Path, args: &[&str]) {
    let home = tempfile::tempdir().unwrap();
    let output = git_fixture::command(home.path(), dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    if args.first() == Some(&"init") {
        git_fixture::assert_repo(home.path(), dir);
    }
}

/// Runs `check` in `dir` and returns its exit code and parsed findings (`null` when clean).
pub fn check_findings(env: &TestEnv, dir: &std::path::Path) -> (i32, serde_json::Value) {
    let out = env.cmd(dir).args(["check"]).output().unwrap();
    let findings = if out.stdout.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&out.stdout).unwrap()
    };
    (out.status.code().unwrap(), findings)
}

pub fn findings_of<'a>(
    v: &'a serde_json::Value,
    key: &str,
    kind: &str,
) -> Vec<&'a serde_json::Value> {
    v[key]
        .as_array()
        .map(|all| all.iter().filter(|f| f["kind"] == kind).collect())
        .unwrap_or_default()
}

/// A project whose specs and plans are kept out of git, one task linked to a spec, a
/// plan, and its `Task 1: A` step, and a linked worktree at `<main>/wt` that git therefore
/// gave no docs: `(main, side, id)`.
pub fn worktree_with_excluded_docs(
    env: &mut TestEnv,
) -> (std::path::PathBuf, std::path::PathBuf, String) {
    let main = env.init("sci");
    git(&main, &["init", "-q", "-b", "main"]);
    // Kept out of git, as a project whose profile does not commit its specs does.
    std::fs::write(main.join(".git/info/exclude"), "docs/\n").unwrap();
    write_doc(&main, "docs/specs/x-design.md", "# X\n");
    write_doc(
        &main,
        "docs/plans/x.md",
        "# X plan\n\n### Task 1: A\n\n### Task 2: B\n",
    );
    let id = id_of(env.json(
        &main,
        &[
            "add",
            "T",
            "-p",
            "2",
            "--spec",
            "x",
            "--plan",
            "x",
            "--step",
            "Task 1: A",
        ],
    ));
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    assert!(!side.join("docs").exists(), "git carried the excluded docs");
    (main, side, id)
}

/// Read the script through sh, avoiding ETXTBSY from concurrent test forks.
pub fn editor_script(dir: &Path, body: &str) -> String {
    let path = dir.join("editor.sh");
    std::fs::write(&path, format!("{body}\n")).unwrap();
    format!("sh '{}'", path.display())
}

pub fn write_editor_stub(env: &TestEnv, marker: &Path) -> String {
    editor_script(
        env.home.path(),
        &format!("touch '{}'\nexit 1", marker.display()),
    )
}

/// This test process's PID view, read as `src/pidview.rs` reads it: the namespace its
/// `/proc` numbers pids in, and `None` unless `NSpid` is exactly one positive pid.
pub fn own_pid_view() -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let nspid = status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))?;
    let mut entries = nspid.split_whitespace();
    let pid: u32 = entries.next()?.parse().ok()?;
    if pid == 0 || entries.next().is_some() {
        return None;
    }
    let ns = std::fs::metadata("/proc/self/ns/pid").ok()?;
    Some(format!("{}:{}", ns.dev(), ns.ino()))
}

/// Writes a claim straight into the store.
pub fn write_claim(env: &TestEnv, prefix: &str, id: &str, session: &str, live: bool) {
    let path = env.claim_store(prefix);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let (pid, pid_start, boot) = if live {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let rest = stat.rsplit_once(") ").unwrap().1.to_string();
        let start: u64 = rest.split_whitespace().nth(19).unwrap().parse().unwrap();
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        (std::process::id(), start, boot.trim().to_string())
    } else {
        (0, 1, "not-this-boot".to_string())
    };
    let view = own_pid_view()
        .map(|view| format!("pid_view = \"{view}\"\n"))
        .unwrap_or_default();
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    text.push_str(&format!(
        "[claims.\"{id}\"]\nowner = \"someone\"\nsession = \"{session}\"\npid = {pid}\n\
         pid_start = {pid_start}\nboot_id = \"{boot}\"\nhost = \"h\"\n\
         worktree = \"/elsewhere\"\nstarted = \"2026-01-01T00:00:00Z\"\n\
         seen = \"2026-01-01T00:00:00Z\"\n{view}"
    ));
    std::fs::write(&path, text).unwrap();
}

/// Rewrites one stored claim's `pid_view`, leaving the rest as written.
pub fn set_pid_view(env: &TestEnv, prefix: &str, id: &str, view: &str) {
    let path = env.claim_store(prefix);
    let mut store: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    store["claims"][id]
        .as_table_mut()
        .unwrap()
        .insert("pid_view".into(), toml::Value::String(view.into()));
    std::fs::write(&path, toml::to_string(&store).unwrap()).unwrap();
}

/// A claim held by this test process but recorded in `view`.
pub fn write_claim_in_view(env: &TestEnv, prefix: &str, id: &str, session: &str, view: &str) {
    write_claim(env, prefix, id, session, true);
    set_pid_view(env, prefix, id, view);
}

/// Commits `dir` as a git repository and adds a worktree of it at `at`. Every git run uses
/// the isolated fixture environment, checked against both boundaries before its first write.
pub fn isolated_worktree(env: &TestEnv, dir: &Path, at: &Path) {
    let git = |args: &[&str]| {
        let out = git_fixture::command(env.home.path(), dir)
            .args(["-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    };
    git(&["init", "-q"]);
    git_fixture::assert_repo(env.home.path(), dir);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "seed"]);
    git(&["worktree", "add", "-q", "-b", "wt", at.to_str().unwrap()]);
}

/// Opt a test project into feedback by appending a `[feedback]` table to its config.
pub fn accept_feedback(dir: &std::path::Path, scope: &str) {
    let path = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(&format!("\n[feedback]\nscope = \"{scope}\"\n"));
    std::fs::write(path, text).unwrap();
}

pub fn feedback_env() -> (TestEnv, std::path::PathBuf, std::path::PathBuf) {
    let mut env = TestEnv::new();
    let target = env.init("tasks");
    accept_feedback(&target, "The tasks CLI.");
    let reporter = env.init("sci");
    (env, target, reporter)
}

pub fn owners_env() -> (
    TestEnv,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let mut env = TestEnv::new();
    let ai = env.init("ai");
    accept_feedback(&ai, "Agent instructions.");
    let ops = env.init("ops");
    accept_feedback(&ops, "Shared tooling and hooks.");
    let sci = env.init("sci");
    (env, ai, ops, sci)
}

/// Register `alias` as a retired prefix of `target` by writing the registry directly.
pub fn alias_registry(env: &TestEnv, alias: &str, target: &str) {
    let path = env.home.path().join(".config/tasks/projects.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let mut registry: toml::Value = toml::from_str(&text).unwrap();
    registry["aliases"]
        .as_table_mut()
        .unwrap()
        .insert(alias.into(), toml::Value::String(target.into()));
    std::fs::write(&path, toml::to_string(&registry).unwrap()).unwrap();
}

/// Writes a park entry straight into the store.
pub fn write_park(
    env: &TestEnv,
    prefix: &str,
    id: &str,
    session: &str,
    waiting_on: &str,
    worktree: &str,
) {
    let path = env.claim_store(prefix);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    text.push_str(&format!(
        "[parks.\"{id}\"]\nowner = \"someone\"\nsession = \"{session}\"\nhost = \"h\"\n\
         worktree = \"{worktree}\"\nat = \"2026-01-02T00:00:00Z\"\nnext_step = \"finish §3\"\n\
         waiting_on = \"{waiting_on}\"\ntitle = \"T\"\n"
    ));
    std::fs::write(&path, text).unwrap();
}

/// Run `tasks` as a named agent with a live pid.
pub fn as_agent(env: &TestEnv, dir: &std::path::Path, session: &str) -> assert_cmd::Command {
    let mut cmd = env.cmd(dir);
    cmd.env("TASKS_SESSION", session)
        .env("TASKS_SESSION_PID", std::process::id().to_string());
    cmd
}

/// The parsed `{"error": {"kind", "detail"}}` of a command expected to exit 1.
pub fn error_of(env: &TestEnv, dir: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let out = env.cmd(dir).args(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stderr).unwrap()
}

pub fn err_kind(out: &std::process::Output) -> String {
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    v["error"]["kind"].as_str().unwrap().to_string()
}

pub fn err_detail(out: &std::process::Output) -> String {
    let v: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    v["error"]["detail"].as_str().unwrap().to_string()
}

pub fn error_detail(out: &std::process::Output) -> String {
    err_detail(out)
}

/// Hold the project's mutation lock from the test process itself.
pub fn hold_project_lock(env: &TestEnv, prefix: &str) -> std::fs::File {
    let path = env
        .claim_store(prefix)
        .with_file_name(format!("{prefix}.lock"));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .unwrap();
    file.lock().unwrap();
    file
}

/// Wait for a child, but never forever: a regression that makes a command block must fail
/// the assertion, not hang the suite while still holding the lock.
pub fn wait_bounded(child: &mut std::process::Child, limit: std::time::Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if child.try_wait().unwrap().is_some() {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Collect a child's output, killing it if it outlives `limit`. `None` means it had to be
/// killed.
pub fn reap(
    mut child: std::process::Child,
    limit: std::time::Duration,
) -> Option<std::process::Output> {
    if wait_bounded(&mut child, limit) {
        return Some(child.wait_with_output().expect("already exited"));
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

pub const REAP: std::time::Duration = std::time::Duration::from_secs(30);

/// A project that is its own git repository, with one task committed, plus a second
/// worktree branched from that commit. Returns the two project roots and the task id.
pub fn repo_with_worktree(env: &mut TestEnv) -> (std::path::PathBuf, std::path::PathBuf, String) {
    repo_with_worktree_as(env, "sci")
}

/// `repo_with_worktree` for a project with the given prefix.
pub fn repo_with_worktree_as(
    env: &mut TestEnv,
    prefix: &str,
) -> (std::path::PathBuf, std::path::PathBuf, String) {
    let main = env.init(prefix);
    git(&main, &["init", "-q", "-b", "main"]);
    let id = id_of(env.json(&main, &["add", "T", "-p", "2"]));
    git(&main, &["add", "-A"]);
    git(&main, &["commit", "-qm", "seed"]);
    let side = main.join("wt");
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    (main, side, id)
}

pub fn warnings_of(v: &serde_json::Value) -> Vec<String> {
    v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w.as_str().unwrap().to_string())
        .collect()
}

/// Enable relay identity for this test's HOME, answered by the frozen relay, and return its
/// relay state directory.
pub fn relay_on(env: &TestEnv) -> std::path::PathBuf {
    env.frozen_relay();
    let config = env.home.path().join(".config/tasks/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    std::fs::write(&config, "[identity]\nrelay = true\n").unwrap();
    env.home.path().join("relay-state")
}

/// The preamble every shim script shares: exports, then the registry writer.
pub fn shim_env(state: &std::path::Path, harness: &str, session: &str) -> String {
    format!(
        "RELAY_STATE_DIR={}\nHARNESS={harness}\nSESSION={session}\nAGENT_ID={harness}:{session}\n\
         export RELAY_STATE_DIR HARNESS SESSION AGENT_ID TASKS_BIN\n{}",
        state.display(),
        WRITE_REGISTRY
    )
}

/// Three registered projects; group `vf` holds the first two.
pub fn grouped_projects(
    env: &mut TestEnv,
) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let sci = env.init("sci");
    let fam = env.init("fam");
    let ops = env.init("ops");
    env.json(&sci, &["group", "set", "vf", "sci", "fam"]);
    (sci, fam, ops)
}

/// Declare `[retired]` in a checkout's config by hand (before `tasks retire` exists).
pub fn declare_retired(root: &std::path::Path, successor: Option<&str>) {
    let config = root.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("\n[retired]\ndate = \"2026-10-04\"\nreason = \"superseded\"\n");
    if let Some(s) = successor {
        text.push_str(&format!("successor = \"{s}\"\n"));
    }
    std::fs::write(&config, text).unwrap();
}

/// Give integrity-test fixtures a colour so unrelated configuration warnings stay absent.
pub fn configure_color(dir: &Path) {
    let path = dir.join("tasks/.config.toml");
    let config = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, format!("color = \"#2f9fb1\"\n{config}")).unwrap();
}
