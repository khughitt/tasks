# tasks: feedback

Part of the [tasks skill](SKILL.md). Read this file when you file a `tasks feedback` report, or triage reports in a project that accepts them.

## Feedback

A report about a project's tooling goes to the project that owns it, from any checkout or
from outside every project, in one command:

    tasks feedback --project <owner> "<short title>" --tldr "<one line about the tool>" --category <friction|gap|idea|positive> [--long-title "<full wording>"] [-b "<command, error kind, what you expected>"]

File it at the moment it happens: the tool got in the way (`friction`), could not do
something you needed (`gap`), gave you an idea (`idea`), or worked notably well
(`positive`). `--project` is required and names any registered, reachable, unretired
project (every such project accepts feedback by default). Your agent instructions may
say when to report and list the shared-tooling owners and their scopes. The report lands as an
`idea` in the owner's registered checkout (committed there when the owner sets
`[git] commit`), tagged `feedback`, the category,
and `from:<your prefix>` (`from:unregistered` outside every project; a linked checkout
reports its project's prefix). Describe the tool, not the project: no repository names, file
paths, people, or project content. Pass `--origin` and `--origin-session` as for `add`
(the scoped-task entry under **Task operations** in SKILL.md): a report that relays only the user's words is `user` even when
you filed it unprompted, and `mixed` only when you also added an ask of your own. Do not
manually commit in the owner's repository and do not triage your own report. If `ambiguous` comes
back, rerun with `--recur <id>` to join the listed entry or `--new` to insist. `--body`
detail is kept verbatim on a new entry; recurrence appends it as a single-line note, so
on recurrence it must be one line. Keep the
returned id in a note if the outcome matters to your task; `tasks show <id>` works from
any registered project.

### In a project that accepts feedback

Every registered, reachable, unretired project accepts feedback by default. An optional
`[feedback]` table with a one-line `scope` in `tasks/.config.toml` declares the shared
tooling the project owns for routing:

    [feedback]
    scope = "<what this project owns, for someone deciding where a report goes>"

Ideas tagged `feedback` with no triage note are unreviewed reports: read each, and redact
anything that describes a project rather than the tool with `tasks edit` (history keeps
the original). Ideas tagged `feedback` are the triage queue; scope, drop, or promote them like any other idea and
record the outcome in a note. Drop a misfiled report with a note naming the owner it
belongs to. `check` holds `feedback`, the categories, and any `from:<prefix>` or
`from:unregistered` as defined
on feedback records in every project, whatever the tag dictionary says.
