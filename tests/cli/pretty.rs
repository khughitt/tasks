//! End-to-end CLI tests for pretty tables, colors, palettes, themes, wrapping, and PTY output.

use crate::cli_env::{
    SCI_HOT_TITLE, SCI_ID, has_ansi, run_ok, strip_ansi, unregistered_checkout, write_project_color,
};
use crate::common::{
    TestEnv, as_agent, id_of, write_claim, write_claim_in_view, write_doc, write_park,
};
use std::time::{Duration, Instant};

#[test]
fn pretty_rows_name_the_claim_holder_not_the_local_owner() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "T", "-p", "2"]));
    write_claim(&env, "sci", &id, "agent-a", true);

    let out = env.cmd(&sci).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(text.contains("someone"), "the claim's own owner: {text}");
}

#[test]
fn pretty_tables_wrap_at_columns_but_piped_output_stays_line_oriented() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let long_title = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu";
    legacy_title_fixture(&env, &sci, long_title, &[]);

    let wrapped = env
        .cmd(&sci)
        .env("COLUMNS", "80")
        .args(["--pretty", "list"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&wrapped.stdout).to_string();
    let lines: Vec<&str> = text.trim_end().lines().collect();
    assert!(lines.len() > 1, "{text:?}");
    let title_start = lines[0].find("alpha").expect("title on the first line");
    for line in &lines[1..] {
        let content = line.trim_start();
        assert!(!content.is_empty(), "{text:?}");
        assert_eq!(line.len() - content.len(), title_start, "{text:?}");
    }
    for line in &lines {
        assert!(line.chars().count() <= 80, "{text:?}");
    }

    let piped = env.cmd(&sci).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8_lossy(&piped.stdout).to_string();
    assert_eq!(text.trim_end().lines().count(), 1, "{text:?}");

    // 60 columns leave fewer than 20 for the title: the row overflows unwrapped rather
    // than rendering one word per line.
    let narrow = env
        .cmd(&sci)
        .env("COLUMNS", "60")
        .args(["--pretty", "list"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&narrow.stdout).to_string();
    assert_eq!(text.trim_end().lines().count(), 1, "{text:?}");

    let json_with = env
        .cmd(&sci)
        .env("COLUMNS", "80")
        .args(["--json", "list"])
        .output()
        .unwrap();
    let json_without = env.cmd(&sci).args(["--json", "list"]).output().unwrap();
    assert_eq!(json_with.stdout, json_without.stdout);
}

fn legacy_title_fixture(
    env: &TestEnv,
    dir: &std::path::Path,
    title: &str,
    flags: &[&str],
) -> String {
    let mut args = vec!["add", "Legacy title fixture"];
    args.extend_from_slice(flags);
    let id = id_of(env.json(dir, &args));
    let path = dir.join(format!("tasks/{id}.md"));
    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("title: Legacy title fixture", &format!("title: {title}"));
    std::fs::write(&path, text).unwrap();
    id
}

#[test]
fn an_invalid_columns_value_fails_as_config() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let out = env
        .cmd(&sci)
        .env("COLUMNS", "wide")
        .args(["--pretty", "list"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        text.contains("COLUMNS must be a positive integer"),
        "{text}"
    );
}

#[test]
fn pretty_non_table_warnings_use_columns_and_invalid_width_prevents_init() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let out = env
        .cmd(&sci)
        .env("COLUMNS", "80")
        .args(["--pretty", "init", "--prefix", "sci"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let warnings = String::from_utf8(out.stderr).unwrap();
    let rule = warnings.lines().next().expect("missing skill warning");
    assert!(rule.starts_with("── warnings (2) "), "{warnings}");
    assert_eq!(rule.chars().count(), 80, "{warnings}");
    assert!(warnings.contains("no tasks skill found"), "{warnings}");
    assert!(warnings.contains("root_detached:"), "{warnings}");

    let fresh = tempfile::tempdir().unwrap();
    let registry = env.home.path().join(".config/tasks/projects.toml");
    let before = std::fs::read(&registry).unwrap();
    let out = env
        .cmd(fresh.path())
        .env("COLUMNS", "wide")
        .args(["--pretty", "init", "--prefix", "new"])
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("COLUMNS must be"));
    assert!(!fresh.path().join("tasks").exists());
    assert_eq!(std::fs::read(&registry).unwrap(), before);
}

#[test]
fn pretty_warnings_follow_the_output_and_survive_an_early_exit() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Parked here"]));
    write_park(
        &env,
        "sci",
        &id,
        "agent-a",
        "user",
        &sci.display().to_string(),
    );
    // A park recorded in a checkout that no longer exists: a warning on every read.
    write_park(
        &env,
        "sci",
        "sci-eeeeee",
        "agent-a",
        "agent",
        "/nonexistent/checkout",
    );

    // stdout and stderr share one pipe, so the order they were written in survives.
    let (mut reader, writer) = std::io::pipe().unwrap();
    let mut child = env
        .raw(&sci)
        .args(["--pretty", "list", "--parked"])
        .stdout(writer.try_clone().unwrap())
        .stderr(writer)
        .spawn()
        .unwrap();
    let mut merged = String::new();
    std::io::Read::read_to_string(&mut reader, &mut merged).unwrap();
    assert!(child.wait().unwrap().success());
    let row = merged.find(&id).expect("the parked row");
    let warning = merged.find("── warnings (1) ").expect("the warning");
    assert!(row < warning, "warnings come after the output:\n{merged}");
    let rule = merged.find("── warnings (1) ").unwrap();
    assert!(
        merged[rule..].contains("\nsci-eeeeee"),
        "warnings follow the rule unprefixed:\n{merged}"
    );
    assert!(!merged.contains("warning: sci-eeeeee"), "{merged}");

    let out = env
        .cmd(&sci)
        .env("COLUMNS", "wide")
        .args(["--pretty", "list", "--parked"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(
        text.contains("── warnings (1) ") && text.contains("COLUMNS must be"),
        "an exit before the output still prints the warnings: {text}"
    );
}

#[test]
fn columns_applies_to_pretty_output_only() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "A task"]));
    for args in [vec!["--json", "list"], vec!["--json", "show", &id]] {
        let out = env
            .cmd(&sci)
            .env("COLUMNS", "wide")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let pretty = env
        .cmd(&sci)
        .env("COLUMNS", "wide")
        .args(["--pretty", "show", &id])
        .output()
        .unwrap();
    assert_eq!(
        pretty.status.code(),
        Some(1),
        "pretty show now reads COLUMNS"
    );
}

#[test]
fn goal_rows_carry_the_goal_mark_in_pretty_tables() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal"]));
    let leaf = id_of(env.json(&sci, &["add", "Leaf", "--parent", &goal]));
    let lane = id_of(env.json(&sci, &["add", "Captures", "--lane"]));

    for args in [&["list"][..], &["tree"][..], &["prime"][..]] {
        let text = env.pretty(&sci, args);
        let line_of = |id: &str| {
            text.lines()
                .find(|line| line.contains(id))
                .unwrap_or_else(|| panic!("{id} missing from {args:?}: {text}"))
                .to_string()
        };
        assert!(
            line_of(&goal).contains("◆ "),
            "{args:?} marks the goal: {text}"
        );
        if args == ["tree"] {
            assert!(line_of(&goal).starts_with("◆ "), "{text}");
        }
        assert!(
            !line_of(&leaf).contains('◆'),
            "{args:?} leaves the leaf bare: {text}"
        );
        let lane_line = line_of(&lane);
        assert!(
            !lane_line.contains('◆'),
            "{args:?} keeps lanes apart: {text}"
        );
        // prime shows lanes in their own block, which has no type column.
        if args != ["prime"] {
            assert!(
                lane_line.contains("≡ "),
                "{args:?} keeps the lane mark: {text}"
            );
        }
    }
    assert_eq!(
        env.json(&sci, &["show", &goal])["task"].get("goal"),
        None,
        "JSON shape is unchanged"
    );
}

#[test]
fn pretty_tree_puts_nested_branches_before_sibling_leaves() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let root = id_of(env.json(&dir, &["add", "Root"]));
    let parent = id_of(env.json(&dir, &["add", "Parent", "--parent", &root]));
    let first = id_of(env.json(&dir, &["add", "First", "--parent", &parent, "-p", "0"]));
    let last = id_of(env.json(&dir, &["add", "Last", "--parent", &parent, "-p", "1"]));
    let branch = id_of(env.json(&dir, &["add", "Branch", "--parent", &parent, "-p", "4"]));
    let child = id_of(env.json(&dir, &["add", "Child", "--parent", &branch]));

    for (command, roots) in [("tree", "nodes"), ("prime", "roadmap")] {
        let json = env.json(&dir, &[command]);
        let siblings = &json[roots][0]["children"][0]["children"];
        assert_eq!(siblings[0]["id"], first, "{json}");
        assert_eq!(siblings[2]["id"], branch, "{json}");

        let pretty = env.pretty(&dir, &[command]);
        let line = |marker: &str, id: &str| {
            pretty
                .find(&format!("{marker} {id}"))
                .unwrap_or_else(|| panic!("missing {marker} {id} in {pretty}"))
        };
        assert!(
            line("├─", &branch) < line("└─", &child)
                && line("└─", &child) < line("├─", &first)
                && line("├─", &first) < line("└─", &last),
            "{pretty}"
        );
    }
}

#[test]
fn color_is_opt_in_and_never_reaches_json() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    for args in [
        &["--pretty", "check"][..],
        &["--pretty", "--color", "auto", "check"][..],
    ] {
        let out = env.cmd(&dir).args(args).output().unwrap();
        assert!(out.status.success());
        assert!(!has_ansi(&out.stdout), "{args:?}");
    }

    let colored = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "check"])
        .output()
        .unwrap();
    assert!(has_ansi(&colored.stdout));

    // a finding, so the JSON report is non-empty and can be checked for escapes
    std::fs::write(dir.join("tasks/sci-bad.md"), "nope").unwrap();
    let json = env
        .cmd(&dir)
        .args(["--color", "always", "check"])
        .output()
        .unwrap();
    assert!(!has_ansi(&json.stdout));
    let report = serde_json::from_slice::<serde_json::Value>(&json.stdout).unwrap();
    assert_eq!(report["errors"].as_array().unwrap().len(), 1);
}

#[test]
fn no_color_suppresses_config_but_an_explicit_flag_wins() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");

    let cases = [
        (None, None, None, [false, false]),
        (None, Some("always"), Some(""), [true, true]),
        (None, Some("always"), Some("0"), [false, false]),
        (None, Some("auto"), None, [false, true]),
        (Some("always"), Some("never"), Some("0"), [true, true]),
        (Some("never"), Some("always"), None, [false, false]),
        (Some("auto"), Some("always"), None, [false, true]),
        (Some("auto"), Some("never"), Some(""), [false, true]),
        (Some("auto"), Some("always"), Some("0"), [false, false]),
        (Some("auto"), Some("always"), Some("1"), [false, false]),
    ];
    for (flag, configured, no_color, [pipe_color, tty_color]) in cases {
        let make_command = || {
            let mut command = env.raw(&dir);
            command.env_remove("TASKS_COLOR").env_remove("NO_COLOR");
            command
                .env("TASKS_THEME", "default")
                .env_remove("TASKS_PALETTE");
            if let Some(value) = configured {
                command.env("TASKS_COLOR", value);
            }
            if let Some(value) = no_color {
                command.env("NO_COLOR", value);
            }
            command.arg("--pretty");
            if let Some(value) = flag {
                command.args(["--color", value]);
            }
            command.arg("check");
            command
        };
        let pipe = make_command().output().unwrap();
        assert!(pipe.status.success(), "{pipe:?}");
        let tty = output_on_pty(make_command());
        assert_eq!(
            [has_ansi(&pipe.stdout), has_ansi(tty.as_bytes())],
            [pipe_color, tty_color],
            "flag={flag:?} TASKS_COLOR={configured:?} NO_COLOR={no_color:?}"
        );
    }
    let json = env.cmd(&dir).arg("check").output().unwrap();
    let json_with_color = env
        .cmd(&dir)
        .env("NO_COLOR", "0")
        .args(["--color", "always", "check"])
        .output()
        .unwrap();
    assert!(json.status.success() && json_with_color.status.success());
    assert_eq!(json.stdout, json_with_color.stdout);
    assert_eq!(json.stderr, json_with_color.stderr);
}

#[test]
fn tasks_color_is_always_validated_and_warnings_use_the_stderr_painter() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for args in [
        &["check"][..],
        &["--pretty", "check"][..],
        &["--pretty", "--color", "never", "check"][..],
    ] {
        let out = env
            .cmd(&dir)
            .env("TASKS_COLOR", "chartreuse")
            .env("NO_COLOR", "1")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "config");
    }

    let fresh = tempfile::tempdir().unwrap();
    let warned = env
        .cmd(fresh.path())
        .args(["--pretty", "--color", "always", "init", "--prefix", "warn"])
        .output()
        .unwrap();
    assert!(warned.status.success());
    let warnings = String::from_utf8_lossy(&warned.stderr);
    assert!(
        warnings.starts_with("\x1b[1m── warnings (2) \x1b[0m"),
        "{warnings}"
    );
    assert!(warnings.contains("root_detached:"), "{warnings}");
    assert!(warnings.contains("no tasks skill found"), "{warnings}");
}

const DOTS_ID: &str = "\x1b[38;2;196;220;244m";

const DOTS_HOT_TITLE: &str = "\x1b[38;2;197;226;255m";

#[test]
fn project_colors_paint_prefixes_and_titles_and_reach_only_projects_json() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let dots = env.init("dots");
    let plain = env.init("plain");
    let gone = env.init("gone");
    let science = id_of(env.json(&sci, &["add", "Science", "--tag", "research"]));
    let dotfiles = id_of(env.json(&dots, &["add", "Dotfiles", "--status", "idea"]));
    let unassigned = id_of(env.json(&plain, &["add", "Unassigned"]));
    write_project_color(&gone, "gone", "#abcdef");
    std::fs::remove_file(gone.join("tasks/.config.toml")).unwrap();
    let commands = [&["projects"][..], &["list", "--all-projects"][..]];
    let before: Vec<_> = commands.iter().map(|args| env.json(&sci, args)).collect();

    write_project_color(&sci, "sci", "#123456");
    write_project_color(&dots, "dots", "#aBCdEf");
    for (&args, before) in commands.iter().zip(before) {
        let colored = env
            .cmd(&sci)
            .env("TASKS_FORMAT", "pretty")
            .env("NO_COLOR", "1")
            .arg("--color=always")
            .args(args)
            .output()
            .unwrap();
        assert!(colored.status.success());
        let colored = String::from_utf8(colored.stdout).unwrap();
        assert_eq!(strip_ansi(&colored), env.pretty(&sci, args));
        if args[0] == "projects" {
            assert!(
                colored.contains(&format!("{SCI_HOT_TITLE}sci\x1b[0m")),
                "{colored:?}"
            );
            assert!(
                colored.contains(&format!("{DOTS_HOT_TITLE}dots\x1b[0m")),
                "{colored:?}"
            );
            assert!(colored.contains("\x1b[2mplain\x1b[0m"), "{colored:?}");
            assert!(colored.contains("\x1b[2mgone\x1b[0m"), "{colored:?}");
        } else {
            assert!(
                colored.contains(&format!("{SCI_HOT_TITLE}Science\x1b[0m")),
                "{colored:?}"
            );
            assert!(
                colored.contains(&format!("{DOTS_HOT_TITLE}Dotfiles\x1b[0m")),
                "{colored:?}"
            );
            assert!(
                colored.contains(" \x1b[2m[\x1b[0m\x1b[2mresearch\x1b[0m\x1b[2m]\x1b[0m"),
                "{colored:?}"
            );
            assert!(colored.contains("\x1b[34midea\x1b[0m"), "{colored:?}");
            assert!(colored.contains("  Unassigned\n"), "{colored:?}");
            for (paint, id) in [(SCI_ID, &science), (DOTS_ID, &dotfiles)] {
                let painted = format!("{paint}{id}\x1b[0m");
                assert!(colored.contains(&painted), "{painted:?} in {colored:?}");
            }
            let chrome = format!("\x1b[2m{unassigned}\x1b[0m");
            assert!(colored.contains(&chrome), "{colored:?}");
        }
        for mode in ["never", "auto"] {
            let out = env
                .cmd(&sci)
                .env("TASKS_FORMAT", "pretty")
                .args(["--color", mode])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
            assert!(!has_ansi(&out.stdout));
        }
        let suppressed = env
            .cmd(&sci)
            .env("TASKS_FORMAT", "pretty")
            .env("TASKS_COLOR", "always")
            .env("NO_COLOR", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(suppressed.status.success());
        assert!(!has_ansi(&suppressed.stdout));
        let json = env
            .cmd(&sci)
            .arg("--color=always")
            .args(args)
            .output()
            .unwrap();
        assert!(json.status.success());
        let mut json = serde_json::from_slice::<serde_json::Value>(&json.stdout).unwrap();
        if args[0] == "projects" {
            // the projects rows gain the color, normalized to lowercase; nothing else moves
            for row in json["projects"].as_array_mut().unwrap() {
                let color = row.as_object_mut().unwrap().remove("color");
                let index = row.as_object_mut().unwrap().remove("color_256");
                let id_color = row.as_object_mut().unwrap().remove("id_color");
                assert_eq!(index.is_some(), color.is_some());
                assert_eq!(id_color.is_some(), color.is_some());
                let expected = match row["prefix"].as_str().unwrap() {
                    "sci" => Some(serde_json::json!("#123456")),
                    "dots" => Some(serde_json::json!("#abcdef")),
                    _ => None,
                };
                assert_eq!(color, expected, "{row}");
            }
        }
        assert_eq!(json, before);
    }
}

#[test]
fn pretty_prime_and_resolve_paint_the_project_prefix() {
    let mut env = TestEnv::new();
    let root = env.init("fixture");
    let colored_other = env.init("other");
    env.init("plain");
    env.json(
        &root,
        &["group", "set", "trio", "fixture", "other", "plain"],
    );
    let fixture = "\x1b[38;2;18;52;86mfixture\x1b[0m";
    let other = "\x1b[38;2;171;205;239mother\x1b[0m";
    // a project without a colour keeps the dim chrome of the text around it
    let plain = "\x1b[2mplain\x1b[0m";
    let commands: [(&[&str], &[&str]); 4] = [
        (&["prime"], &[fixture]),
        (&["prime", "--group", "trio"], &[fixture, other, plain]),
        (&["prime", "--all-projects"], &[fixture, other, plain]),
        (
            &["resolve", "fixture", "other", "plain"],
            &[fixture, other, plain],
        ),
    ];
    // `resolve` reports the colour itself, which is the one key a colour may add
    let without_colors = |args: &[&str]| {
        let mut json = env.json(&root, args);
        if let Some(rows) = json["results"].as_array_mut() {
            for row in rows {
                for key in ["color", "color_256", "id_color"] {
                    row.as_object_mut().unwrap().remove(key);
                    row["entry"].as_object_mut().unwrap().remove(key);
                }
            }
        }
        json
    };
    let before: Vec<_> = commands
        .iter()
        .map(|(args, _)| without_colors(args))
        .collect();
    write_project_color(&root, "fixture", "#123456");
    write_project_color(&colored_other, "other", "#abcdef");
    for ((args, painted), before) in commands.iter().zip(before) {
        let out = env
            .cmd(&root)
            .env("TASKS_FORMAT", "pretty")
            .arg("--color=always")
            .args(*args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        let colored = String::from_utf8(out.stdout).unwrap();
        for prefix in *painted {
            assert!(colored.contains(prefix), "{args:?}: {colored:?}");
        }
        assert_eq!(strip_ansi(&colored), env.pretty(&root, args));
        assert_eq!(without_colors(args), before, "{args:?}");
    }
}

#[test]
fn project_colors_paint_show_groups_and_where_without_moving_json() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let dots = env.init("dots");
    let plain = env.init("plain");
    let id = |v: serde_json::Value| v["id"].as_str().unwrap().to_string();
    let lane = id(env.json(&sci, &["add", "Lane", "--lane"]));
    let child = id(env.json(&sci, &["add", "Child", "--parent", &lane]));
    let dotted = id(env.json(&dots, &["add", "Dotted"]));
    let bare = id(env.json(&plain, &["add", "Bare"]));
    env.json(&sci, &["dep", &child, "--on", &dotted, "--on", &bare]);
    let leaving = id(env.json(&sci, &["add", "Leaving"]));
    let arrived = id(env.json(&sci, &["move", &leaving, "--to", "dots"]));
    env.json(&sci, &["group", "set", "trio", "sci", "dots", "plain"]);
    let commands: Vec<(&std::path::Path, Vec<&str>)> = vec![
        (&sci, vec!["show", &child]),
        (&sci, vec!["show", &lane]),
        (&sci, vec!["show", &leaving]),
        (&dots, vec!["show", &arrived]),
        (&plain, vec!["show", &bare]),
        (&sci, vec!["groups"]),
        (&sci, vec!["where"]),
        (&plain, vec!["where"]),
    ];
    let before: Vec<_> = commands
        .iter()
        .map(|(dir, args)| env.json(dir, args))
        .collect();

    write_project_color(&sci, "sci", "#123456");
    write_project_color(&dots, "dots", "#abcdef");
    let sci_rgb = "\x1b[38;2;18;52;86m";
    let dots_rgb = "\x1b[38;2;171;205;239m";
    let painted = |rgb: &str, text: &str| format!("{rgb}{text}\x1b[0m");
    // an id cell in show's related rows pads inside its style, so it is matched open-ended
    let opens = |rgb: &str, text: &str| format!("{rgb}{text}");
    for ((dir, args), before) in commands.iter().zip(before) {
        let out = env
            .cmd(dir)
            .env("TASKS_FORMAT", "pretty")
            .arg("--color=always")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let colored = String::from_utf8(out.stdout).unwrap();
        assert_eq!(strip_ansi(&colored), env.pretty(dir, args), "{args:?}");
        // the overview opens with the bold title in its project colour, then the id row
        // with the id in its shade
        let overview =
            |heading: &str, title: &str| format!("{}\n\x1b[2mid:", painted(heading, title));
        let id_row = |shade: &str, id: &str| format!(" {}\n", painted(shade, id));
        let sci_heading = "\x1b[1;38;2;18;52;86m";
        let dots_heading = "\x1b[1;38;2;171;205;239m";
        let expected: Vec<String> = match (args[0], args.get(1)) {
            ("show", Some(shown)) if *shown == child => vec![
                overview(sci_heading, "Child"),
                id_row(SCI_ID, &child),
                // the overview's in-lane value; the parent row's id is padded inside its style
                format!("\x1b[0m {}", painted(SCI_ID, &lane)),
                opens(SCI_ID, &lane),
                painted(sci_rgb, "Lane"),
                opens(DOTS_ID, &dotted),
                painted(dots_rgb, "Dotted"),
                opens("\x1b[2m", &bare),
            ],
            ("show", Some(shown)) if *shown == lane => {
                vec![opens(SCI_ID, &child), painted(sci_rgb, "Child")]
            }
            ("show", Some(shown)) if *shown == leaving => vec![painted(DOTS_ID, &arrived)],
            ("show", Some(shown)) if *shown == arrived => vec![
                overview(dots_heading, "Leaving"),
                id_row(DOTS_ID, &arrived),
                painted(SCI_ID, &leaving),
            ],
            ("show", Some(shown)) if *shown == bare => {
                vec![overview("\x1b[1m", "Bare"), id_row("\x1b[2m", &bare)]
            }
            ("show", _) => unreachable!("every show case has its expectations: {args:?}"),
            ("groups", _) => vec![
                painted(sci_rgb, "sci"),
                painted(dots_rgb, "dots"),
                painted("\x1b[2m", "plain"),
            ],
            ("where", _) if *dir == sci.as_path() => vec![painted(sci_rgb, "sci")],
            ("where", _) if *dir == plain.as_path() => vec![painted("\x1b[2m", "plain")],
            _ => unreachable!("every case has its expectations: {args:?}"),
        };
        for piece in expected {
            assert!(
                colored.contains(&piece),
                "{args:?} lacks {piece:?}: {colored:?}"
            );
        }
        if args[0] == "show" && args[1] == child {
            assert!(!colored.contains(&format!("{sci_rgb}Bare")), "{colored:?}");
            assert!(!colored.contains(&format!("{dots_rgb}Bare")), "{colored:?}");
        }
        let mut json = env.json(dir, args);
        if args[0] == "where" {
            // where already reports the color; nothing else moves
            let color = json["project"].as_object_mut().unwrap().remove("color");
            let id_color = json["project"].as_object_mut().unwrap().remove("id_color");
            assert_eq!(color.is_some(), *dir == sci.as_path(), "{json}");
            assert_eq!(id_color.is_some(), color.is_some());
        }
        assert_eq!(json, before, "{args:?}");
    }
}

#[test]
fn project_colors_leave_unresolved_dependencies_in_chrome() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = |v: serde_json::Value| v["id"].as_str().unwrap().to_string();
    let gone = id(env.json(&sci, &["add", "Gone"]));
    let task = id(env.json(&sci, &["add", "Waiting", "--depends", &gone]));
    std::fs::remove_file(sci.join(format!("tasks/{gone}.md"))).unwrap();
    write_project_color(&sci, "sci", "#123456");
    let out = env
        .cmd(&sci)
        .env("TASKS_FORMAT", "pretty")
        .args(["--color=always", "show", &task])
        .output()
        .unwrap();
    assert!(out.status.success());
    let colored = String::from_utf8(out.stdout).unwrap();
    assert!(colored.contains(&format!("\x1b[2m{gone}")), "{colored:?}");
    assert!(colored.contains("  (unresolved)\n"), "{colored:?}");
}

#[test]
fn project_colors_warn_instead_of_failing_on_another_projects_bad_config() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let dots = env.init("dots");
    let id = |v: serde_json::Value| v["id"].as_str().unwrap().to_string();
    let leaving = id(env.json(&sci, &["add", "Leaving"]));
    let arrived = id(env.json(&sci, &["move", &leaving, "--to", "dots"]));
    env.json(&sci, &["group", "set", "pair", "sci", "dots"]);
    write_project_color(&sci, "sci", "#123456");
    write_project_color(&dots, "dots", "#abcdef");
    let bogus = |dir: &std::path::Path, prefix: &str| {
        std::fs::write(
            dir.join("tasks/.config.toml"),
            format!("prefix = \"{prefix}\"\ncolor = \"bogus\"\n"),
        )
        .unwrap()
    };
    let warned = |v: &serde_json::Value, prefix: &str| {
        v["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains(&format!("project {prefix}")))
    };

    bogus(&dots, "dots");
    let shown = env.json(&sci, &["show", &leaving]);
    assert!(warned(&shown, "dots"), "{shown}");
    let groups = env.json(&sci, &["groups"]);
    assert!(warned(&groups, "dots"), "{groups}");
    let out = env
        .cmd(&sci)
        .env("TASKS_FORMAT", "pretty")
        .args(["--color=always", "show", &leaving])
        .output()
        .unwrap();
    assert!(out.status.success());
    let colored = String::from_utf8(out.stdout).unwrap();
    assert!(
        colored.contains(&format!("\x1b[2m{arrived}")),
        "{colored:?}"
    );

    write_project_color(&dots, "dots", "#abcdef");
    bogus(&sci, "sci");
    let next = env.json(&dots, &["next"]);
    assert_eq!(next["next"]["task"]["id"], arrived.as_str(), "{next}");
    assert!(warned(&next, "sci"), "{next}");
    let out = env
        .cmd(&dots)
        .env("TASKS_FORMAT", "pretty")
        .args(["--color=always", "next"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let colored = String::from_utf8(out.stdout).unwrap();
    assert!(
        colored.contains("\x1b[1;38;2;171;205;239mLeaving"),
        "{colored:?}"
    );
    assert!(
        colored.contains(&format!("\x1b[2m{leaving}")),
        "{colored:?}"
    );
}

#[test]
fn project_colors_reset_and_resume_on_wrapped_titles() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    legacy_title_fixture(
        &env,
        &sci,
        "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu",
        &["--tag", "research"],
    );
    write_project_color(&sci, "sci", "#123456");
    let run = |color| {
        let out = env
            .cmd(&sci)
            .env("COLUMNS", "80")
            .args(["--pretty", "--color", color, "list", "--all-projects"])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let colored = run("always");
    let plain = run("never");
    assert_eq!(strip_ansi(&colored), plain);
    let lines: Vec<_> = colored.trim_end().lines().collect();
    assert!(lines.len() > 1, "{colored:?}");
    let title_start = plain.lines().next().unwrap().find("alpha").unwrap();
    for (i, line) in lines.iter().enumerate() {
        let visible = strip_ansi(line);
        assert!(visible.len() <= 80, "{line:?}");
        if i > 0 {
            assert_eq!(visible.len() - visible.trim_start().len(), title_start);
        }
        if visible.contains("[research]") {
            assert!(line.contains("\x1b[2m"), "{line:?}");
        }
        if !visible.trim_start().starts_with("[research]") {
            assert!(line.contains(SCI_HOT_TITLE), "{line:?}");
        }
        assert!(line.ends_with("\x1b[0m"), "reset before newline: {line:?}");
    }
}

#[test]
fn project_colors_reject_invalid_config_values() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    for value in [
        "\"red\"",
        "\"#123\"",
        "\"#12345g\"",
        "\"123456\"",
        "\" #123456\"",
        "\"\"",
        "42",
    ] {
        std::fs::write(
            sci.join("tasks/.config.toml"),
            format!("prefix = \"sci\"\ncolor = {value}\n"),
        )
        .unwrap();
        for args in [
            &["list"][..],
            &["projects"][..],
            &["list", "--all-projects"][..],
            &["init", "--prefix", "sci"][..],
        ] {
            assert_eq!(env.fail(&sci, args), "config", "{value}: {args:?}");
        }
    }
}

#[test]
fn project_colors_survive_reinit_and_rename_and_can_be_removed() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Science"]));
    write_project_color(&sci, "sci", "#123456");
    env.json(&sci, &["init", "--prefix", "sci"]);
    env.json(&sci, &["rename", "sci", "science"]);
    let config: toml::Value = toml::from_str(&env.read(&sci, "tasks/.config.toml")).unwrap();
    assert_eq!(config["color"].as_str(), Some("#123456"));
    assert_eq!(config["prefix"].as_str(), Some("science"));
    assert_eq!(
        env.json(&sci, &["list"])["tasks"][0]["id"],
        id.replace("sci-", "science-")
    );
    let colored = env.pretty(&sci, &["--color=always", "projects"]);
    assert!(
        colored.contains(&format!("{SCI_HOT_TITLE}science\x1b[0m")),
        "{colored:?}"
    );
    std::fs::write(sci.join("tasks/.config.toml"), "prefix = \"science\"\n").unwrap();
    let restored = env.pretty(&sci, &["--color=always", "projects"]);
    assert!(restored.contains("\x1b[2mscience\x1b[0m"), "{restored:?}");
    let listed = env.pretty(&sci, &["--color=always", "list", "--all-projects"]);
    assert!(!listed.contains(SCI_HOT_TITLE), "{listed:?}");
    assert!(!listed.contains(SCI_ID), "{listed:?}");
}

#[test]
fn colored_tables_use_semantic_roles_without_changing_layout() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "Idea", "--status", "idea", "--tag", "later"]);
    env.json(&dir, &["add", "Todo", "-p", "0", "--tag", "now"]);
    let doing = id_of(env.json(&dir, &["add", "Doing"]));
    env.json(&dir, &["start", &doing]);
    let blocked = id_of(env.json(&dir, &["add", "Blocked"]));
    env.json(&dir, &["block", &blocked]);
    let done = id_of(env.json(&dir, &["add", "Done"]));
    env.json(&dir, &["done", &done]);
    let dropped = id_of(env.json(&dir, &["add", "Dropped"]));
    env.json(&dir, &["drop", &dropped]);

    let statuses = [
        "--status", "idea", "--status", "todo", "--status", "doing", "--status", "blocked",
        "--status", "done", "--status", "dropped",
    ];
    let plain = env
        .cmd(&dir)
        .arg("--pretty")
        .arg("list")
        .args(statuses)
        .output()
        .unwrap();
    let colored = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "list"])
        .args(statuses)
        .output()
        .unwrap();
    let plain = String::from_utf8(plain.stdout).unwrap();
    let colored = String::from_utf8(colored.stdout).unwrap();
    assert_eq!(strip_ansi(&colored), plain);
    for code in [
        "\x1b[34m",
        "\x1b[33m",
        "\x1b[31m",
        "\x1b[2;32m",
        "\x1b[2;31m",
    ] {
        assert!(colored.contains(code), "missing {code:?}: {colored:?}");
    }
    assert!(
        colored.contains("\x1b[1;38;2;215;95;215mP0\x1b[0m"),
        "{colored:?}"
    );
    assert!(
        colored.contains(" \x1b[2m[\x1b[0m\x1b[2mnow\x1b[0m\x1b[2m]\x1b[0m"),
        "{colored:?}"
    );

    let plain_ready = env.cmd(&dir).args(["--pretty", "ready"]).output().unwrap();
    let colored_ready = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "ready"])
        .output()
        .unwrap();
    assert_eq!(
        strip_ansi(&String::from_utf8(colored_ready.stdout).unwrap()),
        String::from_utf8(plain_ready.stdout).unwrap()
    );
}

#[test]
fn colored_show_paints_dates_and_priorities_from_the_theme() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Urgent", "-p", "1"]));
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "show", &id])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\x1b[38;2;215;95;215mP1\x1b[0m"), "{text:?}");
    assert!(
        text.contains("\x1b[38;2;0;215;255m"),
        "created today paints: {text:?}"
    );
    assert!(String::from_utf8(out.stderr).unwrap().is_empty());
}

#[test]
fn colored_show_warns_like_list_when_the_palette_lacks_magenta() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Urgent", "-p", "1"]));
    let out = env
        .cmd(&dir)
        .env("TASKS_PALETTE", "fg=#e5e3d7 bg=#13140d cyan=#00d7ff")
        .args(["--pretty", "--color", "always", "show", &id])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\x1b[1mP1\x1b[0m"), "{text:?}");
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("priority colors off: TASKS_PALETTE has no magenta")
    );
}

#[test]
fn pretty_show_and_next_wrap_at_columns_and_json_ignores_it() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let long = "word ".repeat(40);
    let id = id_of(env.json(&dir, &["add", "Wrapped", "-b", long.trim_end()]));
    for command in [vec!["show", id.as_str()], vec!["next"]] {
        let out = env
            .cmd(&dir)
            .env("COLUMNS", "60")
            .arg("--pretty")
            .args(&command)
            .output()
            .unwrap();
        assert!(out.status.success(), "{command:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains("── description"), "{command:?}: {text}");
        assert!(
            text.lines().all(|line| line.chars().count() <= 60),
            "{command:?}: {text}"
        );

        let invalid = env
            .cmd(&dir)
            .env("COLUMNS", "0")
            .arg("--pretty")
            .args(&command)
            .output()
            .unwrap();
        assert_eq!(invalid.status.code(), Some(1), "{command:?}");
        assert!(
            String::from_utf8(invalid.stderr)
                .unwrap()
                .contains("COLUMNS"),
            "{command:?}"
        );

        let json = env
            .cmd(&dir)
            .env("COLUMNS", "0")
            .args(&command)
            .output()
            .unwrap();
        assert!(json.status.success(), "{command:?}: JSON ignores COLUMNS");
        let plain = env.cmd(&dir).args(&command).output().unwrap();
        assert_eq!(json.stdout, plain.stdout, "{command:?}: JSON unchanged");
    }
}

#[test]
fn piped_pretty_show_keeps_notes_on_one_line() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Piped"]));
    let long = "word ".repeat(40);
    env.json(&dir, &["note", &id, long.trim_end()]);
    let text = env.pretty(&dir, &["show", &id]);
    assert!(
        text.contains(&format!("\n    {}\n", long.trim_end())),
        "{text}"
    );
}

#[test]
fn pretty_show_prints_updated_as_the_full_stamp() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Stamped"]));
    env.json(&dir, &["note", &id, "advances the stamp"]);
    let task = env.json(&dir, &["show", &id])["task"].clone();
    let updated = task["updated"].as_str().unwrap().to_string();
    let created = task["created"].as_str().unwrap().to_string();
    let text = env.pretty(&dir, &["show", &id]);
    let updated_line = text
        .lines()
        .find(|l| l.starts_with("updated:"))
        .unwrap_or_else(|| panic!("no updated row: {text}"));
    assert_eq!(
        updated_line,
        format!("updated:  {updated}"),
        "the overview shows the exact stored stamp"
    );
    let created_line = text
        .lines()
        .find(|l| l.starts_with("created:"))
        .unwrap_or_else(|| panic!("no created row: {text}"));
    assert_eq!(
        created_line,
        format!("created:  {}", &created[..10]),
        "created stays date-only"
    );
}

#[test]
fn colored_list_paints_priorities_on_the_magenta_scale() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for (title, priority) in [("One", "1"), ("Two", "2"), ("Three", "3"), ("Four", "4")] {
        env.json(&dir, &["add", title, "-p", priority]);
    }
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    for code in [
        "\x1b[38;2;215;95;215mP1\x1b[0m",
        "\x1b[38;2;163;88;159mP2\x1b[0m",
        "\x1b[38;2;112;78;106mP3\x1b[0m",
        "\x1b[38;2;64;64;56mP4\x1b[0m",
    ] {
        assert!(text.contains(code), "missing {code:?}: {text:?}");
    }
    assert!(String::from_utf8(out.stderr).unwrap().is_empty());
}

#[test]
fn a_palette_without_magenta_warns_only_where_priorities_show() {
    const THREE_KEYS: &str = "fg=#e5e3d7 bg=#13140d cyan=#00d7ff";
    const WARNING: &str = "priority colors off: TASKS_PALETTE has no magenta; add magenta=#rrggbb";
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Urgent", "-p", "1"]));
    env.json(&dir, &["start", &id]);
    env.json(&dir, &["park", &id, "resume the thing"]);

    let list = env
        .cmd(&dir)
        .env("TASKS_PALETTE", THREE_KEYS)
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(list.status.success());
    let text = String::from_utf8(list.stdout).unwrap();
    assert!(text.contains("\x1b[1mP1\x1b[0m"), "bold look: {text:?}");
    assert!(
        text.contains("\x1b[38;2;0;215;255m"),
        "dates still paint: {text:?}"
    );
    let stderr = String::from_utf8(list.stderr).unwrap();
    assert_eq!(stderr.matches(WARNING).count(), 1, "{stderr:?}");

    for args in [&["projects"][..], &["list", "--parked"][..]] {
        let out = env
            .cmd(&dir)
            .env("TASKS_PALETTE", THREE_KEYS)
            .args(["--pretty", "--color", "always"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}");
        assert!(
            String::from_utf8(out.stdout)
                .unwrap()
                .contains("\x1b[38;2;0;215;255m"),
            "{args:?}: dates paint"
        );
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            !stderr.contains("priority colors off"),
            "{args:?}: {stderr:?}"
        );
    }
}

#[test]
fn a_malformed_magenta_is_a_config_error_whenever_set() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let out = env
        .cmd(&dir)
        .env(
            "TASKS_PALETTE",
            "fg=#e5e3d7 bg=#13140d cyan=#00d7ff magenta=purple",
        )
        .args(["list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "config");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("magenta: \"purple\" is not #rrggbb")
    );
}

#[test]
fn colored_show_paints_fields_with_table_roles() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let dep = id_of(env.json(&dir, &["add", "Dep"]));
    let parent = id_of(env.json(&dir, &["add", "Goal"]));
    let id = id_of(env.json(
        &dir,
        &[
            "add",
            "Painted",
            "-p",
            "0",
            "--size",
            "m",
            "--tag",
            "now",
            "--parent",
            &parent,
            "-b",
            // the words a naive whole-text substitution would repaint
            "Body mentioning doing and todo and tags.",
        ],
    ));
    env.json(&dir, &["dep", &id, "--on", &dep]);
    env.json(&dir, &["start", &id]);
    env.json(&dir, &["note", &id, "doing the work"]);
    let task = env.json(&dir, &["show", &id]);
    let owner = task["task"]["owner"].as_str().unwrap().to_string();

    let show = |args: &[&str]| {
        let out = env.cmd(&dir).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?} failed");
        String::from_utf8(out.stdout).unwrap()
    };
    let plain = show(&["--pretty", "show", &id]);
    let colored = show(&["--pretty", "--color", "always", "show", &id]);

    // color is decoration only: the same visible text either way
    assert_eq!(strip_ansi(&colored), plain);
    assert!(
        !plain.contains("\x1b["),
        "--pretty alone stays plain: {plain:?}"
    );
    assert!(
        !show(&["--color", "always", "show", &id]).contains("\x1b["),
        "JSON never carries escapes"
    );

    // painted values take the roles the list table gives the same fields
    for span in [
        format!("\x1b[2m{id}\x1b[0m"),
        "\x1b[33mdoing\x1b[0m".to_string(),
        "\x1b[1;38;2;215;95;215mP0\x1b[0m".to_string(),
        format!("\x1b[2m{owner}\x1b[0m"),
        format!("\x1b[2m{parent}\x1b[0m"),
        format!("\x1b[2m{dep}\x1b[0m"),
        "\x1b[2mnow\x1b[0m".to_string(),
    ] {
        assert!(colored.contains(&span), "missing {span:?}: {colored:?}");
    }
}

#[test]
fn pretty_rows_show_the_parallel_marker_only_when_something_is_marked() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "Plain", "-p", "1"]);

    let out = env.cmd(&dir).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !text.contains("||"),
        "no column when nothing is marked:\n{text}"
    );

    env.json(&dir, &["add", "Marked", "-p", "0", "--parallel"]);
    let out = env.cmd(&dir).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    // `table` ends each row with '\n' and `println!` adds one more, so pretty output
    // always carries a trailing blank line; trim it before counting rows.
    let lines: Vec<&str> = text.trim_end().lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("|| "), "{}", lines[0]);
    assert!(!lines[1].contains("||"), "{}", lines[1]);
    assert_eq!(
        lines[0].find("Marked"),
        lines[1].find("Plain"),
        "titles must start in the same column:\n{text}"
    );

    // The JSON key rides on every summary.
    let v = env.json(&dir, &["list"]);
    let flags: Vec<bool> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["parallel"].as_bool().unwrap())
        .collect();
    assert_eq!(flags, [true, false]);
}

#[test]
fn pretty_rows_show_the_type_letter_only_when_something_recurs() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let plain = id_of(env.json(&dir, &["add", "Plain", "-p", "1"]));

    let out = env.cmd(&dir).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !text.contains(" p "),
        "no column when nothing recurs:\n{text}"
    );

    let sweep = id_of(env.json(&dir, &["add", "Sweep", "-p", "0", "--every", "30d"]));
    let out = env.cmd(&dir).args(["--pretty", "list"]).output().unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = text.trim_end().lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    let sweep_line = lines
        .iter()
        .find(|line| line.contains("Sweep"))
        .unwrap_or_else(|| panic!("recurring task missing:\n{text}"));
    let plain_line = lines
        .iter()
        .find(|line| line.contains("Plain"))
        .unwrap_or_else(|| panic!("plain task missing:\n{text}"));
    assert!(sweep_line.contains(" p "), "{sweep_line}");
    assert!(!plain_line.contains(" p "), "{plain_line}");
    assert_eq!(
        sweep_line.find("Sweep"),
        plain_line.find("Plain"),
        "titles must start in the same column:\n{text}"
    );

    // The letter reads the existing `periodic` object; no `type` key reaches JSON.
    let v = env.json(&dir, &["list"]);
    let sweeps: Vec<&serde_json::Value> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|task| task["id"].as_str() == Some(sweep.as_str()))
        .collect();
    assert_eq!(sweeps.len(), 1, "{v}");
    assert!(sweeps[0].get("type").is_none(), "{:?}", sweeps[0]);
    assert_eq!(sweeps[0]["periodic"]["every"], "30d");
    assert!(
        v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| task["id"].as_str() == Some(plain.as_str())),
        "{v}"
    );
}

#[test]
fn colored_list_paints_dates_by_recency() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // `add` answers {id, action, warnings}; the timestamp is on the record.
    let fresh = id_of(env.json(&dir, &["add", "Fresh"]));
    let today = env.json(&dir, &["show", &fresh])["task"]["updated"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    write_doc(
        &dir,
        "tasks/sci-a00001.md",
        "---\nid: sci-a00001\ntitle: Ancient\nstatus: todo\npriority: 2\ncreated: 2020-01-01T00:00:00Z\nupdated: 2020-01-01T00:00:00Z\ndepends: []\ntags: []\n---\n",
    );
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&format!("\x1b[38;2;0;215;255m{today}\x1b[0m")),
        "today is full cyan: {text:?}"
    );
    assert!(
        text.contains("\x1b[38;2;125;125;115m2020-01-01\x1b[0m"),
        "past the horizon is the old end: {text:?}"
    );
    assert!(
        String::from_utf8(out.stderr).unwrap().is_empty(),
        "a palette from the environment needs no warning"
    );
}

#[test]
fn colored_quiet_paints_the_park_date_by_recency() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Sweep"]));
    as_agent(&env, &dir, "agent-a")
        .args([
            "park",
            &id,
            "run the sweep",
            "--waiting-on",
            "user",
            "--reason",
            "quiet",
            "--minutes",
            "40",
        ])
        .assert()
        .success();
    let today = env.json(&dir, &["show", &id])["park"]["at"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "quiet"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&format!("\x1b[38;2;0;215;255m{today}\x1b[0m")),
        "a park minutes old is full cyan: {text:?}"
    );
    assert!(
        text.contains("\x1b[38;2;163;88;159mP2\x1b[0m"),
        "the brief's priority takes the scale: {text:?}"
    );
    assert!(
        String::from_utf8(out.stderr).unwrap().is_empty(),
        "a palette from the environment needs no warning"
    );
}

#[test]
fn a_palette_without_color_changes_nothing() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "Fresh"]);
    let pretty = env.cmd(&dir).args(["--pretty", "list"]).output().unwrap();
    assert!(!String::from_utf8(pretty.stdout).unwrap().contains('\x1b'));
    let json = env
        .cmd(&dir)
        .args(["--color", "always", "list"])
        .output()
        .unwrap();
    assert!(!String::from_utf8(json.stdout).unwrap().contains('\x1b'));
}

#[test]
fn a_malformed_palette_is_a_config_error_whenever_set() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    for args in [&["list"][..], &["--pretty", "--color", "never", "list"][..]] {
        let out = env
            .cmd(&dir)
            .env("TASKS_PALETTE", "fg=#e5e3d7 bg=#13140d")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "config", "{args:?}");
        let detail = error["error"]["detail"].as_str().unwrap();
        assert!(
            detail.contains("TASKS_PALETTE") && detail.contains("missing cyan"),
            "{args:?}: {detail}"
        );
    }
}

#[test]
fn colored_parked_paints_the_park_date() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = id_of(env.json(&dir, &["add", "Paused"]));
    env.json(&dir, &["start", &id]);
    env.json(&dir, &["park", &id, "resume the thing"]);
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "list", "--parked"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    let today = env.json(&dir, &["show", &id])["task"]["updated"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    assert!(
        text.contains(&format!("\x1b[38;2;0;215;255m{today}\x1b[0m")),
        "{text:?}"
    );
}

#[test]
fn redirected_stdout_without_a_palette_skips_the_query_and_warns() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "Fresh", "-p", "1"]);
    // The harness pipes stdout, which is exactly the redirect the policy covers.
    let out = env
        .cmd(&dir)
        .env_remove("TASKS_PALETTE")
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(!text.contains("38;2"), "no truecolor: {text:?}");
    assert!(text.contains("\x1b[1mP1\x1b[0m"), "P1 stays bold: {text:?}");
    for query in ["\x1b]10", "\x1b]11", "\x1b]4;", "\x1b[c"] {
        assert!(!text.contains(query), "no query bytes {query:?}: {text:?}");
    }
    let warning = String::from_utf8(out.stderr).unwrap();
    assert!(
        warning.contains(
            "theme colors off: the terminal did not report its colors (stdout is not a terminal); set TASKS_PALETTE to supply them"
        ),
        "{warning:?}"
    );
    assert!(!warning.contains("priority colors off"), "{warning:?}");
}

#[test]
fn theme_default_paints_the_builtin_palette() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let fresh = id_of(env.json(&dir, &["add", "Fresh", "-p", "1"]));
    let today = env.json(&dir, &["show", &fresh])["task"]["updated"]
        .as_str()
        .unwrap()[..10]
        .to_string();
    write_doc(
        &dir,
        "tasks/sci-a00001.md",
        "---\nid: sci-a00001\ntitle: Ancient\nstatus: todo\npriority: 2\ncreated: 2020-01-01T00:00:00Z\nupdated: 2020-01-01T00:00:00Z\ndepends: []\ntags: []\n---\n",
    );
    // The helpers set `TASKS_PALETTE` to the built-in's exact colors, so it comes off
    // here: the SGRs below prove the built-in path, not the injected palette.
    let out = env
        .cmd(&dir)
        .env_remove("TASKS_PALETTE")
        .env("TASKS_THEME", "default")
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains(&format!("\x1b[38;2;0;215;255m{today}\x1b[0m")),
        "today is full cyan: {text:?}"
    );
    assert!(
        text.contains("\x1b[38;2;125;125;115m2020-01-01\x1b[0m"),
        "past the horizon is the old end: {text:?}"
    );
    assert!(
        text.contains("\x1b[38;2;215;95;215mP1\x1b[0m"),
        "P1 is the built-in magenta: {text:?}"
    );
    assert!(
        String::from_utf8(out.stderr).unwrap().is_empty(),
        "the built-in palette needs no warning"
    );
}

#[test]
fn the_palette_beats_the_builtin_theme() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "One", "-p", "1"]);
    let out = env
        .cmd(&dir)
        .env("TASKS_THEME", "default")
        .env(
            "TASKS_PALETTE",
            "fg=#e5e3d7 bg=#13140d cyan=#00d7ff magenta=#ff0000",
        )
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\x1b[38;2;255;0;0mP1\x1b[0m"), "{text:?}");
    assert!(
        !text.contains("215;95;215"),
        "the built-in magenta is not used: {text:?}"
    );
}

#[test]
fn an_invalid_theme_fails_even_when_a_palette_would_win() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    // `cmd` already sets the winning `TASKS_PALETTE`; the bad value must still exit 1.
    let out = env
        .cmd(&dir)
        .env("TASKS_THEME", "chartreuse")
        .args(["list"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "config");
    assert!(
        error["error"]["detail"]
            .as_str()
            .unwrap()
            .contains("TASKS_THEME must be terminal or default"),
        "{error}"
    );
}

/// Runs `--pretty --color always list` with stdout and stderr on a fresh pty that is
/// also the child's controlling terminal, and returns everything the child wrote,
/// bounded by a ten-second deadline. Built from `env.raw` so the child keeps the
/// helpers' environment isolation; `TASKS_THEME` is removed first and set only when
/// asked, so a `TASKS_THEME` in the suite's own environment cannot defeat the control.
/// `TASKS_PALETTE` is always removed. Nothing answers the query from the master side,
/// so the control case exercises the query's timeout path.
fn list_on_pty(env: &TestEnv, dir: &std::path::Path, theme: Option<&str>) -> String {
    let mut command = env.raw(dir);
    command
        .env_remove("TASKS_PALETTE")
        .env_remove("TASKS_THEME");
    if let Some(theme) = theme {
        command.env("TASKS_THEME", theme);
    }
    command.args(["--pretty", "--color", "always", "list"]);
    output_on_pty(command)
}

/// Capture a command whose stdout and stderr share a fresh controlling terminal.
fn output_on_pty(mut command: std::process::Command) -> String {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let mut master_fd: libc::c_int = 0;
    let mut slave_fd: libc::c_int = 0;
    // SAFETY: two valid out-pointers; default attributes.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        },
        0
    );
    // Both descriptors are owned from here on, so every path below — panics
    // included — closes them.
    let slave = unsafe { OwnedFd::from_raw_fd(slave_fd) };
    // SAFETY: `slave` is ours; CLOEXEC affects only the child's post-exec image,
    // and the pre-exec closure below runs before it.
    unsafe {
        libc::fcntl(
            slave.as_raw_fd(),
            libc::F_SETFD,
            libc::fcntl(slave.as_raw_fd(), libc::F_GETFD) | libc::FD_CLOEXEC,
        )
    };
    let master = unsafe { OwnedFd::from_raw_fd(master_fd) };
    // Non-blocking before spawn: a failure here involves no child to clean up, and
    // an undetected failure would leave the first read blocking past the deadline.
    // SAFETY: `master` is ours.
    assert_ne!(
        unsafe {
            libc::fcntl(
                master.as_raw_fd(),
                libc::F_SETFL,
                libc::fcntl(master.as_raw_fd(), libc::F_GETFL) | libc::O_NONBLOCK,
            )
        },
        -1,
        "making the master non-blocking failed"
    );
    // Check duplication and own each descriptor before passing it to the command.
    command
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave.try_clone().unwrap()));
    // The closure takes the fd number, not the `OwnedFd`: the descriptor must stay
    // open in the parent until after `spawn`, and the child needs it during
    // pre-exec, before CLOEXEC takes effect.
    let child_slave = slave.as_raw_fd();
    // SAFETY: runs once in the forked child before exec.
    unsafe {
        command.pre_exec(move || {
            // SAFETY: libc calls in the forked child, before exec.
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: `child_slave` is a valid descriptor in the child.
            if libc::ioctl(child_slave, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().unwrap();
    // The child has inherited what it needs; the parent's copy of `slave` must go,
    // and `command` still owns the cloned slave descriptors, so it goes too —
    // otherwise the master never sees EOF and the loop only ends at the deadline.
    drop(slave);
    drop(command);

    let deadline = Instant::now() + Duration::from_secs(10);
    // The deadline is checked every iteration, and the loop ends only when both the
    // output is done (EOF or EIO on the master) and the child has been seen to
    // exit, because either alone can lie: a child can close its stdio and live on,
    // and Linux reads EIO on a master whose slave side is gone.
    type Outcome = Result<(Vec<u8>, Option<std::process::ExitStatus>), String>;
    let outcome = (|child: &mut std::process::Child, master: &OwnedFd| -> Outcome {
        let mut bytes = Vec::new();
        let mut output_done = false;
        let mut status = None;
        loop {
            if Instant::now() >= deadline {
                return Err(format!("the pty child did not finish; wrote {bytes:?}"));
            }
            if !output_done {
                let mut buf = [0u8; 4096];
                // SAFETY: `master` is ours and `buf` outlives the call.
                let n =
                    unsafe { libc::read(master.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
                if n > 0 {
                    bytes.extend_from_slice(&buf[..usize::try_from(n).unwrap()]);
                    continue;
                } else if n == 0 {
                    output_done = true;
                } else {
                    let error = std::io::Error::last_os_error();
                    match error.raw_os_error() {
                        Some(libc::EIO) => output_done = true,
                        Some(libc::EAGAIN) => std::thread::sleep(Duration::from_millis(20)),
                        _ => return Err(format!("reading the master failed: {error}")),
                    }
                }
            }
            if status.is_none() {
                status = child.try_wait().map_err(|error| error.to_string())?;
            }
            if output_done && status.is_some() {
                return Ok((bytes, status));
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    })(&mut child, &master);
    let (bytes, status) = match outcome {
        Ok(pair) => pair,
        Err(message) => {
            // Every post-spawn failure terminates and reaps the child before
            // reporting; `master` and `slave` close through their own drops.
            let _ = child.kill();
            let _ = child.wait();
            panic!("{message}");
        }
    };
    let status = status.unwrap();
    assert!(status.success(), "the pty child failed");
    String::from_utf8(bytes).unwrap()
}

#[test]
fn theme_default_sends_no_osc_query_on_a_terminal() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    env.json(&dir, &["add", "One", "-p", "1"]);

    let theme = list_on_pty(&env, &dir, Some("default"));
    assert!(
        theme.contains("\x1b[38;2;215;95;215mP1\x1b[0m"),
        "painted from the built-ins: {theme:?}"
    );
    assert!(!theme.contains("theme colors off"), "{theme:?}");
    for query in [
        "\x1b]10;?",
        "\x1b]11;?",
        "\x1b]4;5;?",
        "\x1b]4;6;?",
        "\x1b[c",
    ] {
        assert!(!theme.contains(query), "query sent: {query:?}");
    }

    // The control proves the observation can see a query: without `TASKS_THEME` the
    // child asks the terminal (nothing answers) and warns after the timeout.
    let terminal = list_on_pty(&env, &dir, None);
    assert!(
        terminal.contains("\x1b]10;?"),
        "the control queried: {terminal:?}"
    );
    assert!(terminal.contains("theme colors off"), "{terminal:?}");
}

#[test]
fn ready_tree_and_prime_rows_carry_the_project_color() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let goal = id_of(env.json(&sci, &["add", "Goal title", "--lane", "-b", "why"]));
    let child = id_of(env.json(
        &sci,
        &["add", "Child title", "--parent", &goal, "--size", "s"],
    ));
    write_project_color(&sci, "sci", "#123456");
    let paint = SCI_HOT_TITLE;
    // lanes paints its titles from Task 5, which pins it there.
    for args in [vec!["ready"], vec!["tree"], vec!["prime"]] {
        let mut full = vec!["--pretty", "--color", "always"];
        full.extend(args.iter().copied());
        let out = env.cmd(&sci).args(&full).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains(&format!("{paint}Child title")),
            "{args:?}: {text}"
        );
        assert!(
            text.contains(&format!("{SCI_ID}{child}")),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn list_ids_take_the_project_id_shade() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "A task"]));
    write_project_color(&sci, "sci", "#123456");
    let out = env
        .cmd(&sci)
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(&format!("{SCI_ID}{id}")), "{text}");
}

#[test]
fn prime_sections_share_every_fixed_width_when_piped() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let todo = id_of(env.json(&dir, &["add", "Ready one", "--size", "s"]));
    let doing = id_of(env.json(&dir, &["add", "Doing one", "--size", "xl"]));
    env.json(&dir, &["start", &doing]);
    let text = env.pretty(&dir, &["prime"]);
    let line = |id: &str| text.lines().find(|l| l.contains(id)).unwrap().to_string();
    let (a, b) = (line(&todo), line(&doing));
    assert_eq!(
        a.find("Ready"),
        b.find("Doing"),
        "titles align across sections:\n{text}"
    );
}

#[test]
fn parked_rows_paint_ids_in_the_id_shade_and_titles_in_the_project_color() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "Parked title"]));
    write_park(
        &env,
        "sci",
        &id,
        "agent-a",
        "user",
        &sci.display().to_string(),
    );
    let store = env.claim_store("sci");
    let mut parks = std::fs::read_to_string(&store).unwrap();
    parks.push_str("reason = \"quiet\"\nminutes = 40\n");
    std::fs::write(&store, parks).unwrap();
    write_project_color(&sci, "sci", "#123456");
    for args in [vec!["list", "--parked"], vec!["prime"], vec!["quiet"]] {
        let mut full = vec!["--pretty", "--color", "always"];
        full.extend(args.iter().copied());
        let out = env.cmd(&sci).args(&full).output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(&format!("{SCI_ID}{id}")), "{args:?}: {text}");
        assert!(
            text.contains(&format!("{SCI_HOT_TITLE}Parked")),
            "{args:?}: {text}"
        );
    }
}

#[test]
fn lanes_render_as_a_table_and_paint_lane_pick_and_active_rows() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let lane = id_of(env.json(
        &sci,
        &["add", "Lane title", "--lane", "-b", "Lane guidance here."],
    ));
    let pick = id_of(env.json(
        &sci,
        &["add", "Pick step", "--parent", &lane, "--size", "s"],
    ));
    let running = id_of(env.json(
        &sci,
        &["add", "Running step", "--parent", &lane, "--size", "s"],
    ));
    as_agent(&env, &sci, "agent-a")
        .args(["start", &running])
        .assert()
        .success();
    let text = env.pretty(&sci, &["lanes"]);
    // The lane's title is its heading line; the row under it starts with the lane id.
    assert_eq!(text.lines().next(), Some("Lane title"), "{text}");
    assert!(text.lines().nth(1).unwrap().starts_with(&lane), "{text}");
    assert!(
        text.contains("        guide:  Lane guidance here."),
        "{text}"
    );
    write_project_color(&sci, "sci", "#123456");
    let paint = SCI_HOT_TITLE;
    let out = env
        .cmd(&sci)
        .args(["--pretty", "--color", "always", "lanes"])
        .output()
        .unwrap();
    let colored = String::from_utf8(out.stdout).unwrap();
    for span in [
        format!("{SCI_ID}{lane}"),
        "\x1b[1;38;2;18;52;86mLane title".to_string(),
        format!("{SCI_ID}{pick}"),
        format!("{paint}Pick step"),
        format!("{SCI_ID}{running}"),
        format!("{paint}Running step"),
    ] {
        assert!(colored.contains(&span), "{span:?} in:\n{colored}");
    }
}

#[test]
fn activity_modulates_titles_across_pretty_views_without_fading_ids_or_show() {
    fn backdate(dir: &std::path::Path, id: &str) {
        let path = dir.join(format!("tasks/{id}.md"));
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text
            .lines()
            .map(|line| {
                if line.starts_with("created: ") {
                    "created: 2020-01-01T00:00:00Z"
                } else if line.starts_with("updated: ") {
                    "updated: 2020-01-01T00:00:00Z"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(path, text).unwrap();
    }

    fn title_sgr(text: &str, title: &str) -> String {
        let at = text
            .find(title)
            .unwrap_or_else(|| panic!("missing {title}: {text:?}"));
        let before = &text[..at];
        let start = before.rfind("\x1b[").expect("title has an SGR role");
        before[start..].to_string()
    }

    /// The `activity` of the first row with this `id` anywhere in `value`.
    fn activity(value: &serde_json::Value, id: &str) -> Option<f64> {
        match value {
            serde_json::Value::Object(fields) if fields.get("id").is_some_and(|at| at == id) => {
                fields.get("activity").and_then(serde_json::Value::as_f64)
            }
            serde_json::Value::Object(fields) => {
                fields.values().find_map(|child| activity(child, id))
            }
            serde_json::Value::Array(items) => items.iter().find_map(|child| activity(child, id)),
            _ => None,
        }
    }

    let mut env = TestEnv::new();
    let dir = env.init("dots");
    write_project_color(&dir, "dots", "#abcdef");
    let hot = id_of(env.json(&dir, &["add", "Hot active task"]));
    let cold = id_of(env.json(&dir, &["add", "Cold isolated task"]));
    let neighbor = id_of(env.json(&dir, &["add", "Warm neighbor task", "--depends", &hot]));
    let lane = id_of(env.json(
        &dir,
        &["add", "Cold lane task", "--lane", "--origin", "user"],
    ));
    let child = id_of(env.json(&dir, &["add", "Cold lane child", "--parent", &lane]));
    let parked = id_of(env.json(&dir, &["add", "Cold parked task"]));
    let blocker = id_of(env.json(&dir, &["add", "Cold blocker task"]));
    let dependent = id_of(env.json(&dir, &["add", "Cold blocked task", "--depends", &blocker]));
    for id in [
        &cold, &neighbor, &lane, &child, &parked, &blocker, &dependent,
    ] {
        backdate(&dir, id);
    }
    write_park(
        &env,
        "dots",
        &parked,
        "agent-a",
        "user",
        dir.to_str().unwrap(),
    );
    let store = env.claim_store("dots");
    let mut parks = std::fs::read_to_string(&store).unwrap();
    parks.push_str("reason = \"quiet\"\nminutes = 1\n");
    std::fs::write(store, parks).unwrap();

    let hot_sgr = DOTS_HOT_TITLE;
    let base_sgr = "\x1b[38;2;171;205;239m";
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (vec!["list"], &cold, "Cold isolated task"),
        (vec!["search", "task"], &cold, "Cold isolated task"),
        (vec!["ready"], &cold, "Cold isolated task"),
        (
            vec!["sample", "-n", "100", "--older-than", "0d", "--seed", "1"],
            &cold,
            "Cold isolated task",
        ),
        (vec!["tree"], &cold, "Cold isolated task"),
        (vec!["prime"], &cold, "Cold isolated task"),
        (vec!["goals"], &lane, "Cold lane task"),
        (vec!["lanes"], &lane, "Cold lane task"),
        (vec!["list", "--parked"], &parked, "Cold parked task"),
        (vec!["quiet"], &parked, "Cold parked task"),
        (vec!["blockers"], &blocker, "Cold blocker task"),
    ];
    for (args, id, title) in cases {
        let out = env
            .cmd(&dir)
            .args(["--pretty", "--color", "always"])
            .args(&args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains(&format!("{DOTS_ID}{id}")),
            "fixed ID shade in {args:?}: {text:?}"
        );
        let cold_sgr = title_sgr(&text, title);
        assert_ne!(
            cold_sgr, hot_sgr,
            "cold title must fade in {args:?}: {text:?}"
        );
        assert_eq!(strip_ansi(&text), env.pretty(&dir, &args));
        let json = env.json(&dir, &args);
        assert_eq!(activity(&json, id), Some(0.0), "{args:?}: {json}");
        if args == ["list"] {
            assert_eq!(activity(&json, &hot), Some(1.0));
            assert_eq!(activity(&json, &neighbor), Some(0.549));
            assert_eq!(title_sgr(&text, "Hot active task"), hot_sgr);
            let warm_sgr = title_sgr(&text, "Warm neighbor task");
            assert_ne!(warm_sgr, cold_sgr);
            assert_ne!(warm_sgr, hot_sgr);
        }
    }

    env.json(&dir, &["edit", &hot, "--related", &cold]);
    let out = env
        .cmd(&dir)
        .args(["--pretty", "--color", "always", "show", &hot])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(
        title_sgr(&text, "Cold isolated task"),
        base_sgr,
        "show stays unmodulated"
    );

    let plain = env.init("plain");
    let plain_id = id_of(env.json(&plain, &["add", "Plain cold task"]));
    backdate(&plain, &plain_id);
    let out = env
        .cmd(&plain)
        .args(["--pretty", "--color", "always", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        !title_sgr(&text, "Plain cold task").starts_with("\x1b[38;2;"),
        "unassigned project gets no truecolor titles: {text:?}"
    );
    let json = env.json(&plain, &["list"]);
    assert_eq!(activity(&json, &plain_id), Some(0.0), "{json}");
}

#[test]
fn activity_uses_the_same_cross_project_neighborhood_in_list_and_tree() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let dots = env.init("dots");
    write_project_color(&dots, "dots", "#abcdef");
    let hot = id_of(env.json(&sci, &["add", "Hot prerequisite"]));
    let cold = id_of(env.json(&dots, &["add", "Cross project neighbor", "--depends", &hot]));
    let path = dots.join(format!("tasks/{cold}.md"));
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text
        .lines()
        .map(|line| {
            if line.starts_with("created: ") {
                "created: 2020-01-01T00:00:00Z"
            } else if line.starts_with("updated: ") {
                "updated: 2020-01-01T00:00:00Z"
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(path, text).unwrap();

    let color = |args: &[&str]| {
        let out = env
            .cmd(&dots)
            .args(["--pretty", "--color", "always"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        let text = String::from_utf8(out.stdout).unwrap();
        let at = text.find("Cross project neighbor").unwrap();
        let start = text[..at].rfind("\x1b[").unwrap();
        text[start..at].to_string()
    };
    let list = color(&["list", "--all-projects"]);
    let tree = color(&["tree", "--all-projects"]);
    assert_eq!(
        tree, list,
        "both views must use all captured in-scope neighbors"
    );
    assert_ne!(
        tree,
        color(&["tree"]),
        "local scope excludes the foreign prerequisite"
    );
}

#[test]
fn activity_prime_uses_each_claimed_rows_own_checkout() {
    let mut env = TestEnv::new();
    let main = env.init("dots");
    write_project_color(&main, "dots", "#abcdef");
    let (_x_dir, x) = unregistered_checkout("dots");
    let (_y_dir, y) = unregistered_checkout("dots");
    let a = id_of(env.json(&x, &["add", "Active in checkout X"]));
    let b = id_of(env.json(&y, &["add", "Active in checkout Y"]));
    // Each owner has a fresh record; the other checkout has its old copy. Whichever
    // secondary scan is visited first must not supply the other owner's score.
    for (id, source, destination) in [(&a, &x, &y), (&b, &y, &x)] {
        let text = std::fs::read_to_string(source.join(format!("tasks/{id}.md"))).unwrap();
        let text = text
            .lines()
            .map(|line| {
                if line.starts_with("created: ") {
                    "created: 2020-01-01T00:00:00Z"
                } else if line.starts_with("updated: ") {
                    "updated: 2020-01-01T00:00:00Z"
                } else {
                    line
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        std::fs::write(destination.join(format!("tasks/{id}.md")), text).unwrap();
        write_claim(&env, "dots", id, id, true);
    }
    let store = env.claim_store("dots");
    let mut claims: toml::Value =
        toml::from_str(&std::fs::read_to_string(&store).unwrap()).unwrap();
    for (id, checkout) in [(&a, &x), (&b, &y)] {
        claims["claims"][id]["worktree"] = toml::Value::String(checkout.display().to_string());
    }
    std::fs::write(store, toml::to_string(&claims).unwrap()).unwrap();

    let out = env
        .cmd(&main)
        .args(["--pretty", "--color", "always", "prime"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    for title in ["Active in checkout X", "Active in checkout Y"] {
        assert!(
            text.contains(&format!("{DOTS_HOT_TITLE}{title}")),
            "{title} must use its own hot record, independent of scan order: {text:?}"
        );
    }
}

#[test]
fn headers_label_each_table_view_and_leave_json_alone() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    env.json(&sci, &["add", "Ready task", "--size", "s"]);
    let parked = id_of(env.json(&sci, &["add", "Parked task", "--size", "s"]));
    write_park(
        &env,
        "sci",
        &parked,
        "agent-a",
        "user",
        &sci.display().to_string(),
    );
    let store = env.claim_store("sci");
    let mut parks = std::fs::read_to_string(&store).unwrap();
    parks.push_str("reason = \"quiet\"\nminutes = 40\n");
    std::fs::write(&store, parks).unwrap();
    env.json(&sci, &["add", "Lane task", "--lane"]);
    for args in [
        vec!["list"],
        vec!["ready"],
        vec!["list", "--parked"],
        vec!["tree"],
        vec!["search", "task"],
        vec!["prime"],
        vec!["quiet"],
        vec!["lanes"],
    ] {
        let mut full = vec!["--headers"];
        full.extend(args.iter().copied());
        let text = env.pretty(&sci, &full);
        assert!(
            text.lines()
                .any(|line| line.split_whitespace().next() == Some("id")),
            "{args:?}: {text}"
        );
        assert!(
            !env.pretty(&sci, &args)
                .lines()
                .any(|line| line.split_whitespace().next() == Some("id")),
            "{args:?}"
        );
        assert_eq!(env.json(&sci, &full), env.json(&sci, &args), "{args:?}");
        let config = env.home.path().join(".config/tasks/config.toml");
        std::fs::write(&config, "[output]\nheaders = true\n").unwrap();
        assert_eq!(env.pretty(&sci, &args), text, "config default for {args:?}");
        let mut disabled = vec!["--no-headers"];
        disabled.extend(args.iter().copied());
        assert!(
            !env.pretty(&sci, &disabled)
                .lines()
                .any(|line| line.split_whitespace().next() == Some("id")),
            "{args:?}"
        );
        assert_eq!(env.json(&sci, &full), env.json(&sci, &args), "{args:?}");
        std::fs::remove_file(config).unwrap();
    }
}

#[test]
fn claims_is_a_table_whose_only_project_paint_is_the_id_shade() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "A task"]));
    env.json(&sci, &["start", &id]);
    write_project_color(&sci, "sci", "#123456");
    let out = env
        .cmd(&sci)
        .args(["--pretty", "--color", "always", "claims"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains(&format!("{SCI_ID}{id}\x1b[0m")), "{text}");
    assert_eq!(text.matches("38;2;").count(), 1, "{text}");
}

#[test]
fn claims_headers_use_chrome_and_rows_paint_only_the_id_shade() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let id = id_of(env.json(&sci, &["add", "A task"]));
    env.json(&sci, &["start", &id]);
    write_project_color(&sci, "sci", "#123456");
    let out = env
        .cmd(&sci)
        .args(["--pretty", "--headers", "--color", "always", "claims"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let mut lines = text.lines();
    assert!(
        lines.next().unwrap().starts_with("\x1b[2mid\x1b[0m"),
        "{text:?}"
    );
    let row = lines.next().unwrap();
    assert!(row.starts_with(&format!("{SCI_ID}{id}\x1b[0m")), "{row:?}");
    assert_eq!(
        env.json(&sci, &["claims"]),
        env.json(&sci, &["--headers", "claims"])
    );
}

#[test]
fn every_table_view_fits_where_it_can_and_keeps_text_whole_where_it_cannot() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let title = |n: usize| {
        format!("A realistic title number {n} that runs long enough to need wrapping in a table")
    };
    for n in 0..4 {
        let id = legacy_title_fixture(&env, &sci, &title(n), &["--size", "m"]);
        if n % 2 == 0 {
            env.json(&sci, &["start", &id]);
            env.json(&sci, &["park", &id, "finish §3", "--waiting-on", "user"]);
        }
    }
    let views: [&[&str]; 5] = [
        &["list"],
        &["ready"],
        &["list", "--parked"],
        &["prime"],
        &["tree"],
    ];
    let run = |width: &str, args: &[&str]| {
        let out = env
            .cmd(&sci)
            .env("COLUMNS", width)
            .arg("--pretty")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "COLUMNS={width} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    for width in ["80", "120", "236"] {
        let limit: usize = width.parse().unwrap();
        for args in views {
            let text = run(width, args);
            for line in text.lines() {
                assert!(
                    line.chars().count() <= limit,
                    "COLUMNS={width} {args:?}: {line:?}"
                );
            }
        }
    }
    for args in views {
        let text = run("50", args);
        if args == ["tree"] {
            // Too narrow for its table, tree wraps each title under its branch: every line
            // fits and each title still reads whole, in order, across its wrapped lines.
            for line in text.lines() {
                assert!(line.chars().count() <= 50, "COLUMNS=50 tree: {line:?}");
            }
            let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for n in 0..4 {
                assert!(
                    joined.contains(&title(n)),
                    "COLUMNS=50 tree: title {n} lost:\n{text}"
                );
            }
            continue;
        }
        let shown: Vec<usize> = (0..4).filter(|&n| text.contains(&title(n))).collect();
        assert!(
            !shown.is_empty(),
            "COLUMNS=50 {args:?} shows its titles whole:\n{text}"
        );
        for n in 0..4 {
            assert!(
                text.contains(&title(n)) || !text.contains(&format!("number {n} ")),
                "COLUMNS=50 {args:?}: title {n} split:\n{text}"
            );
        }
    }
}

#[test]
fn pretty_claims_name_an_unverifiable_claim() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let other_view = id_of(env.json(&sci, &["add", "Other view", "-p", "2"]));
    let legacy = id_of(env.json(&sci, &["add", "Legacy claim", "-p", "2"]));
    write_claim_in_view(&env, "sci", &other_view, "sandboxed", "0:1");
    write_claim(&env, "sci", &legacy, "legacy", true);
    let path = env.claim_store("sci");
    let mut store: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    store["claims"][&legacy]
        .as_table_mut()
        .unwrap()
        .remove("pid_view");
    std::fs::write(&path, toml::to_string(&store).unwrap()).unwrap();

    let pretty = |args: &[&str]| {
        let out = env
            .cmd(&sci)
            .env("TASKS_FORMAT", "pretty")
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).into_owned()
    };

    let claims = pretty(&["claims"]);
    assert!(
        claims.contains("unverifiable: recorded in another PID view"),
        "{claims}"
    );
    assert!(
        claims.contains("unverifiable: PID view not established when recorded"),
        "{claims}"
    );
    assert!(!claims.contains("stale"), "{claims}");

    let shown_other = pretty(&["show", &other_view]);
    assert!(
        shown_other.contains("someone [sandboxed unverifiable: recorded in another PID view]"),
        "{shown_other}"
    );
    let shown_legacy = pretty(&["show", &legacy]);
    assert!(
        shown_legacy
            .contains("someone [legacy unverifiable: PID view not established when recorded]"),
        "{shown_legacy}"
    );

    let prime = pretty(&["prime"]);
    assert!(
        prime.contains("@someone [sandboxed unverifiable: recorded in another PID view]"),
        "{prime}"
    );
    assert!(
        prime.contains("@someone [legacy unverifiable: PID view not established when recorded]"),
        "{prime}"
    );
}

#[test]
fn pretty_claims_use_the_project_task_id_shade_without_changing_json() {
    let mut env = TestEnv::new();
    let sci = env.init("sci");
    let plain = env.init("plain");
    write_project_color(&sci, "sci", "#123456");
    let known = id_of(env.json(&sci, &["add", "Known"]));
    let unknown = id_of(env.json(&plain, &["add", "Unknown"]));
    write_claim(&env, "sci", &known, "synthetic", true);
    write_claim(&env, "plain", &unknown, "synthetic", true);
    let args = ["--color=always", "claims"];
    let json = env.json(&sci, &["claims"]);
    assert_eq!(json, env.json(&sci, &args));
    let expected = json["claims"].as_array().unwrap();
    assert!(
        expected
            .iter()
            .all(|claim| claim.get("project_color").is_none())
    );
    let pretty = env.pretty(&sci, &args);
    assert!(
        pretty.contains(&format!("{SCI_ID}{known}\x1b[0m")),
        "{pretty}"
    );
    assert!(
        pretty.contains(&format!("\x1b[2m{unknown}\x1b[0m")),
        "{pretty}"
    );
}

#[test]
fn pretty_add_still_prints_the_bare_id() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let out = env
        .cmd(&dir)
        .args(["add", "Pretty", "--pretty"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let id = text.strip_suffix('\n').unwrap();
    assert!(
        id.starts_with("sci-") && !id.contains(char::is_whitespace),
        "{text:?}"
    );
    assert!(
        !text.contains("created") && !text.contains("at"),
        "{text:?}"
    );
}

#[test]
fn pretty_show_prints_origin_after_agent() {
    let mut env = TestEnv::new();
    let dir = env.init("sci");
    let id = run_ok(
        &env,
        &dir,
        &[("CODEX_THREAD_ID", "w"), ("CODEX_SESSION_ID", "r")],
        &[
            "add",
            "Shown",
            "--origin",
            "mixed",
            "--origin-session",
            "claude-code:old",
            "--agent",
            "codex/gpt-6",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let text = env.pretty(&dir, &["show", &id]);
    let lines: Vec<&str> = text.lines().collect();
    let agent = lines
        .iter()
        .position(|l| l.starts_with("agent:"))
        .expect(&text);
    assert!(lines[agent + 1].starts_with("origin:"), "{text}");
    assert!(lines[agent + 1].ends_with("mixed"), "{text}");
    for expected in [
        "codex:w",
        "root session codex:r",
        "origin mixed",
        "origin session claude-code:old",
    ] {
        assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
    }
}
