mod activity;
mod attachments;
mod blockers;
mod blockers_text;
mod catalogue;
mod claims;
mod cli;
mod clipboard;
mod codex_model;
mod commands;
mod complete;
mod complexity;
mod conditions;
mod config;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the decay plan wires its readers in steps; this goes when they land"
    )
)]
mod decay;
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the decay plan wires its readers in steps; this goes when they land"
    )
)]
mod decayed;
mod decisions;
mod defer;
mod dependency;
mod doc_fetch;
mod ellipsis;
mod entries;
mod error;
mod filter;
mod follows;
mod forest;
mod format;
mod frontmatter;
mod git;
mod goals;
mod growth;
mod halt;
mod hierarchy;
mod history;
mod holds;
mod hooks;
mod hq_palette;
mod inventory;
mod lanes;
mod link;
mod locations;
mod membership;
mod migrating;
mod model;
mod moving;
mod multipart;
mod native;
mod needs;
mod output;
mod palette;
mod park_wait;
mod periodic;
mod pidview;
mod pieces;
mod pin;
mod present;
mod prime_summary;
mod proposal;
mod provenance;
mod query;
mod recent;
mod recipe;
mod record_commit;
mod records_sync;
mod recovery;
mod refs;
mod registry;
mod related;
mod relay_cli;
mod rename;
mod repo;
mod resolve;
mod retained;
mod review;
#[cfg(test)]
mod rollover;
mod scope;
mod shorthand;
mod show_text;
mod similarity;
mod staged;
mod stale;
mod state_store;
mod style;
#[cfg(test)]
mod surface;
mod table;
mod tags;
mod time;
mod tombstone;
mod when;
mod whoami;
mod written;

use clap::error::{ContextKind, ContextValue, ErrorKind};
use clap::{CommandFactory, Parser};
use output::Format;
use std::io::{IsTerminal, Write};

/// Write to a stream and flush, reporting whether it landed.
///
/// The flush is explicit: a piped stdout is block-buffered, so for output smaller than the
/// pipe buffer the write lands in the buffer and the failure surfaces only at the flush --
/// which, left implicit at process exit, is performed and its error discarded.
fn write_to(mut stream: impl Write, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    stream.write_all(text.as_ref())?;
    stream.flush()
}

/// stderr, with a reader that has gone away treated as an ordinary end of output. A
/// diagnostic we cannot deliver must not become a panic, and must not change the exit code
/// the command earned -- so unlike stdout, nothing here inspects the error.
fn to_stderr(text: &str) {
    let _ = write_to(std::io::stderr().lock(), text);
}

/// A usage error in the shape the shared CLI vocabulary asks for: the problem on one
/// line, then the usage line. clap's own rendering spreads the same content over blank
/// lines, indented continuations, tips, and a `--help` pointer. Fold the continuations
/// and tips into the problem line so stderr has at most two lines.
fn usage_error(error: &clap::Error) -> String {
    let rendered = error.render().to_string();
    let mut lines = rendered.lines();
    let mut problem = lines.next().unwrap_or("error: usage").to_string();
    let mut usage = None;
    for line in lines {
        if line.starts_with("Usage:") {
            usage = Some(line);
        } else if usage.is_none() && line.starts_with(' ') {
            problem.push(' ');
            problem.push_str(line.trim());
        }
    }
    // Clap suppresses its separator tip when it suggests a similar option.
    if error.kind() == ErrorKind::UnknownArgument
        && error.get(ContextKind::SuggestedArg).is_some()
        && let Some(ContextValue::String(arg)) = error.get(ContextKind::InvalidArg)
    {
        problem.push_str(&format!(
            " tip: if this is a positional value, use '-- {}'",
            arg.escape_debug()
        ));
    }
    match usage {
        Some(usage) => format!("{problem}\n{usage}\n"),
        None => format!("{problem}\n"),
    }
}

/// The viewer's local calendar day at the rendering instant.
fn render_today(render_clock: &dyn Fn() -> ::time::OffsetDateTime) -> ::time::Date {
    let render_now = render_clock();
    match time::local_date(render_now) {
        Ok(today) => today,
        Err(error) => {
            to_stderr(&format!("{}\n", output::render_error(&error)));
            std::process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    // A fenced request must be parsed and confined before the hook or completion
    // dispatch can run a child. Clap parsing itself starts no subprocess.
    let fence_arg = args.iter().any(|arg| {
        let bytes = arg.as_encoded_bytes();
        bytes == b"--claim-fence-v1" || bytes.starts_with(b"--claim-fence-v1=")
    });
    if !fence_arg {
        if let Some(code) = commands::hooks::try_run(&args) {
            std::process::exit(code);
        }
        // Must run before anything writes to stdout. Returns immediately unless
        // TASKS_COMPLETE is set, so an ordinary run pays one getenv.
        clap_complete::CompleteEnv::with_factory(cli::Cli::command)
            .var("TASKS_COMPLETE")
            .complete();
    }
    run(&args, &::time::OffsetDateTime::now_utc);
}

/// One invocation after hook and completion dispatch. `render_clock` is read once, when
/// pretty output paints dates: its local day is today for the date scale. Tests supply a
/// fixed instant here; nothing else reads the clock for presentation.
fn run(args: &[std::ffi::OsString], render_clock: &dyn Fn() -> ::time::OffsetDateTime) {
    let cli = match cli::Cli::try_parse_from(args) {
        Ok(cli) => cli,
        // Help and version on stdout at exit 0, and the full help a bare `tasks` earns on
        // stderr at exit 2: exactly as clap prints them.
        Err(error)
            if !error.use_stderr()
                || error.kind()
                    == clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand =>
        {
            error.exit()
        }
        Err(error) => {
            to_stderr(&usage_error(&error));
            std::process::exit(2);
        }
    };
    if let cli::Command::Start {
        id,
        claim_fence_v1: Some(fence),
        ..
    } = &cli.command
        && let Err(error) = fence.confine(id)
    {
        to_stderr(&format!("{}\n", output::render_error(&error)));
        std::process::exit(1);
    }
    // clap checks a conflict within one command's arguments; a global given before the
    // command and its rival after it land in different commands, so the pair is checked
    // here, whatever the placement.
    if cli.json && cli.pretty {
        let error = cli::Cli::command().error(
            clap::error::ErrorKind::ArgumentConflict,
            "the argument '--json' cannot be used with '--pretty'",
        );
        to_stderr(&usage_error(&error));
        std::process::exit(2);
    }
    if cli.headers && cli.no_headers {
        let error = cli::Cli::command().error(
            clap::error::ErrorKind::ArgumentConflict,
            "the argument '--headers' cannot be used with '--no-headers'",
        );
        to_stderr(&usage_error(&error));
        std::process::exit(2);
    }
    if let cli::Command::Identity {
        action:
            cli::IdentityAction::Refresh {
                prefixes,
                from: Some(_),
                ..
            },
    } = &cli.command
        && prefixes.len() > 1
    {
        let error = cli::Cli::command().error(
            clap::error::ErrorKind::ArgumentConflict,
            "--from accepts at most one prefix",
        );
        to_stderr(&usage_error(&error));
        std::process::exit(2);
    }
    let format = match Format::resolve(
        cli.json,
        cli.pretty,
        std::env::var("TASKS_FORMAT").ok().as_deref(),
    ) {
        Ok(format) => format,
        Err(error) => {
            to_stderr(&format!("{}\n", output::render_error(&error)));
            std::process::exit(1);
        }
    };
    if format != Format::Json {
        let summary_error = match &cli.command {
            cli::Command::Prime { summary: true, .. } => Some(error::Error::SummaryRequiresJson),
            cli::Command::Show { summary: true, .. } => Some(error::Error::ShowSummaryRequiresJson),
            _ => None,
        };
        if let Some(error) = summary_error {
            to_stderr(&format!("{}\n", output::render_error(&error)));
            std::process::exit(1);
        }
    }
    if format == Format::Json
        && let Some(error) = cli.command.pretty_only_error()
    {
        to_stderr(&format!("{}\n", output::render_error(&error)));
        std::process::exit(1);
    }
    let tasks_color = match std::env::var("TASKS_COLOR") {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(value)) => {
            to_stderr(&format!(
                "{}\n",
                output::render_error(&error::Error::Config(format!(
                    "TASKS_COLOR must be valid UTF-8, got {value:?}"
                )))
            ));
            std::process::exit(1);
        }
    };
    if !matches!(
        &cli.command,
        cli::Command::Records {
            action: cli::RecordsAction::Route { .. }
        }
    ) && let Err(error) = records_sync::route::check_enrollment()
    {
        to_stderr(&format!("{}\n", output::render_error(&error)));
        std::process::exit(1);
    }
    let host = if matches!(
        &cli.command,
        cli::Command::Attachments { .. } | cli::Command::Records { .. }
    ) {
        None
    } else {
        match config::HostConfig::load() {
            Ok(host) => Some(std::sync::Arc::new(host)),
            Err(error) => {
                to_stderr(&format!("{}\n", output::render_error(&error)));
                std::process::exit(1);
            }
        }
    };
    let headers = match &host {
        Some(host) => match host.resolve_headers(
            cli.headers,
            cli.no_headers,
            std::env::var_os("TASKS_HEADERS").as_deref(),
        ) {
            Ok(headers) => headers,
            Err(error) => {
                to_stderr(&format!("{}\n", output::render_error(&error)));
                std::process::exit(1);
            }
        },
        None => false,
    };
    let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
    let color_mode =
        match style::ColorMode::resolve(cli.color.as_deref(), tasks_color.as_deref(), no_color) {
            Ok(mode) => mode,
            Err(error) => {
                to_stderr(&format!("{}\n", output::render_error(&error)));
                std::process::exit(1);
            }
        };
    let palette = match std::env::var("TASKS_PALETTE") {
        Ok(value) => match palette::Palette::parse(&value) {
            Ok(palette) => Some(palette),
            Err(error) => {
                to_stderr(&format!("{}\n", output::render_error(&error)));
                std::process::exit(1);
            }
        },
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(value)) => {
            to_stderr(&format!(
                "{}\n",
                output::render_error(&error::Error::Config(format!(
                    "TASKS_PALETTE must be valid UTF-8, got {value:?}"
                )))
            ));
            std::process::exit(1);
        }
    };
    let theme = match std::env::var("TASKS_THEME") {
        Ok(value) => match palette::ThemeSource::parse(&value) {
            Ok(source) => Some(source),
            Err(error) => {
                to_stderr(&format!("{}\n", output::render_error(&error)));
                std::process::exit(1);
            }
        },
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(value)) => {
            to_stderr(&format!(
                "{}\n",
                output::render_error(&error::Error::Config(format!(
                    "TASKS_THEME must be valid UTF-8, got {value:?}"
                )))
            ));
            std::process::exit(1);
        }
    };
    let text_sizing = match &host {
        Some(host) => {
            match host.resolve_text_sizing(std::env::var_os("TASKS_TEXT_SIZING").as_deref()) {
                Ok(mode) => mode,
                Err(error) => {
                    to_stderr(&format!("{}\n", output::render_error(&error)));
                    std::process::exit(1);
                }
            }
        }
        None => style::TextSizing::Never,
    };
    let stdout_is_terminal = std::io::stdout().is_terminal();
    let stdout_painter = style::Painter::new(color_mode, format, stdout_is_terminal);
    let sizing = style::text_sizing_on(
        text_sizing,
        format,
        color_mode,
        stdout_is_terminal,
        stdout_painter.enabled(),
        std::env::var("TERM").ok().as_deref(),
        std::env::var_os("TMUX").is_some(),
    );
    let stdout_painter = stdout_painter.with_text_sizing(sizing);
    let stderr_painter = style::Painter::new(color_mode, format, std::io::stderr().is_terminal());
    let width = if format == Format::Pretty {
        table::terminal_width()
    } else {
        Ok(None)
    };
    // Read commands can report their warnings before a width error. Reject it before
    // writers run, so a presentation error cannot follow a successful mutation.
    if let Err(error) = &width
        && !output::defers_width_error(&cli.command)
    {
        to_stderr(&format!("{}\n", output::render_error(error)));
        std::process::exit(1);
    }
    match commands::run(cli, host, format, stdout_painter.enabled()) {
        Ok(out) => {
            if let output::Output::RawStream(mut stream) = out {
                let warnings = output::pretty_warnings(&stream.warnings, &stderr_painter, None);
                let mut stdout = std::io::stdout().lock();
                let mut buf = vec![0u8; attachments::blob::cache::CHUNK_BYTES];
                let copy_res = (|| -> std::io::Result<()> {
                    use std::io::{Read, Seek, SeekFrom, Write};
                    stream.obj.file.seek(SeekFrom::Start(0))?;
                    loop {
                        let n = stream.obj.file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        stdout.write_all(&buf[..n])?;
                    }
                    stdout.flush()
                })();
                if let Err(error) = copy_res
                    && error.kind() != std::io::ErrorKind::BrokenPipe
                {
                    to_stderr(&warnings);
                    to_stderr(&format!(
                        "{}\n",
                        output::render_error(&error::Error::Io(format!(
                            "failed writing to stdout: {error}"
                        )))
                    ));
                    std::process::exit(1);
                }
                to_stderr(&warnings);
                return;
            }
            let raw = match &out {
                output::Output::Doc(doc) => Some((doc.body.as_bytes(), &doc.warnings)),
                output::Output::Raw(raw) => Some((raw.bytes.as_slice(), &raw.warnings)),
                _ => None,
            };
            if let Some((bytes, warnings)) = raw {
                let warnings = output::pretty_warnings(warnings, &stderr_painter, None);
                if let Err(error) = write_to(std::io::stdout().lock(), bytes)
                    && error.kind() != std::io::ErrorKind::BrokenPipe
                {
                    to_stderr(&warnings);
                    to_stderr(&format!(
                        "{}\n",
                        output::render_error(&error::Error::Io(format!(
                            "failed writing to stdout: {error}"
                        )))
                    ));
                    std::process::exit(1);
                }
                to_stderr(&warnings);
                return;
            }
            // A clean `check` says nothing in JSON mode: it ends every project's pre-commit
            // hook, the exit status carries the verdict, and nothing parses an empty
            // report. Pretty mode still prints `ok` for a person at a terminal.
            // A host with nothing to take up gets no notice in either mode: the
            // SessionStart hook relays whatever `notices` prints.
            let silent = (format == Format::Json
                && matches!(&out, output::Output::Check(check)
                    if check.errors.is_empty() && check.warnings.is_empty() && check.growth.is_none()))
                || matches!(&out, output::Output::Notices(n) if n.notices.is_empty());
            let meta = out.meta();
            let mut theme_warning = None;
            let stdout_painter = if stdout_painter.enabled() && meta.needs_theme {
                // Redirected stdout is never queried: a pager may be reading the same
                // terminal (docs/user-guide.md).
                let resolved =
                    palette::resolve(palette, theme, std::io::stdout().is_terminal(), || {
                        palette::Palette::query(palette::QUERY_TIMEOUT)
                    });
                match resolved {
                    Ok(palette) => {
                        let painter = stdout_painter
                            .with_recency(style::Recency::new(render_today(render_clock), &palette))
                            .with_title_scale(style::TitleScale::new(&palette))
                            .with_tree_scale(style::TreeScale::new(&palette));
                        match palette.magenta {
                            Some(magenta) => painter
                                .with_priority_scale(style::PriorityScale::new(magenta, &palette)),
                            None => {
                                if meta.shows_priority {
                                    theme_warning = Some(palette::NO_MAGENTA_NOTICE.to_string());
                                }
                                painter
                            }
                        }
                    }
                    Err(reason) => {
                        theme_warning = Some(palette::unavailable_notice(&reason));
                        stdout_painter
                    }
                }
            } else {
                stdout_painter
            };
            // Printed after the output, so a long list is not pushed down and the warnings
            // sit next to the prompt; an exit before the output still prints them.
            let warning_list = if format == Format::Pretty {
                let mut warnings = meta.warnings;
                warnings.extend(theme_warning);
                warnings
            } else {
                Vec::new()
            };
            let layout = if format == Format::Pretty {
                match width {
                    Ok(width) => table::Layout { width, headers },
                    Err(error) => {
                        to_stderr(&output::pretty_warnings(
                            &warning_list,
                            &stderr_painter,
                            None,
                        ));
                        to_stderr(&format!("{}\n", output::render_error(&error)));
                        std::process::exit(1);
                    }
                }
            } else {
                table::Layout::default()
            };
            let warnings = output::pretty_warnings(&warning_list, &stderr_painter, layout.width);
            let rendered = output::render(&out, format, &stdout_painter, &layout);
            let written = if silent {
                Ok(())
            } else {
                write_to(std::io::stdout().lock(), format!("{rendered}\n"))
            };
            match written {
                Ok(()) => {}
                // The reader closed the pipe -- `tasks show <id> | head`. That is an
                // ordinary end of output, not a failure, and falling through rather than
                // exiting here leaves the exit code the command earned intact below.
                Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => {}
                Err(error) => {
                    to_stderr(&warnings);
                    to_stderr(&format!(
                        "{}\n",
                        output::render_error(&error::Error::Io(format!(
                            "failed writing to stdout: {error}"
                        )))
                    ));
                    std::process::exit(1);
                }
            }
            to_stderr(&warnings);
            if let output::Output::Check(check) = &out
                && !check.errors.is_empty()
            {
                std::process::exit(1);
            }
            if let output::Output::BlobCheck(check) = &out
                && matches!(check.state, "missing" | "unknown" | "corrupt")
            {
                std::process::exit(1);
            }
            if let output::Output::Register(register) = &out
                && register.results.iter().any(|row| row.outcome == "error")
            {
                std::process::exit(1);
            }
            if let output::Output::IdentityRefresh(refresh) = &out
                && refresh.results.iter().any(|row| row.outcome == "error")
            {
                std::process::exit(1);
            }
        }
        Err(error) => {
            to_stderr(&format!("{}\n", output::render_error(&error)));
            std::process::exit(1);
        }
    }
}
