# Using tasks

Type: guide; document types 1.
This guide covers choosing and recording work, with the [task model](task-model.md), [configuration](configuration.md)
and [ownership protocol](ownership.md) for the detailed contracts.

Tasks stores work as Markdown records and prints JSON by default. Start with the
[README](../README.md) for installation; use `tasks --help` and
`tasks <command> --help` for the complete command and flag catalogue.

## Record work and choose a next action

Run `tasks init --prefix demo` in a project, then:

```sh
tasks add "Investigate the failing import" --status idea --origin user
tasks list
tasks ready
tasks next
tasks prime
```

Use the id returned by `add` in later commands. A prefix contains two to eight
lowercase letters/digits and starts with a letter; its suffix is six lowercase
hex digits. Positional ids accept trailing periods/commas copied from prose.
Stored ids and references are strict. Full ids can route to registered projects;
suffixes and unique title/id shorthand use the command's scope.

Scope an idea before committing to work: give it a concrete outcome, priority
(`0` highest through `4`), size (`xs` through `xl`), complexity (`low`, `mid`,
`high`) and process (`direct` or `planned`). These assessments are independent;
missing values mean unassessed. `add` accepts initial `idea` or `todo` status;
use lifecycle commands for later transitions. `edit` changes fields or opens an
editor when no field arguments are supplied. Prefer the CLI to editing records.

```sh
tasks edit demo-abcdef --status todo --size s --complexity low --process direct
tasks start demo-abcdef
tasks note demo-abcdef "Reproduced with an empty input"
tasks done demo-abcdef "Verified the corrected behavior"
```

Give a task a title of a few words and a one-line `--tldr` of up to 160 display
cells. `add`, `feedback` and `edit --title` refuse titles over 48 display cells
with `title_too_long`. Keep full wording in `--long-title` so matching can still
find it.

```sh
tasks add "Goal headings" --tldr "Scaled lane and goal headings in pretty output"
tasks feedback --project tasks "Slow listing" --category friction --tldr "Listing large projects takes several seconds"
tasks edit demo-abcdef --title "Goal headings" --long-title "Make lanes and goals stand out in pretty output"
tasks edit demo-abcdef --no-tldr
```

`add` and `feedback` warn with `tldr_missing` when `--tldr` is omitted.
`tasks check` reports `title_too_long` and `tldr_missing` on open records as warnings.
Sourced `add` reuses a task whose title or long title equals either supplied
title. Feedback recurrence compares both title fields and keeps the existing
record's titles and tldr when it matches. `search` also matches long titles and tldrs.
Pretty views never print long titles; `show` prints the tldr under the title in the
project's ID shade (dim without a project colour), and `goals` leaves it out (JSON
keeps it). Writing either key moves the record to format 3
([task model](task-model.md#identity-and-physical-format)).

`start` establishes a host-local work claim and records an advisory owner.
Starting a goal with local descendants in `todo`, `blocked`, or `doing` also
suggests `tasks ready --under <goal-id>` to find eligible work. The claim is on
the goal you started.
`park` records an actionable continuation and releases the active claim without
changing status. Read [ownership](ownership.md) before takeover, release or
automation. Parking with `--reason dependency` binds the park to live open `depends`
edges and/or (for `--waiting-on agent`) a foreign open decision via
`--on-decision <task>:<uuid>`:

```sh
tasks dep <id> --on <prereq>
tasks park <id> "<next step>" --reason dependency
tasks park <id> "<next step>" --reason dependency --on-decision <other-task>:<decision-uuid>
```

`prime` and `list --parked` show the reconciled wait status (`wait` in JSON; e.g.
`recorded dependencies met`, open prerequisite ids, watched decision state, or a cycle
path in `--pretty`) without mutating any record or claim store. While an
`awaited_decision` is open or unknown, `ready`, `next`, and `lanes` hold the task from
agent pickup even if its `depends` list is empty or already closed; `user` dependency
parks stay user-held regardless of wait state. `block` records an explicit obstacle; dependencies alone do not
change a task's status. `drop` closes abandoned work. Reopen a done or dropped
nonrecurring task with `edit --status todo` before starting it again (a decayed
task returns with `revive`; see [task lifetimes](#task-lifetimes-and-decay)); a recurring
done task can be started directly for its next occurrence. A moved record is a
redirect to its successor, not editable work.

A quiet park (`--reason quiet --minutes <n>`) queues prepared work for a window and
declares what that window needs with repeatable `--require`: `idle`, `user-present`,
`tty`, `wayland`, `records-exclusive`, `sessions-idle=all`, `sessions-exited=<harness>`,
`stop-service=<name>` and `host=all|<name>`. With none it needs an idle host and no
person. Any park may add `--pin <ref>@<commit>[:<path>,...]` to record the ref it was
prepared against; the park shows a `validity` that turns `invalidated` when the ref moves
(or, with paths, when those paths change). `tasks quiet` lists the queue with a
`requires` column and a `[STALE]` or `[?]` flag, and narrows it with `--overnight` (runs
an unattended session can carry out on this host tonight), `--require`, `--host`, `--stale`
and `--valid-only`:

```sh
tasks park <id> "<next step>" --reason quiet --waiting-on user --minutes 40 \
  --require idle --require tty --pin main@1a2b3c4:src/engine
tasks quiet --overnight --pretty
tasks quiet --stale
```

When the job really needs a fixed local main, agree on a
[merge hold](ownership.md#acquire-refresh-and-release) first. For example,
`--pin "refs/heads/main@$base+hold=$hold"` names the full ID of a blocked
`merge-hold` task related to the run in the target's detached records.
Both `show` and `quiet` identify the hold. Check it before starting and
before each read, even if the pin is valid. Re-park older exact quiet main
pins with the agreed hold or choose watched paths. Check for open holds
before integrating and close yours after the final read or on cancellation.

`next`, `ready` and lanes skip a park whose pin is invalidated, and `start` refuses it
with `park_invalidated`; `tasks start <id> --force --reason "<why>"` starts past it and
notes the override. See [ownership](ownership.md#acquire-refresh-and-release) for the full grammar.

For a goal, `prime` offers closeout when its direct dependencies and effective
members are closed. Both the offer and `done` follow children and foreign pieces
through done subgoals and stop at dropped ones. If a foreign piece is offline,
the warning `G has unresolved goal members: H -> B` names the goal G and
the declaration to check. Restore access or deliberately waive it with
`done --force`. A membership cycle warning gives its path, for example
`G has a membership cycle: X -> Y -> X`. The result names
the waived work. Cycles and read failures still require repair. The writer
rechecks even after an offer. See [goal completion](task-model.md#goal-completion).
`drop` refuses open descendants and has no force override. A `halt` tag on open
work prevents lower-priority starts in that project without an explicit override;
`prime` reports halts. See the [task model](task-model.md#lifecycle).
Session integrations can use the [hook subscribers](hooks.md) to report held claims
and registered halts. They are read-only protocol commands; configuring a route
requires its own qualification and activation.

## Select work without losing context

`ready` selects due `todo` leaves and due completed recurrences whose dependencies
are satisfied, excluding
held work, busy lanes and unavailable exclusive resources. A closed dependency
is satisfied; an unresolved dependency is a warning and cannot establish
readiness. `next` first resumes the most recent eligible agent-waiting park, then
falls back to ready order, under the applicable picker gates. A parked idea can
be returned to resume scoping; it is not scoped implementation work. With no
eligible choice the result is `next: null`. Priority, size and creation/id tie
breakers keep ordinary ready selection deterministic.
`prime` also shows where the project has been active. Its `recent` array
contains up to three distinct goals or standalone tasks with dated activity in
the past 14 days. Each task contributes to its outermost local parent below its
enclosing lane, or to itself when it stands alone. The row names that goal or
task. If a descendant supplied the latest event, `latest_task` names it.
`last_activity` and the event counts describe the contributing task. Use
`tasks recent` for individual task rows and `tasks goals` for goal progress,
including declared work in other projects.

Use `tasks recent` to see what happened before choosing work. It returns up to
ten tasks with recorded activity in the past 14 days, newest event first. For
example, `tasks --pretty recent --since 2w -n 5` shows up to five rows. Use
`--since 0d` to include all recorded dates through now. The current
project is the default; `--project`, `--group` and `--all-projects` select the
same scopes as other reads. Each JSON row includes its task ID, status, title,
tags, first body sentence, parent, latest activity time and counts by event
kind. The log uses lifecycle timestamps and retained notes. Generated
bookkeeping and a changed `updated` timestamp alone contribute no activity.
Historical reopens without a recorded event have no date to display.

Repeated values of one filter generally widen selection. Different filters
narrow it. Repeated `--tag` and `--need` require all named values. An explicit
status filter replaces a read command's default pool. `none` selects an absent
size, complexity, process, origin or parent. `--parent none` selects unparented
(root) tasks across `list` (every mode), `search` and `ready`, follows ambient or
explicit project scope without ID routing, and cannot be combined with `--under`.
`--under` selects a parent's descendants.
Literal source, plan and reference strings do not change project routing.

Use `--exclude-tag TAG` on `list`, `search`, `ready` and ordinary `tree` to hide
tasks with that tag. Repeat the option to hide tasks carrying any named tag.
Combine it with `--tag` on list, search or ready to require tags and exclude
others in the same query.

```sh
tasks list --tag cli --exclude-tag feedback --exclude-tag archived
tasks tree --exclude-tag feedback
```

Use `--min-priority N` on `list`, `search`, `ready` and ordinary `tree`
to select P0 through N. A repeated `--priority` selects any of its values
within that threshold.

```sh
tasks search parser --since 2h --min-priority 2
tasks ready --date-field completed --until 7d
tasks tree --min-priority 3 --since 2h
```

`--since` includes its lower bound. `--until` excludes its upper instant or
includes the entire UTC day when given a bare date. Both accept a UTC date
(`YYYY-MM-DD`), an RFC3339 timestamp with an explicit offset and up to nine
fractional digits, a positive duration (`2h`, `5d`, `2w`) measured back from the
command's invocation, `now`, or `unbounded` to disable that side. Zero durations
(`0h`, `0d`, `0w`) are rejected; use `now` for the current instant or `unbounded`
to remove a bound.

The default timestamp is `updated`. An active (non-`unbounded`) bound can use
`--date-field created|updated|completed|closed`; passing `--date-field` without an
active bound fails early. The field leaves display and sort choices independent.
`completed` uses stored `completed` on `done` tasks only. `closed` uses stored
`closed` and falls back to stored `completed` on `done` tasks (never `updated`).
Records missing the applicable stored timestamp — whether from older schema history,
imports or reopening (which clears both `completed` and `closed`) — fall outside
every date window; counting every historical closure requires event history. For
ordinary `list`, `search` and `tree`, `completed` auto-widens the default pool to
`done` and `closed` auto-widens to `done` and `dropped` when `--status` is omitted,
while `created` and `updated` keep the open default pool. An explicit `--status`
must include at least one status that can carry the field. `ready` permits all four
fields within its existing actionable pool without widening. `--deferred`,
`--parked` and `--pending` accept `created` and `updated` on the task record and
reject `completed` and `closed`. See [Retrospective queries](#retrospective-queries)
for live corpus window recipes.

Filtered `tree` keeps each match under its direct parent when that parent
also appears. Other matches appear as roots and retain their stored parent
in JSON. A positional ID limits candidates to that task and its descendants.
`--all` widens the eligible pool, and `--status` can select closed tasks with
or without `--all`. Dependency and frontier views use their own selection and
reject the record filters.

`--by-project` groups pretty `list` and `search` output into one section per
project, headed by its prefix and ordered A–Z by canonical prefix. The order,
`--reverse` and `-n` apply to the whole selection first, so the switch never
changes which tasks appear, and `--reverse` never reorders the sections. Fixed
columns line up across sections. It works with `--periodic`, `--deferred` and
`--parked`; a park key that is not a task id appears last, under
`unresolved (invalid id)`. JSON stays flat: under JSON output the switch is
refused with `requires_pretty` before anything is read, and `--pending` rejects it.

```sh
tasks --pretty list --all-projects --by-project -n 20
tasks --pretty search claim --all-projects --by-project
```

`TASKS_MAX_COMPLEXITY` hides higher-rated and unassessed tasks from `ready`,
`next` and `prime`; `--max-complexity` overrides a valid environment setting for
one supported call. `TASKS_WITHOUT` is a comma-separated list of needs the
session cannot meet. `--without` adds to it and must name a need declared in
scope; unknown environment names have no effect. Reports include hidden counts.
These are selection constraints, not permission to perform a host operation.

Use `list`, `search`, `show`, `tree`, `dep`, `tags` and `sample` to inspect and
organize records. `graph --format mermaid` or `dot` renders dependency edges in
work order, plain by default. Passing `--activity` adds static activity styling
to both Mermaid and DOT exports without changing task selection, ordering or
scalar JSON views: stronger fill and label text (bold at the top band) show
recent direct work on the task, while a heavier outline (`#626262` at width 1, 3
or 5) shows activity one hop away. Scores run once over the full local scan
before hiding closed tasks, so a heavy outline can come from a hidden closed
prerequisite or a non-dependency neighbor (`parent`, children, siblings,
`related`, `wake_on`). Uncolored projects fall back to neutral `#808080`. JSON
keeps the `GraphOut` envelope with styled source in `text`; pretty output prints
the same source without terminal control codes (`tasks --pretty graph --activity
> graph.mmd`). Styled Mermaid source over 50,000 UTF-16 units appends a warning
advising `--format dot` for large graphs while keeping the full source. Read
commands do not acquire claims or perform lifecycle transitions.

Use `tasks tags` to see how many selected tasks carry each tag. It counts open
tasks by default.

In a multi-project `tasks tags` usage row, a meaning appears when all projects
contributing matching tasks agree on it. If those projects disagree, including
when only some define the tag, the meaning is null and the row has a warning
listing the contributor groups. When all contributors lack a definition, the
meaning is null and there is no conflict warning.

To see the effective definitions for the current project,
including unused tags, run `tasks tags --definitions`. An explicit
`--project PREFIX` selects a registered project. Definitions mode accepts
neither `--status` nor a multi-project scope.

The pretty output identifies the project's checking mode. The JSON response
includes `checked`, sorted `definitions`, and `warnings`. For example, a response
abbreviated to one definition is:

~~~json
{
  "checked": false,
  "definitions": [
    {
      "tag": "question",
      "meaning": "An open question to investigate or answer.",
      "origin": "shared",
      "color": "#ffe08c"
    }
  ],
  "warnings": []
}
~~~

The origin is `shared` or `project`, according to where the meaning comes from.
The effective color is a lowercase `#rrggbb` string when set. See
[configuration](configuration.md#tag-definitions) for how local overrides are resolved.

`tasks search` matches a literal, case-insensitive substring in the title, long
title, tldr or body by default. Use `tasks search --word "new tab"` to require a
word boundary at both ends of the phrase. A text edge or a neighboring character
other than a Unicode alphanumeric character or underscore counts as a boundary.
For example, `--word tab` matches `Tab` and `tab-completion`.

When you remember only parts of a task, try
`tasks search --ranked "parser archive" --all-projects`. Check for `--ranked`
in `tasks search --help` first on older installations. Each term can match
independently in the short or long title, tldr, body, notes (including archived
notes) and tags. Identifiers such as `src/filter.rs` contribute both the path
and its components. Quote flags after `--`, as in
`tasks search --ranked -- "--all-projects"`.

Ranking uses BM25 with a bonus for an exact phrase in the short title, tldr or
body. Words are ASCII letters and digits. Common stop words and single letters
are ignored, so a query such as `the` returns no rows. This is lexical search.
It does not infer synonyms or read attachment contents. It skips lifecycle
markers and attachment records. Newer park options can still match as note text.

Filters choose the pool before scoring. Open tasks are the default. Use
`tasks search --ranked parser --status done -n 10` for completed work.
The default limit is five across all projects. `-n` replaces it, and
`--pretty --by-project` groups the results after the cut. Each result adds
`score` and `matched_fields`. Compare scores only for the same query and pool.
JSON retains full precision. Pretty output rounds to three decimal places.
Direct dependency warnings cover only returned tasks. Scope, scan and review
warnings can still appear at `-n 0`.

Ranked search conflicts with `--word`, `--sort`, `--reverse`, `--pending`,
`--parked`, `--waiting-on`, `--periodic` and `--deferred`.
Keep using literal search for the verbatim check before filing.

Use `tasks --json show ID --summary` for a single task in at most 12,288 stdout
bytes, including the final newline. It preserves the body, ownership, resolved
links, inventory and warnings. The view keeps the creation note when present and
fits whole recent notes in stored order. `summary.notes` counts total, shown and
omitted notes, including archived history. `summary.complete` means every note is
present.

For decisions that depend on omitted history, run the `summary.full` argument
array and direct stdout to a file, or repeat the same JSON command without
`--summary` (for example, `tasks --json show ID > task.json`). This is a fresh
read. If required detail alone exceeds the limit, the command returns
`show_summary_too_large` and the same full-read method applies.

### Retrospective queries

Compare tasks created, closed, completed or updated over a UTC calendar window or
rolling lookback directly against live records:

```sh
# Tasks created in November 2026 across all projects (include closed tasks too)
tasks list --all-projects --date-field created --since 2026-11-01 --until 2026-11-30 \
  --status idea --status todo --status doing --status blocked --status shelved --status done --status dropped

# Tasks closed (done + dropped) in November 2026 (pool auto-widens to done + dropped)
tasks list --all-projects --date-field closed --since 2026-11-01 --until 2026-11-30

# Successful completions only, sliced by origin
tasks list --all-projects --date-field completed --since 7d --origin user

# Due recurring tasks whose previous completion is older than 7 days
tasks ready --date-field completed --until 7d

# Unparented (root) open tasks updated in the last 48 hours
tasks list --parent none --since 48h

# What changed in the last 2 hours across the hierarchy
tasks tree --since 2h
```

`--date-field created` preserves `list`'s open-only default pool when `--status` is
omitted; pass explicit `--status` values when counting tasks created in the window
that have since closed. `--date-field closed` uses stored `closed` when present and
falls back to stored `completed` on `done` tasks (never `updated`); `--date-field
completed` matches `done` tasks by stored `completed` only. Records missing the
applicable stored timestamp — whether from older schema history, imports or reopening
(which clears both `completed` and `closed`) — fall outside every date window and
require event history to count.

## Goals, lanes and dependencies

`parent` expresses same-project containment. A task with children is a goal;
it does not become ready itself. `depends` expresses execution order and may
cross projects. Neither relation implies the other, and cycles are refused.
`show` lists the tasks that depend on the shown one as `dependents` (pretty
`dependent` rows), open and closed. Plain `show` finds those in its own project;
`show --all-projects` also searches every reachable registered project, such as a
hub goal elsewhere that depends on a cross-project piece. `next` uses its own scope.
In pretty `show` and `next`, each linked task appears once with its relationship
labels to the right of its ID. A linked task sits under its direct parent when
that parent is also linked. The shown task stays outside this list. On narrow
terminals, relationship labels, weights and titles wrap under the ID with guides
that connect siblings. Unresolved links remain visible.

`goals` reports user or mixed-origin goals and their members across registered
projects (`--project` and `--group` narrow which goals are listed; `--all-projects`
is the default; done goals are left out unless `--closed` adds those closed in the
last 14 days). A goal's members are its descendants plus its declared `pieces` and
their members, in any project ([task model](task-model.md#goal-pieces)); they are
read through the registry whatever the scope, so narrowing never changes a row's
numbers. Dependency counts are reported separately and do not redefine the goal's
intended scope. Declare a foreign task part of a goal with `tasks edit <goal> --piece
<id>` (or `add --piece`), which also adds the dependency; `--rm-piece` unmarks one and
keeps the dependency, `--no-pieces` unmarks all, and `dep --rm` removes both.

The default `goals --sort project` groups canonical project prefixes A–Z, then
shows newest activity (the newest update on the goal or any member).
`--sort activity` instead ranks all goals by activity; `--sort priority` ranks P0
first, then activity. Open ties use work total descending and id ascending.
`--reverse` reverses every key, including ties, within each open/closed section;
it never moves closed goals ahead of open ones. Under `--closed`, closed rows use
closure dates instead of activity and tie on id, without a descendant-total key.
Sorting applies to JSON array order too; no JSON fields or counts change.

Pretty progress uses separate aligned columns: `work` is done/total committed
descendants and declared pieces, `+N` counts ideas, `deps` is satisfied/total distinct
prerequisites outside the membership, and `?N` counts unresolved prerequisites,
including declared pieces no record answers (`unres` with headers).
Work includes done, todo, doing and blocked members, excluding the goal itself,
ideas, shelved, dropped and moved tasks. Dependency satisfied count is total minus
open minus unresolved; unknown targets never count as satisfied. Fully satisfied
sets remain visible as N/N, and rows without prerequisites show a dash. JSON keeps
its existing open/total/unresolved fields. Optional counter columns appear only
when a category exists anywhere in the displayed open and closed report.

Pretty `goals` prints only the table (and, under `--closed`, the divider before
closed rows): the sort orders, the column and counter key, the attention flags in
their colours, and the note that parks and claims are this host's evidence are in
`tasks goals --help` instead. Long titles end in `…` to fit the available space, capped at 80
display cells. Attention (`stalled` in yellow, `blocked` in red, `you` in bold
red), then secondary counters, then core metadata move into labelled row
details as space tightens. `COLUMNS` overrides the attached terminal width and must
be a positive integer; when stdout width is unknown (a pipe), the view uses 100
columns. JSON and `tasks show <id>` preserve full titles. Project colors and
`--color always` do not change width budgets.

Pretty `prime` (across `closeout`, `lanes`, `roadmap`, `ready` and `doing`) and
`tree` also reserve a left-aligned `work` column for goals of every origin,
including childless lanes, childless declared-piece hubs and closed ancestors of
open work; leaf rows leave `work` blank, and `list`, `ready`, `search`, `parked`
and standalone `lanes` keep their existing columns. Each goal cell uses the same
full membership before display filtering (hidden completed children and foreign
declared-piece subtrees still count, and selecting `tree <id>` keeps the goal's
full counts while starting at depth zero): `4/7`, `4/7 +3`, or `-` / `- +3` when
committed work is zero, plus `?N` (`- ?1`, `- +3 ?1`) for distinct unresolved
declared-piece targets encountered during the membership walk. Unlike `goals`,
`prime` and `tree` do not walk ordinary `depends` for `work`, so `?N` reflects
missing declared pieces only; `doing` goals read from another claimed checkout use
that checkout's scan. Tree containment stays local to each project (foreign pieces
contribute to `work` without becoming local child nodes), drawn with three-cell
guides (`├─ `, `└─ `, `│  `, `   `) decided after display filtering. Rails continue
alongside wrapped rows. When the table is too wide for the terminal, `tree` and
`prime`'s roadmap put metadata below each task and wrap titles under their branch.
Very deep rows keep the nearest guides that fit alongside the ID. IDs stay whole
in the output so they can be copied even when the terminal soft-wraps them.
Standalone tasks and subtrees whose parent is missing appear below the main
tree. In `prime`, standalone ready tasks appear in Ready and other ungrouped
tasks follow the roadmap. The **Ungrouped tasks** heading aligns with the task
IDs and uses lane heading size. Within a subtree, branches with visible children
come before sibling leaves, with each group keeping its existing order.
When any displayed goal is present, a wrapping legend
at the bottom explains `work`, local containment in `prime`, and the `+N` and
`?N` markers when present. Empty trees stay empty and leaves-only views omit
the legend. Work metadata is
computed only for resolved pretty output (`--pretty` or `TASKS_FORMAT=pretty`);
JSON shapes and `prime --summary` are unchanged.

Pretty task tables (`list`, `ready`, `tree`, `prime`'s rows) mark each row's type
in one column using `≡` for a lane, `◆` for any other goal (a record with children
or declared pieces), and `p` for a recurring record. `tree` places this column at
the far left and leaves its heading blank. The column appears only when some row
needs it.


`related` expresses non-blocking informational links and may name foreign task
ids. It does not affect readiness, review, lanes or blocker ranking. Pretty
`show` and `next` list one row per canonical task ID under `links`. Retired
prefix spellings group under the canonical ID even when the target is unreachable.
A move tombstone and its successor keep separate rows.

Each row shows its roles, ID, status, priority, size, complexity, process,
updated date, and full title. The weight columns use the list table's spellings
(`P2  m  low  direct`) with `-` for an unset field; an unresolved target's row
leaves them blank. Roles and
rows follow this order, with the highest-precedence role setting the row position
and ties keeping the order within that role. The order is `parent`, `piece`,
`depends on`, `dependent`, `wake on`, `follows`, `followed by`, `child`,
`source`, and `related`. A piece covers its dependency role. A row shows
`related` only when it has no other role. Long role lists and titles wrap under
their own columns when the table fits. On narrower terminals, each row wraps
with indented continuation lines.

Resolved rows use the target's live status and recency-colored `updated` date
(`YYYY-MM-DD`). An unresolved row shows `?` for status and `(unresolved)` for
its title, with a blank date. JSON keeps separate relationship fields and their
existing ID spellings.

`follows` means: this task continues work arising from
one or more earlier tasks. `source` remains its filing origin, and `related` an
informational citation. Follows does not require an earlier task to close or change
readiness, review or completion. Existing source/related links are not converted.
Show and next display outgoing follows links to foreign, moved and unresolved
targets. They also display direct incoming `followed by` links, including closed follow-ups.
Plain show searches its local scan, and `show --all-projects` every reachable
registered project; next uses its existing group/all-project scope.
No incoming row means none found in that readable scope. After a move, the view
matches the focal work’s verified move history; old/new ids agree only over the
same complete scan and history. Incomplete history warns once and keeps direct
matches. A moved follower appears only through its in-scope live successor.
After a cross-project move, use `show --all-projects` so followers in the old
and new projects are both in scope.

Set it explicitly with repeatable `add --follows REF` or `edit --follows REF`.
Remove one with `edit ID --rm-follows REF`, or all with `edit ID --no-follows`.
The same target cannot be added and removed in one write; clear conflicts with both.
New self, missing or moved links refuse atomically (use a moved task's live successor).
Editor changes follow the same validation. An unchanged unreachable list survives
unrelated saves. Source/title reuse of add writes nothing; edit the returned task
if it needs follows. Body/source/concerns text never infers follows.

A new task filed from a brief can keep `--source docs/notes/brief.md` and name
multiple predecessors with `--follows`. A normal plan constituent uses `--parent`,
not follows merely because it came from a design. Existing source/related values
are not retyped or backfilled.

A lane is a goal marked `--lane`: its descendant tree is one stream of work.
Lanes cannot nest. A live claim in a lane makes sibling work in that lane busy.
`--parallel` marks work assessed safe alongside other parallel work; it does
not bypass dependencies, claims, lanes or resource requirements.
`lanes` explains the derived state and causes for each lane.

Needs come from the project's declared vocabulary. Exclusive needs share a
host-wide namespace: matching names in different projects refer to the same
resource. Claims reserve exclusive needs; advisory needs do not serialize work.
See [configuration](configuration.md#project-settings).

### Cross-project prerequisites

```sh
tasks tree app-000001 --deps --pretty
```

`--deps` requires a task ID. Each row below the root follows either a `child`
or a `dependency` edge. Read down to find rows with `pick_up available on this
host`. Held rows show their reasons, such as a defer date or a park waiting
on a person or host. A doing row can show that its park evidence is unknown here. A row
marked `(reference)` points to the same ID's expanded row elsewhere in the
tree. An `unresolved` row marks a dependency whose target could not be reached.
Add `--all` to follow branches through done and dropped tasks. By default,
the walk stops at those branches and omits them. See the
[dependency tree contract](task-model.md#dependency-tree) for JSON and routing.

### Next actions for one goal

```sh
tasks tree app-000001 --deps --frontier --pretty
```

Use the frontier when several branches share a prerequisite. If two reviews
both depend on drafting a replacement plan, the plan appears once with both
reviews under **advances**. A separate date hold stays under **Waits** even
after the plan closes. A quiet park visible on this host can name the idle
window a person needs to provide and the work it advances. If a doing task's
resume evidence is missing here, the report shows the uncertainty and the
affected work.

Actions include starting or resuming a task, assessing an idea or unassessed
leaf, reconsidering a shelf, answering a user request and closing an eligible
goal. Read the evidence on each row and check **Waits** before acting. An
action can move a branch forward while other conditions still hold it.
Use the [frontier JSON contract](task-model.md#next-action-frontier) when
consuming this read programmatically.

## Review, waits and recurring work

`tasks show ID` includes actions for the current record in JSON, with who can
take each action and evidence for any blocker, plus `decisions[]` for named human
decisions. Pretty `show` leaves the actions out: its links, parked and decisions
sections carry the blockers a person acts on. Use `tasks list --pending` or `tasks search QUERY --pending` for the
canonical oldest-first queue of open named human decisions and legacy waits
(with explicit `coverage`). Open, answer, or withdraw named decisions with
`tasks decision open|answer|withdraw`; accepting a `drop` binds to the displayed
scope via `--seen-scope` and drops the task atomically, `approval` binds to an
exact commit or SHA-256 artifact pin, and `question` answers via `--reply`.
Open `drop` decisions hold execution, `assess`, and `curate`; open `question`
decisions hold `assess` and `curate`; open `suggestion` and `approval` decisions
hold `curate`. Use `tasks list --actions` or `tasks search QUERY --actions` when
you need the action explanation on rows. Default listings retain their usual
shape. Action explanations use the current host's claims and parks, and the
seven-day sample window. [Read-only actions](task-model.md#read-only-actions)
documents the JSON fields.

`reviewed` says an idea has been considered. Derived `needs_review` reasons are
`unreviewed`, `woken`, `stranded` and `unassessed`. Reviewed ideas with a recorded
user wait, future deferral, pending proposal, or open/unresolved dependency wait
quietly; a re-review (`--reviewed`) clears `awaiting_user` unless `--awaiting-user`
is given again. Once waits clear, new closure/deferral evidence can wake them; an idea
with no supported wait or wake evidence is stranded. Unassessed `todo`/`blocked`
leaves need review when process is absent, except lanes. Use the scope skill for
the review workflow rather than treating the mark as an execution decision.

Plain notes preserve the review marker and its timestamp. `note` reminds you
when the idea explicitly awaits the user. Use `note --no-reviewed` to record
new evidence or an answer and return the idea to the review queue.

`shelve <id> "<wake condition>" --defer 30d [--wake-on <id>]...` sets aside open
work with a required future review checkpoint and optional wake targets. Shelves
remain open and visible in ordinary list/search, while execution pickers and roadmap omit
them. A shelved dependency still blocks open dependents and triggers `check`'s
`shelved_dep` warning: replace the shelf with a dependency on the awaited task when
one exists, unshelve or drop the edge when the wait is no longer intended, or retain
both the shelf and the warning when the recorded wake condition is an intentional
wait no task can stand for (a note does not suppress the warning). Any currently closed wake target or due date wakes review; missing targets
still warn. Without a valid checkpoint or with an unresolved target, a shelf is
stranded unless due/closed evidence already wakes it. Reads never unshelve it;
`unshelve` returns it to an unreviewed idea. Wake edges are independent of execution
dependencies. Shelve open descendants before shelving a goal. Renewing a shelf
replaces its whole checkpoint/target pair; edit cannot erase its required checkpoint.

`--defer YYYY-MM-DD` or a positive `Nd`/`Nw` interval postpones ordinary work until
the start of that day in UTC. New dates must be after today. Status changes clear
deferral. `--every Nd|Nw` defines recurring work, up to 36,500 days; goals cannot
recur. Outside a shelf, recurrence and defer cannot coexist. A shelved goal or
recurrence can carry a review checkpoint, which does not change execution cadence.
Completion leaves a recurring record `done` and anchors its next due boundary;
when due it appears in ready with that same id and status. Start before completing
the next occurrence; early runs are permitted. `last_done` survives reopening and
`due` is derived at read time, never an automatic status rewrite.

## Task lifetimes and decay

An open task that has gone without attention for longer than its lifetime can be
decayed: closed as `dropped` and tagged `decayed`, with a receipt note recording
the status it had. A decayed task leaves pickers, default lists, the review queue
and open counts, and `tasks revive` restores it. The
[task model](task-model.md#decayed-records) defines the record.

```sh
tasks decay --pretty
tasks decay --all-projects --lifetime user=60d
tasks decay --apply
tasks revive demo-abcdef
```

A task's class picks its lifetime:

| Class | Rule | Built-in lifetime |
| --- | --- | --- |
| `feedback` | tagged `feedback`, and `origin` is `agent` or unset | 14 days |
| `user` | `origin` is `user` or `mixed` | 45 days |
| `default` | everything else | 30 days |

The host file's `[decay]` table overrides a class's lifetime on that host
([configuration](configuration.md#host-settings-and-document-providers)), and
`--lifetime <class>=<Nd|Nw>` (repeatable, each class once) overrides it for one run.
Candidates are `idea`, `todo` and `blocked` tasks in a project that is neither
retired nor opted out with `[decay] enabled = false`; `doing` and `shelved` tasks
never decay. A candidate is past its lifetime when more than that many whole days
have elapsed since its last attention.

A task's own attention events are its `created`, `started` and `reviewed_at`
stamps, the stamp of each decision entry, and each authored or transition note: a
`tasks note`, a resume, park or release, a feedback recurrence, a scope verdict, an
unshelve, a reopen, a revive or a confirmed decay. Lifecycle notes (created,
started, done, dropped) and bookkeeping notes (`curate:`, `retained:`, origin
backfill, the attachment ledger, move and archive receipts, decay receipts) are not
events, and neither is a field edit that writes no note (`edit --priority`) or a
read. Last attention is the newest of the task's own events; each neighbour's own
events and its `completed` and `closed` stamps (unless the neighbour is decayed);
and its `defer` date once that date has passed. Neighbours are the parent unless it
is a lane, the children, the tasks it depends on (pieces included) and its
dependents, in any reachable project and resolved through moves; `related`,
`wake_on` and `follows` are not. A note on the task or a neighbour restarts the
clock.

A candidate past its lifetime is **exempt** while any of these holds; the report
names the first, in this order, in `exempt[].reason`:

| Reason | The task |
| --- | --- |
| `claim` | has a live or unverifiable claim on this host |
| `park` | is parked: this host's store holds a park for it, or the newest of its start, resume, park and release notes is a park |
| `decision` | has an open decision, legacy `awaiting_user`, or a pending legacy proposal |
| `deferred` | has a `defer` date in the future |
| `recurring` | has `every` |
| `retained` | does not pass the clearance a close requires (`tasks retained state <id> --all-projects`: complete, incoming custody complete and empty, no unsettled `kept` item, no unfinished operation); an evaluation that fails or cannot finish counts as not cleared and adds a warning naming the diagnostic |
| `keep` | is tagged `keep` |
| `halt` | is tagged `halt` |
| `lane` | is a lane |
| `priority` | is P0 or P1 |

A candidate past its lifetime and not exempt is **held** while any of these
applies, named first-applying in `held[].by`, with the holding task in `holder`:

| Hold | The task |
| --- | --- |
| `dependent` | has a live dependent outside the run's set, in any project: open, or `done` with `every` |
| `child` | has an open child outside the run's set; `holder` prefers a child that stays open on its own over one this goal holds |
| `parent` | has an open parent outside the run's set, other than a lane, so a goal's members decay only together with the goal |
| `piece` | has an open piece outside the run's set |
| `closeout` | is a goal `prime` would offer for closeout, or one whose closeout evaluation fails (with a warning naming the error) |
| `wake` | is a `wake_on` target of a shelved task, in any project (`holder` is the shelf) |
| `cycle` | lies on a cycle of child and piece links |

The set is computed to a fixed point, so tasks that are stale together decay
together. Holds read every registered, unretired project even when the run is
scoped to one, and the retained clearance reads retired projects too; references
are resolved through moves and aliases. Tag a task `keep` to exempt it for good;
`edit --rm-tag keep` returns it to decay.

`tasks decay` reads the current project by default, or `--project`, `--group` or
`--all-projects`. Without `--apply` it is a read: it writes no record, repairs no
claim store and commits nothing. It prints the report: the lifetimes in effect,
the tasks that would decay, `held`, `exempt`, a per-project row with its open
count, the trend and warnings. An unreachable registered project is listed in
`unreachable` with a warning that the set may be wrong; the run still exits 0, as
it does when nothing would decay. `--pretty` prints the per-project table, the
list and the trend.

`--apply` refuses with a `validation` error naming them while any registered
project is unreachable, before writing anything. Otherwise it scans without locks,
selects the set, and writes members before their goals and, where that allows, a
dependent before its prerequisite, ties broken by project and then id. Consecutive
tasks of one project form a batch: the run takes that project's lock, reads that
project again and rereads the batch's neighbours in other projects (dependents,
children, pieces, shelves that wake on it, its parent and prerequisites), then
decides each task again. A task is **skipped**, listed in `skipped` with a
`detail`, when:

- `changed`: the decision under the lock is no longer to decay it, for example
  `within its lifetime` after a new note, `exempt: keep`, or
  `held by dependent <id>`; a dependent skipped earlier holds its prerequisite in
  turn;
- `member_skipped`: one of the goal's members was skipped;
- `refused`: an ordinary write guard refused it (a claim, a stale copy,
  validation, a pending rename on the project), with the guard's message. A batch
  that cannot start refuses every task in it. The claim store is not read again,
  so a claim taken after the scan shows here.

After the last batch the run commits once per Git working tree whose projects
have `[git] commit = true`, with the subject `chore(tasks): decay <n> tasks` and
that tree's ids in write order in the body, and leaves the others uncommitted; commit
warnings are the ordinary `commit_*` ones. It exits 0 even when some tasks were
skipped; `tasks` lists what was written, each with the status before decay. A
second run straight after writes nothing new.

Three cases can still leave a live task beside a decayed one: a neighbour noted
between its reread and the write, a dependency on a task added in another project
while the run writes, and a goal skipped after its member was written (the
required order writes a piece, or a child the goal depends on, first). `check`'s
`decayed_dep` warning shows the waits, and `tasks revive` settles each.

Decayed work stays findable:

```sh
tasks list --status dropped --tag decayed
tasks search "<phrase>" --status dropped --tag decayed --all-projects
```

A decayed task satisfies nothing: its dependents stay out of `ready`, `done`
refuses over it, it wakes no shelf, and a goal cannot complete over a decayed
member. Settle each one of two ways: `tasks revive <id>` to bring it back, or
`tasks edit <id> --rm-tag decayed` to confirm the drop, which appends
`decay confirmed` and leaves an ordinary dropped task that satisfies its
dependents. A wait on a decayed task in a retired project is settled by removing
the dependency (`tasks dep <id> --rm <ref>`) or by unretiring that project. Goal
progress (`goals`, the `work` column) leaves a decayed member out as it leaves a
dropped one out, so a goal held only by a decayed child can show full progress
while `prime` withholds its closeout without a line. The reason is shown by
`tasks done`'s `decayed_goal_members` refusal, the goal's `close_goal` action
(`decayed_member`) and its frontier wait row (`tasks tree <goal> --deps --frontier`);
`check`'s `decayed_dep` covers `depends` and `wake_on`, not children.

`tasks revive <id>...` first builds and checks the whole set to restore. Starting
from the named ids it visits every ancestor of a visited task and, for a named id
or a task visited as a prerequisite, every task it depends on, across projects and
through moves. The walk passes through open tasks and stops below a closed task
that is not decayed; prerequisites of a task visited only as an ancestor are not
visited. The decayed tasks it visited are the set. The call refuses as a whole,
writing nothing, on a named id that is done or deliberately dropped (pointing to
`tasks edit <id> --status todo`), on a member without exactly one standing receipt
(pointing to `tasks edit <id> --rm-tag decayed`), on an unreachable project, or on
a member in a retired project (pointing to `tasks unretire`). A named id that is
already open is passed over with a warning, its decayed ancestors and
prerequisites still restored; a closed ancestor that is not decayed stays closed
with a warning, and `check` then reports `open_child_of_closed_parent`. Revive
writes ancestors before their descendants and otherwise by project, then id. Each
write rechecks the same standing receipt under the project lock, returns the task
to the status it decayed from (an idea returns unreviewed) and appends `revived`,
which restarts its clock. A revived goal's decayed children stay decayed; they are
listed in `left_decayed` and still hold its completion. Revivals commit under the
same `[git] commit` rule. If a write fails, the call commits what landed and exits
1 naming the failed id, the ids already revived and the run's warnings, the
commit's outcome among them; running the same command again finishes the set.

`tasks feedback` matches open feedback first. Only when none matches does it look
at decayed feedback tasks, where several matches are the `ambiguous` error;
`--recur <id>` also accepts a decayed feedback task. Either way the task is revived
first, with its ancestors and prerequisites, and the recurrence is recorded on it;
`action` stays `recurred`, with a warning naming the revival.

The report's `trend` covers the run's scope for the eight most recent UTC weeks,
Monday to Sunday, oldest first; the last row is the current, partial week.
`created` counts records created in the week; `decayed` counts decay events by the
receipt's stamp and `revived` the `revived` notes that end one, by their stamp;
`closed` counts closures that were not a decay (done, or deliberately dropped).
`open` is the number of records created by the week's end less those closed at
that moment, counting a task as closed for the weeks it was away in a decay that
later ended. Decay and revival counts are exact, since their notes stay on the
record. Two parts are estimates: an ordinary reopen of a done or deliberately
dropped task clears its `closed` stamp, so that task reads as open for the weeks
it was closed; and moved tombstones are left out. A decay's `closed` stamp
adds no `dropped` event to `tasks recent` and no activity heat.

## Blockers and coverage

`blockers` answers which open prerequisites to tackle for the most downstream
impact (default limit 20). Its rows are root blockers: an in-scope blocker that waits on
another ranked row counts through it, since every task waiting on it also waits on that
row. A row from outside the scope stays listed: its own dependencies are not followed.
JSON lists such rows after the roots with `counted_through`; pretty output leaves them
out and counts them in its footer. A cycle member is never folded. Rows rank by
committed work waiting at any depth (`todo`, `doing`, `blocked`; ideas are counted
apart), then the committed work it alone still holds (`clears`), the highest priority
waiting, its own priority, creation and id. It follows dependencies inside scope;
foreign boundary edges are reported without expanding another project implicitly.
Removing a dependency obstruction does not prove the dependent is otherwise ready.

Pretty output is one labelled line per root, whatever `--headers` says: `state` names
what stands between the row and someone finishing it, most pressing first (`cycle`,
`user`, `shelved`, `idea`, `deferred`, `waits` on its own open or unresolved
dependencies, `blocked`, `claimed`, `parked`, then `doing` or `todo`). Titles clip to a
known terminal width and stay whole when piped. The footer counts the roots and folded
rows, explains the columns and states the scope and coverage; warnings it restates
(history, a cut scope) stay in JSON and out of the pretty warnings section. Park step
text and claims are in `show`.

Read `coverage.complete` and warnings before trusting ranks or counts. Partial
scans yield lower bounds and possibly different ordering; unresolved edges never
mean completion. User attention reflects recorded user waits or `awaiting_user`,
not an inferred reason for an old task. Park evidence is host-local, and reported
age is not a measurement of how long a person has been blocked.

## Route across projects

The default scope is the current project, including a recognized worktree or
linked checkout (`quiet` and `goals` instead read all reachable registered
projects unless `--project` or `--group` narrows them). `search` also accepts
`--projects` with a comma-separated list of registered prefixes, as in
`tasks search uncertainty --projects beliefs,sci`. It uses the same reachability
and retirement rules as a group search and reports unknown prefixes as errors.
Choose one explicit scope per command. An explicit scope wins over an id's prefix for scoped reads;
otherwise a foreign full id can route through the registry. Id-directed writes
lock and mutate the target project. A malformed local config is an error, not a
reason to retry against some other root. Foreign reads normally see the registered
records home, which can differ from an unmerged in-tree or overlay worktree.
Publish an upstream record and its completion there before relying on a foreign
dependency; detached code worktrees already share records. See
[record publication](project-operations.md#publish-records-for-cross-project-dependencies)
for safe Git integration and the separate plan-review gate.

A full id routes the same way from beneath an empty `.git` directory, which git
itself takes for absent: when no project config lies above the current
directory, a command given a full id (`show`, `note`, `attach`, ..., and the
id-valued read filters `--parent` and `--under`) follows the registry and warns
naming the marker. A `.git` that is not empty, or cannot be read, anywhere git
examined is broken metadata and stays an `io` error for every command, as does an
empty one for commands with no full id, bare suffixes included. Those errors lead with running from the project's checkout,
`tasks -C <checkout> ...`, with an absolute `attach` source, since a relative one
resolves against the current directory; removing an empty marker with `rmdir`
is offered only when no repository belongs there.

`projects --paths`, `where`, `root <full-id>` and `resolve` explain roots and paths.
`root` requires a real full task id, not a bare project prefix. An unreachable
project named with `--project` fails; wide scans warn and skip missing projects but still
fail malformed configuration. [Project operations](project-operations.md) covers
records layouts, routing repairs, moves, renames and retirement.

## Output, errors and bounded summaries

JSON is the automation contract; `--pretty` is for readers. Unset optionals and
empty task collections may be omitted, while response containers and warnings
remain. Do not parse pretty tables. A successful command exits 0, application
errors exit 1 with typed codes. Command-line usage errors exit 2 and include
available tips on the same stderr line as the problem, followed by the usage
line when available. For a search query that begins with a hyphen, put options
before the separator, as in `tasks search --pretty -- --context`.
Inspect warnings even on success. See [task model](task-model.md#json-and-errors).

`prime --summary` returns complete halt/warning evidence, counts and bounded
rows in at most 12,288 UTF-8 bytes. Initial row caps are five each for ready,
doing, lanes and roadmap, and three each for parks, goal closeout and recent
activity. To fit, whole rows are shed in roadmap, lanes, closeout, ready,
parked, recent, doing order. For `recent`, the omission counts compare the
summary with the three-row sample available in full `prime`.
Omission metadata includes counts and the first omitted item; rows are not
silently clipped. If required metadata alone exceeds the bound, the command
fails explicitly. For full detail execute the returned argv as an argument
array and capture it to persistent task evidence; an incomplete summary is
never evidence that no work remains.

## Feedback, stamps and presentation

`feedback --project <prefix> "<title>" --category friction|gap|idea|positive`
records a tool observation in any registered, reachable, unretired project. Existing matching feedback may recur; use `--new`
for a distinct issue and `-b` for context. Source is opaque evidence, while
`--origin user|agent|mixed` records whose ask it is. Unknown origin stays absent;
the CLI does not infer it from author, parent or session. Correct it explicitly
with a note citing evidence. [Task model](task-model.md#origin-and-provenance)
defines field versus occurrence precedence and provenance limits.

Creation can stamp `--agent`/`TASKS_AGENT`; completion can stamp `TASKS_MODEL`.
Inside a Codex tool call (`CODEX_THREAD_ID` set and nonempty, with no explicit
`--agent`), `tasks` asks `relay model --harness codex --json` once per process
(2 s deadline, 64 KiB stdout cap, stderr discarded) instead of trusting
inherited `TASKS_AGENT`/`TASKS_MODEL`: a verified answer records
`codex/<model>[@<effort>]` on creation and `<model>` on completion;
`not-under-codex` naming another harness `H` reads `TASKS_AGENT`/`TASKS_MODEL`
when `TASKS_AGENT`'s harness prefix matches `H`, and otherwise records bare `H`
with warning `model unverified: other-harness`; any other outcome records bare
`codex` and no completion `model`, warning `model unverified: no-harness`,
`model unverified: <reason>` (including `unbound-call` and `earlier-turn`),
`model resolver timeout`, `model resolver missing`, or `model resolver failed`
without failing the write. Known limits of the resolver route: user TUI shell
escapes take the latest turn's model; a shell kept from an earlier turn stamps
bare `codex` (`earlier-turn`); other harnesses launched under Codex require a
matching `TASKS_AGENT`; and sandbox reparenting resolves through call binding
(`unbound-call`/`earlier-turn` when unbound).
`note --stamp` adds verified native harness provenance when available. A session
claim is not proof of native provenance. Failure to establish provenance is
reported rather than guessed.

For shell completion source the stub printed by `TASKS_COMPLETE=<shell> tasks`
in that shell's rc; zsh needs `compinit` first. Completion walks the live parser
and offers scope-aware task candidates; it is best effort and does not change
records. Unset the variable or use `0` to disable its activation.

Color is opt-in for pretty output and absent from JSON. Set `--color`,
`TASKS_COLOR`, `TASKS_THEME` and optional `TASKS_PALETTE` as described in
[configuration](configuration.md#environment-and-precedence). Pretty `show`
prints its sections in this order (overview and description always, the rest
when they have content): overview (the title, the tldr, then one `key: value`
row per field starting with `id`), links, parked, escalated, description,
references, decisions, files, blobs and notes. It wraps prose at the terminal width up to 100 columns. The links section uses
the available terminal width. Piped output is unwrapped.
In multi-task views, colored titles with more recent direct or neighboring activity
move through a shared lightness range. On the builtin dark palette, lightness is
`0.60 + 0.30a` for activity `a` from 0 to 1. Higher activity normally makes titles
lighter on dark backgrounds and darker on light backgrounds, keeping at least
3.5:1 contrast. The project hue is preserved, with reduced chroma where needed;
unusual backgrounds may limit the range. IDs keep their fixed project shade,
independently of activity, and active titles can be lighter than IDs. In `prime`
and `tree` pretty views, goal IDs add bold emphasis (retaining the fixed project ID
shade when assigned, or bold alone without a project color; standalone `lanes` and
nested lane pick/active references stay non-bold), and tree guide segments step in
OKLab by column depth (capped at depth 6) from a muted project shade (or muted
`fg`/`bg` mix when unassigned) toward readable foreground with at least 3:1
contrast against `bg` (dim chrome without a resolved palette; plain connectors when
color is disabled).
Activity does not change priorities or work selection. JSON rows carry the score
behind the shade as [`activity`](task-model.md#json-and-errors).

In `tree`, `prime`'s roadmap and lanes sections, and `lanes`, each lane and each
top-level goal (a goal directly under a lane, or a root goal with no lane above it)
gets a heading line with its title above its row; the row keeps its id, metadata
and title suffixes. Lane headings are bold in the project colour; each top-level
goal heading is bold in a hue that alternates between neighbours, the project
colour turned in OKLCH one way or the other
([recipe](configuration.md#task-colour-recipes)), and the rails inside its subtree
take that hue. A project
with no colour, or one too close to grey, gets bold headings in the default
foreground. On Kitty, text sizing draws each word as a single block (lanes 1.5x,
goals 1.25x, two terminal rows each). A heading with a word that exceeds Kitty's
block width uses one bold, normal-sized line. Set `TASKS_TEXT_SIZING` or
`[output] text_sizing` to `auto`, `always` or `never`
([configuration](configuration.md#host-settings-and-document-providers)). Headings
clip with `…` using the number of columns they occupy.
