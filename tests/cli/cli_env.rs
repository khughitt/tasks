//! Shared CLI test fixture builders, ANSI/color helpers, and assertion utilities.

use crate::common::{TestEnv, as_agent, error_of, own_pid_view};

pub(crate) fn write_dictionary(dir: &std::path::Path, prefix: &str, entries: &[(&str, &str)]) {
    let mut text = format!("prefix = \"{prefix}\"\nstage = \"experimental\"\n\n[tags]\n");
    for (tag, meaning) in entries {
        text.push_str(&format!("{tag} = \"{meaning}\"\n"));
    }
    std::fs::write(dir.join("tasks/.config.toml"), text).unwrap();
}

pub(crate) fn stored_claim(env: &TestEnv, prefix: &str, id: &str) -> toml::Value {
    let store: toml::Value =
        toml::from_str(&std::fs::read_to_string(env.claim_store(prefix)).unwrap()).unwrap();
    store["claims"][id].clone()
}

/// Writes `last_done: <stamp>` into a task record, inserting the line if it is absent and
/// replacing it if it is not. Fixture-only: it reaches states the CLI produces later, or
/// (in Task 3) does not produce at all.
pub(crate) fn seed_anchor(dir: &std::path::Path, id: &str, stamp: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let seeded = if text.contains("\nlast_done: ") {
        text.lines()
            .map(|line| {
                if line.starts_with("last_done: ") {
                    format!("last_done: {stamp}")
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n"
    } else {
        text.replace("updated: ", &format!("last_done: {stamp}\nupdated: "))
    };
    std::fs::write(&path, seeded).unwrap();
}

pub(crate) fn has_ansi(bytes: &[u8]) -> bool {
    bytes.windows(2).any(|pair| pair == b"\x1b[")
}

/// A pretty show overview row's value, independent of key column width.
pub(crate) fn overview_value(text: &str, key: &str) -> Option<String> {
    let prefix = format!("{key}:");
    text.lines().find_map(|line| {
        line.strip_prefix(&prefix)
            .map(|rest| rest.trim().to_string())
    })
}

pub(crate) fn strip_ansi(text: &str) -> String {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("\x1b[") {
        plain.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after.find('m').expect("an SGR sequence ends in m");
        rest = &after[end + 1..];
    }
    plain.push_str(rest);
    plain
}

// Ids paint a lighter shade of their project colour: #123456 and #abcdef mixed 30% of the
// way to white in OKLab, computed outside tasks.
pub(crate) const SCI_ID: &str = "\x1b[38;2;84;108;135m";

// Independent B title references; project show colors and ID shades stay fixed, while
// `projects` prefixes follow recent activity along the title scale.
pub(crate) const SCI_HOT_TITLE: &str = "\x1b[38;2;198;225;255m";

pub(crate) fn write_project_color(dir: &std::path::Path, prefix: &str, color: &str) {
    let path = dir.join("tasks/.config.toml");
    let mut config: toml_edit::DocumentMut =
        std::fs::read_to_string(&path).unwrap().parse().unwrap();
    assert_eq!(config["prefix"].as_str(), Some(prefix));
    config["color"] = toml_edit::value(color);
    std::fs::write(path, config.to_string()).unwrap();
}

/// Two project roots sharing one prefix: what a main checkout and a worktree look like to a
/// store keyed by prefix.
pub(crate) fn two_roots(env: &mut TestEnv) -> (std::path::PathBuf, std::path::PathBuf) {
    (env.init("sci"), env.init_forced("sci"))
}

pub(crate) fn unregistered_checkout(prefix: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(path.join("tasks")).unwrap();
    std::fs::write(
        path.join("tasks/.config.toml"),
        format!("prefix = \"{prefix}\"\n"),
    )
    .unwrap();
    (dir, path)
}

/// Machine details no task record may carry: a claim naming them, whose pid is either this
/// test process (live) or one no process holds on this boot (stale, "pid … is gone").
pub(crate) const LEAK_HOST: &str = "leakhost-q7z";

pub(crate) const LEAK_WORKTREE: &str = "/sync-root-x9k/proj/.worktrees/leak";

pub(crate) const GONE_PID: u32 = 4_194_303;

pub(crate) fn write_detailed_claim(
    env: &TestEnv,
    prefix: &str,
    id: &str,
    session: &str,
    live: bool,
) {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
    let (pid, pid_start) = if live {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let rest = stat.rsplit_once(") ").unwrap().1.to_string();
        let start: u64 = rest.split_whitespace().nth(19).unwrap().parse().unwrap();
        (std::process::id(), start)
    } else {
        (GONE_PID, 1)
    };
    let path = env.claim_store(prefix);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let view = own_pid_view()
        .map(|view| format!("pid_view = \"{view}\"\n"))
        .unwrap_or_default();
    let mut text = std::fs::read_to_string(&path).unwrap_or_default();
    text.push_str(&format!(
        "[claims.\"{id}\"]\nowner = \"someone\"\nsession = \"{session}\"\npid = {pid}\n\
         pid_start = {pid_start}\nboot_id = \"{}\"\nhost = \"{LEAK_HOST}\"\n\
         worktree = \"{LEAK_WORKTREE}\"\nstarted = \"2026-01-01T00:00:00Z\"\n\
         seen = \"2026-01-01T00:00:00Z\"\n{view}",
        boot.trim()
    ));
    std::fs::write(&path, text).unwrap();
}

/// The `detail` of a `stale_copy` refusal from running `args` in `dir`.
pub(crate) fn stale_detail(env: &TestEnv, dir: &std::path::Path, args: &[&str]) -> String {
    let error = error_of(env, dir, args);
    assert_eq!(error["error"]["kind"], "stale_copy", "{error}");
    error["error"]["detail"].as_str().unwrap().to_string()
}

/// Pin a task's clocks so date order is deterministic (the binary stamps real time).
pub(crate) fn stamp(dir: &std::path::Path, id: &str, created: &str, updated: &str) {
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let text: String = text
        .lines()
        .map(|line| {
            if line.starts_with("created: ") {
                format!("created: {created}\n")
            } else if line.starts_with("updated: ") {
                format!("updated: {updated}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    std::fs::write(path, text).unwrap();
}

pub(crate) fn claim_worktree(env: &TestEnv, dir: &std::path::Path, id: &str) -> String {
    env.json(dir, &["show", id])["claim"]["worktree"]
        .as_str()
        .unwrap()
        .to_string()
}

pub(crate) fn list_ids(value: &serde_json::Value) -> Vec<String> {
    value["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect()
}

/// Appends one `[needs.<name>]` table per entry to a test project's config.
pub(crate) fn declare_needs(dir: &std::path::Path, entries: &[(&str, &str, bool)]) {
    let path = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    for (name, meaning, exclusive) in entries {
        text.push_str(&format!(
            "\n[needs.{name}]\nmeaning = \"{meaning}\"\nexclusive = {exclusive}\n"
        ));
    }
    std::fs::write(path, text).unwrap();
}

/// The vocabulary every holds test uses: `quiet` is exclusive, `owner` is not.
pub(crate) fn hold_vocab(dir: &std::path::Path) {
    let path = dir.join("tasks/.config.toml");
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str(
        "\n[needs.quiet]\nmeaning = \"an idle host\"\nexclusive = true\n\
         \n[needs.owner]\nmeaning = \"the owner judges an image\"\n",
    );
    std::fs::write(&path, text).unwrap();
}

/// `tasks <args>` run as `session` (with the runner's live pid), parsed; it must succeed.
pub(crate) fn json_as(
    env: &TestEnv,
    dir: &std::path::Path,
    session: &str,
    args: &[&str],
) -> serde_json::Value {
    let out = as_agent(env, dir, session).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "tasks {args:?} as {session} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The `{"error": …}` of `tasks <args>` run as `session`; it must exit 1.
pub(crate) fn error_as(
    env: &TestEnv,
    dir: &std::path::Path,
    session: &str,
    args: &[&str],
) -> serde_json::Value {
    let out = as_agent(env, dir, session).args(args).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "tasks {args:?} as {session}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stderr).unwrap()
}

pub(crate) fn search_ids(v: &serde_json::Value) -> Vec<String> {
    let mut ids: Vec<String> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

pub(crate) fn add_with_env(
    env: &TestEnv,
    dir: &std::path::Path,
    vars: &[(&str, &str)],
    args: &[&str],
) -> serde_json::Value {
    let mut cmd = env.cmd(dir);
    for (key, value) in vars {
        cmd.env(key, value);
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

pub(crate) fn run_ok(
    env: &TestEnv,
    dir: &std::path::Path,
    vars: &[(&str, &str)],
    args: &[&str],
) -> serde_json::Value {
    add_with_env(env, dir, vars, args)
}

pub(crate) fn shown_task(env: &TestEnv, dir: &std::path::Path, id: &str) -> serde_json::Value {
    env.json(dir, &["show", id])["task"].clone()
}

pub(crate) fn query_record(
    dir: &std::path::Path,
    id: &str,
    title: &str,
    status: &str,
    priority: u8,
    (created, updated): (&str, &str),
    fields: &str,
) {
    let depends = if fields.lines().any(|line| line.starts_with("depends:")) {
        ""
    } else {
        "depends: []\n"
    };
    let tags = if fields.lines().any(|line| line.starts_with("tags:")) {
        ""
    } else {
        "tags: []\n"
    };
    std::fs::write(
        dir.join("tasks").join(format!("{id}.md")),
        format!(
            "---\nid: {id}\ntitle: {title}\nstatus: {status}\npriority: {priority}\n\
             created: {created}T00:00:00Z\nupdated: {updated}T00:00:00Z\n{depends}{tags}{fields}---\n"
        ),
    )
    .unwrap();
}

/// Each line of a pretty listing as the task id it shows (the first of `ids` found on
/// it), `""` for a blank line, or its trimmed text (a section heading, a header row).
pub(crate) fn by_project_layout(text: &str, ids: &[&str]) -> Vec<String> {
    text.trim_end_matches('\n')
        .lines()
        .map(|line| {
            ids.iter()
                .find(|id| line.contains(**id))
                .map(|id| id.to_string())
                .unwrap_or_else(|| line.trim().to_string())
        })
        .collect()
}

pub(crate) fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}
