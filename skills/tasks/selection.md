# tasks: selecting and reading work

Part of the [tasks skill](SKILL.md). Read this file when you are about to file a task (the duplicate check), or `tasks ready`, `next` and `show` are not enough: you filter or search lists, work within a lane or a cross-project goal, read pretty `prime`/`tree` columns or table headers, or read the `quiet`, `goals`, `blockers` or `lanes` reports.

## Pretty views

In `--pretty` (or `TASKS_FORMAT=pretty`), `prime` and `tree` show a compact `work`
column for goals of every origin (`done/total` local descendants and declared pieces,
`-` when committed work is zero, `+N` ideas, and `?N` unresolved declared pieces;
leaves are blank), a
conditional wrapping legend when goals are shown, local-only tree connectors (`├─ `,
`└─ `, `│  `), and bold goal IDs. Pretty task tables mark goals `◆` (lanes `≡`,
recurring records `p`) in their type column. `tree` puts these marks in an unlabeled
column at the far left. JSON shapes and `prime --summary` are unchanged.

For `--pretty` tables shown to the user, `--headers` labels the columns and
`--no-headers` explicitly hides them. Valid `TASKS_HEADERS=true|false` overrides
`output.headers` in the existing user `tasks/config.toml`; explicit flags win and
missing values default false. Invalid supplied config/env still fails. Upgrade
readers before adding new host keys; changing host preferences remains separately
authorized.

## Lists, filters and search

`tasks list` is the wider view: open tasks by priority, or `--sort updated` /
`--sort created` for the most recently touched or added first (`--reverse` flips it).
`-n/--limit <N>` keeps only the first N rows, after every filter and the chosen
order, in every list mode and in `search`.
`--by-project` (pretty only) groups `list` and `search` rows into A–Z project
sections after that order and limit, so it never changes which rows appear; JSON
refuses it with `requires_pretty`.
`list` and `ready` also take `-p/--priority`, `--size`, `--complexity`, `--process`,
and `--origin`, each repeatable: repeats of one of these widen (any of them), and
different flags narrow (all of them). `--size`, `--complexity`, `--process`, and
`--origin` accept `none` for an unset field; `--priority` does not, since every task
has one. `--tag` stays all-of: a task must carry every tag given. `--owner`, `--source`,
and `--parent` take one value, and `--parallel` is a switch. `--parent none` selects
unparented (root) tasks across `list` (every mode), `search`, and `ready` (not `tree`),
follows ambient or explicit project scope without ID routing, and conflicts with
`--under`. `--need` is all-of, like `--tag`. `--complexity` is a selection over the
effective rating, not the session cutoff: a session under a cutoff still picks only
through `ready` and `next`.
On builds whose help lists it, use `--exclude-tag TAG` on `list`, `search`,
`ready` and ordinary `tree`. Repeat it to hide tasks carrying any named tag.
For example, `tasks list --exclude-tag feedback` hides feedback tasks.
On builds whose help lists them, combine `--min-priority N` (P0 through N)
with `--since`, `--until`, and `--date-field` on `list`, `search`, `ready` and
ordinary `tree`. For example, `tasks search parser --since 2h --min-priority 2`
selects recent matches at P0–P2. Bounds accept a UTC date (`YYYY-MM-DD`, whole
UTC day for `--until`), explicit-offset RFC3339 (up to 9 fractional digits),
positive `<n>h`/`<n>d`/`<n>w` back from invocation `now`, `now`, or `unbounded`
(zero durations rejected). Active bounds test `updated` by default;
`--date-field created|updated|completed|closed` requires an active bound.
`completed` uses stored `completed` on `done` tasks only (auto-widening ordinary
`list`/`search`/`tree` to `done` when `--status` is omitted); `closed` uses stored
`closed` or `done` `completed` (never `updated`, auto-widening to `done`+`dropped`);
`created`/`updated` keep the open default pool; `ready` keeps its actionable pool
without widening; `--deferred`/`--parked`/`--pending` accept `created`/`updated`
only. Records missing the applicable stored timestamp (older schema history,
imports, or reopened tasks) fall outside every window. See
[Retrospective queries](../../docs/user-guide.md#retrospective-queries) for live
corpus window recipes.
Filtered tree keeps only matched rows and hoists a match whose direct parent
is absent. A rooted tree limits candidates to the root and its descendants.
`--needs-review` keeps the scope queue (`needs_review: true`), each row carrying a
`review_reason` that `/scope` with no ids draws from:
`unreviewed` ideas, `woken` and `stranded` reviewed ideas (no recorded wait: open
dependency, pending proposal, `awaiting_user`, or future deferral), and `unassessed`
leaf todo or blocked tasks with no process, plus `woken` shelves (closed target/due
checkpoint) and `stranded` shelves (missing checkpoint/unresolved target). Scope
selects unreviewed/woken first, stranded ideas second, unassessed rows third, then
stranded shelves. In `--pretty` tables for a person, those rows carry a leading `*`.
`note --reviewed --awaiting-user` records that a reviewed idea waits on the user;
a re-review with `--reviewed` clears `awaiting_user` unless `--awaiting-user` is given
again, and `--no-reviewed` readmits it with the answer.
`tasks search "<phrase>"` is `list` narrowed to tasks whose title, long title, tldr or body contains the
phrase (a literal, case-insensitive substring by default). Add `--word` to require
a word boundary at both ends of the phrase. Literal search skips notes and takes
every `list` option, so `tasks search "<phrase>" --all-projects` (all open work, including shelves) is the
duplicate check before filing. Decayed tasks (dropped and tagged `decayed`) are not open,
so they leave `list`, `ready`, `next`, `sample` and the review queue; find them with
`tasks list --status dropped --tag decayed` or
`tasks search "<phrase>" --status dropped --tag decayed --all-projects`. A decayed match
can be revived (`tasks revive <id>`) instead of filed again. To search a specific set, give comma-separated registered
prefixes with `--projects`, as in `tasks search uncertainty --projects beliefs,sci`.

When help lists `focus`, use `tasks list --sort focus -n 10`,
`tasks search parser --sort focus -n 10` or `tasks tree --sort focus -n 10`
to see recent attention, `tasks projects --sort focus -n 5` to rank eligible
projects by distinct recent sessions (each session once per project, no spread
or effort; retired and unreachable projects excluded, reachability warnings
kept; `-n` also works on any `projects --sort`), and `--top-projects N` with
`--all-projects` or `--group` on `list` and `search` to narrow the scope to the
N highest-focus projects before filtering or matching text (never widens on an
empty match; reports `top_projects` separately from `focus.omitted`). Filters
come first. The limit cuts the whole ranking once, before grouping or nesting.
Without it all matches remain. Read `score`, `sessions`, `unstamped`,
`unresolved_pieces`, `focus.omitted`, `focus.coverage` and `top_projects`.
Worker sessions count and note-only conversations are missed. See
[focus order](../../docs/queries.md#focus-order). Defaults and pickers stay
unchanged without opt-in; omit focus for special list modes, ranked search and
dependency trees, and omit `--top-projects` on single-project scopes or
`search --projects`.

For recall across fields, check that `tasks search --help` lists `--ranked`,
then try `tasks search --ranked "parser archive" --all-projects`. Keep the
verbatim filing check above. Any term can match across titles, tldr, body,
tags and logical notes including archives. Newer park boilerplate can match.
This is lexical matching with ASCII words and code identifiers. Stop words
alone return no hits. Filters choose the pool first. For closed work use
`tasks search --ranked parser --status done -n 10`. The default is five hits
globally. `-n` replaces it. Read `matched_fields` for evidence and compare
`score` only within a query and pool. Direct dependency warnings cover returned
rows only. Scope, scan and review warnings remain. Omit `--word`, `--sort`,
`--reverse`, `--pending`, `--parked`, `--waiting-on`, `--periodic` and `--deferred`
when ranking.

## Goals and lanes

A parent must be in the same project, so a goal whose pieces live in other projects
declares them with `tasks edit <goal> --piece <id>`: each piece is also a dependency,
and declaring one makes the record a goal, so it leaves `ready` and reaches `prime`'s
closeout when its effective members and direct dependencies close. A cross-project hub that only holds
foreign work as `depends`, without declared pieces, is still a leaf: `ready` offers it
once those close, for the closeout; rate it as that closeout (usually `--process
direct`), which also takes it out of the `needs_review` queue.
A lane (`lane: true`) is a goal too, even before it has children, and every row names
its lane in `in_lane` (the nearest lane at or above it). A session committed to one
lane picks with `tasks next --under <lane>`; `--under` also narrows `list` and `ready`
to descendants at any depth, while `--parent` stays direct children. Without `--under`,
`next` keeps its priority order. `tasks lanes` answers what can run in parallel: each
lane is `ready` with its pick, `held` on an exclusive need, `waiting` with its causes,
`paused`, or `empty`.

## Reports

`tasks quiet` lists work parked waiting for the run conditions it declared (an idle
host, a TTY, exclusive records, closed or quiescent sessions) across every registered
project, priority first, as resume briefs with the checkout to open; `-n 1` is the
top of the queue, and `--project <prefix>`
or `--group <name>` narrows it. It is the person's bedtime
view, not a picker: resume an entry by opening a session in the checkout it names
and running `tasks start <id>` there. Each entry shows its `requires` badges and, when
it pins refs, a `[STALE]` (invalidated) or `[?]` (unknown) flag from its `validity`.
A `job:` line names what blocks its bound declaration, or `undeclared`; `tasks quiet-check
<id>` prints every row for one task, parked or claimed.
Filters all apply together: `--overnight` keeps runs an unattended session can carry
out here tonight (no person present, no desktop session, not every harness session
closed, this host covered, no invalidated pin); `--require <cond>` (repeatable, in
`park --require`'s grammar) keeps runs declaring every condition; `--host <name>`
keeps runs that cover that host; `--stale` keeps only invalidated entries and
`--valid-only` drops them. `--stale` conflicts with `--valid-only` and `--overnight`.
`tasks goals` is the person's goals report, not a picker: user or mixed-origin
goals across registered projects (`--project <prefix>` or `--group <name>` narrows
it; `--all-projects` is the default), grouped by canonical project prefix A–Z and
then newest subtree activity. `--sort activity` gives global newest activity;
`--sort priority` gives P0 first, then newest activity. `--reverse` reverses all
keys within each section; open goals stay before closed ones. Progress counts
descendants and declared pieces: `work` is done/total, `+N` counts ideas, `deps` is
satisfied/total prerequisites outside the goal's members (descendants and declared pieces), and `?N` counts unresolved targets (never
satisfied). Fully satisfied dependency sets remain visible as N/N. These pretty
fractions do not change JSON's open/total/unresolved fields; only array order
follows the selected sort. Pretty output is the table alone (no tldr rows, sort
line or key); `tasks goals --help` explains the sort orders, the columns and
counters, the attention flags, and that park and claim evidence behind `stalled`
and `you` is this host's. Titles clip with `…` at available width, capped at 80 display cells;
JSON and `show` retain full titles. Headers remain optional. `--closed` adds goals
closed in the last 14 days in a final section, ordered by closure date within the
selected mode, with the closure date in the `active` column. When filing a goal the
user described, set `--origin user` (or `mixed`) so it appears there.
`tasks blockers` ranks root blockers, the open prerequisites waiting on no other
ranked row, by the committed work (todo, doing, blocked) that depends on them,
directly or transitively, then by what each alone clears (`-n` defaults to 20;
`--project`, `--group` or `--all-projects` widen the dependents counted). A blocker
waiting on a ranked row counts through it: JSON lists it after the roots with
`counted_through`. It is a report, not a picker, and `ready`/`next` keep their order.
Read `coverage.complete` first: a partial scan (unfollowed out-of-scope paths,
unresolved references, unreachable projects) gives lower-bound counts and observed
ranks. `dependencies_cleared_direct_count` and `committed_cleared_count` are never
readiness or permission. Goals are structural only (lanes, records with children,
and records that declare pieces); a childless cross-project hub without declared
pieces counts as work. Park and claim evidence is this host's. `attention: user` needs a
recorded wait, so record an approval gate with `park --waiting-on user --reason
approval` (or `note --reviewed --awaiting-user` on a reviewed idea) rather than only
in prose; a declared need is a resource, not an approval. How long a blocker has
blocked is not measured yet.
