# Using tasks

Type: guide; document types 1.
This guide covers recording and choosing work, goals and lanes, reviews and waits,
task lifetimes, blockers, work across projects, output and feedback. Contracts are
in the [task model](task-model.md), [queries](queries.md), [pretty output](pretty-output.md),
[task lifetimes](decay.md), [ownership](ownership.md), [configuration](configuration.md),
[project operations](project-operations.md) and [session hooks](hooks.md).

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

`start` establishes a host-local work claim and records an advisory owner. Starting
a goal with local descendants in `todo`, `blocked`, or `doing` also suggests `tasks
ready --under <goal-id>` to find eligible work. The claim is on the goal you
started. `park` records an actionable continuation and releases the active claim
without changing status. Read [ownership](ownership.md) before takeover, release or
automation. Parking with `--reason dependency` binds the park to live open `depends`
edges and/or (for `--waiting-on agent`) a foreign open decision via `--on-decision
<task>:<uuid>`:

```sh
tasks dep <id> --on <prereq>
tasks park <id> "<next step>" --reason dependency
tasks park <id> "<next step>" --reason dependency --on-decision <other-task>:<decision-uuid>
```

`prime` and `list --parked` show the reconciled wait status (`wait` in JSON; e.g.
`recorded dependencies met`, open prerequisite ids, watched decision state, or a
cycle path in `--pretty`) without mutating any record or claim store. While an
`awaited_decision` is open or unknown, `ready`, `next`, and `lanes` hold the task
from agent pickup even if its `depends` list is empty or already closed; `user`
dependency parks stay user-held regardless of wait state. `block` records an
explicit obstacle; dependencies alone do not change a task's status. `drop` closes
abandoned work. Reopen a done or dropped nonrecurring task with `edit --status todo`
before starting it again (a decayed task returns with `revive`; see [task
lifetimes](#task-lifetimes-and-decay)); a recurring done task can be started
directly for its next occurrence. A moved record is a redirect to its successor, not
editable work.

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

A job meant for an operator's quiet window also declares its phases, resources, inputs and
limits in a file. `--declaration` validates it, binds it to the task record and supplies the
minutes; `tasks quiet-check` then shows what still blocks the job, parked or claimed. A park
without one is listed as `undeclared`. See [quiet jobs](quiet-jobs.md):

```sh
tasks park <id> "<next step>" --reason quiet --waiting-on user --declaration job.toml
tasks quiet-check <id> --pretty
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
are satisfied, excluding held work, paused lanes and unavailable exclusive
resources. A closed dependency is satisfied; an unresolved dependency is a warning
and cannot establish readiness. `next` first resumes the most recent eligible
agent-waiting park, then falls back to ready order, under the applicable picker
gates. A parked idea can be returned to resume scoping; it is not scoped
implementation work. With no eligible choice the result is `next: null`. Priority,
size and creation/id tie breakers keep ordinary ready selection deterministic.
`prime` also names up to three goals or standalone tasks with recent activity. Use
`tasks recent` for individual task rows and `tasks goals` for goal progress,
including declared work in other projects.

Use `tasks recent` to see what happened before choosing work, newest first. For
example, `tasks --pretty recent --since 2w -n 5` shows up to five rows, and
`--since 0d` includes all recorded dates through now.
[Recent activity](queries.md#recent-activity) says what counts.

To find work you keep returning to, try [focus order](queries.md#focus-order).
Goals count each session once across their members, and project focus counts
each session once across the project's tasks. Stamps include worker sessions
and cannot establish personal interest.

```sh
tasks list --sort focus -n 10
tasks search parser --sort focus -n 10
tasks tree --sort focus -n 10
tasks projects --sort focus -n 5
tasks search parser --all-projects --top-projects 5 -n 10
tasks search parser --all-projects --top-projects 5 --sort focus -n 10
```

Omit `-n` to keep all matches. A limit applies once across projects, before
the tree nests selected children. In multi-project `list` and `search`
(`--all-projects` or `--group`), `--top-projects N` narrows the scope to the N
highest-focus projects before filtering or matching text and does not widen on
an empty match. Use `--pretty` for the compact table and `--json` for scores,
the excluded project count (`top_projects.excluded`) and the number of matching
rows left out (`focus.omitted`). Focus leaves picker order unchanged.

Narrow a read with filters. Repeated values of one filter generally widen the
selection and different filters narrow it, except that repeated `--tag` and
`--need` require every value. `--exclude-tag` hides a tag, `--min-priority N`
selects P0 through N, `--parent none` selects unparented tasks and `--under`
selects a parent's descendants. See [record filters](queries.md#record-filters).

```sh
tasks list --tag cli --exclude-tag feedback --exclude-tag archived
tasks tree --exclude-tag feedback
tasks search parser --since 2h --min-priority 2
tasks ready --date-field completed --until 7d
tasks tree --min-priority 3 --since 2h
```

`--since` and `--until` bound `updated` unless `--date-field` names another
timestamp. [Time windows](queries.md#time-windows) defines the accepted values,
the bounds and how a window changes the default status pool.

`--by-project` groups pretty `list` and `search` rows into one section per project:

```sh
tasks --pretty list --all-projects --by-project -n 20
tasks --pretty search claim --all-projects --by-project
```

`TASKS_MAX_COMPLEXITY` and `TASKS_WITHOUT` hide work the session should not or
cannot do from the pickers; `--max-complexity` and `--without` do so for one call.
These are selection constraints, not permission to perform a host operation.

Use `list`, `search`, `show`, `tree`, `dep`, `tags` and `sample` to inspect and
organize records. `graph --format mermaid` or `dot` renders dependency edges in
work order; `--activity` adds [activity styling](queries.md#graph-export). Read
commands do not acquire claims or perform lifecycle transitions.

Use `tasks tags` to see how many selected tasks carry each tag. It counts open
tasks by default. To see the effective definitions for the current project,
including unused tags, run `tasks tags --definitions`
([response](queries.md#tag-counts-and-definitions)).

`tasks search` matches a literal, case-insensitive substring in the title, long
title, tldr or body by default. Use `tasks search --word "new tab"` to require a
word boundary at both ends of the phrase ([rules](queries.md#literal-search)). When
you remember only parts of a task, try `tasks search --ranked "parser archive"
--all-projects`. Check for `--ranked` in `tasks search --help` first on older
installations. [Ranked search](queries.md#ranked-search) explains matching, scores
and conflicting options. Keep using literal search for the verbatim check before
filing.

Use `tasks --json show ID --summary` for a bounded view of a single task. When
`summary.complete` is false and a decision depends on the omitted notes, run the
`summary.full` argument array and direct stdout to a file
([limits](queries.md#single-task-summary)).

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

`--date-field created` keeps `list`'s open-only default pool, so pass explicit
`--status` values when counting tasks created in the window that have since closed.
Records missing the applicable timestamp fall outside every window and require
event history to count; see [time windows](queries.md#time-windows).

## Goals, lanes and dependencies

`parent` expresses same-project containment. A task with children is a goal;
it does not become ready itself. `depends` expresses execution order and may
cross projects. Neither relation implies the other, and cycles are refused.
`show` lists the tasks that depend on the shown one as `dependents` (pretty
`dependent` rows), open and closed. Plain `show` finds those in its own project;
`show --all-projects` also searches every reachable registered project, such as a
hub goal elsewhere that depends on a cross-project piece. `next` uses its own scope.
[Relationship rows](pretty-output.md#relationship-rows) explains how pretty views
arrange linked tasks.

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

`goals` lists projects A–Z with the newest activity first; `--sort activity` and
`--sort priority` rank all goals together ([goal order](queries.md#goal-order)).
In pretty output, `work` is done/total committed members, `+N` counts ideas, `deps`
is satisfied/total outside prerequisites and `?N` counts unresolved ones.
[Goals table](pretty-output.md#goals-table) and
[work column](pretty-output.md#work-column-and-tree-layout) define these counters,
and [type markers](pretty-output.md#type-markers) the `≡`, `◆` and `p` symbols.

`related` expresses non-blocking informational links and may name foreign task
ids. It does not affect readiness, review, lanes or blocker ranking. Pretty
`show` and `next` list one row per linked task under `links`.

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
Lanes cannot nest. A live claim holds back the claimed task, not its lane: siblings
stay eligible unless they need an exclusive resource it holds. Blocking the lane's own
record pauses its whole subtree.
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

`tasks show ID` includes actions for the current record in JSON, with who can take
each action and evidence for any blocker, plus `decisions[]` for named human
decisions. Pretty `show` leaves the actions out: its links, parked and decisions
sections carry the blockers a person acts on. Use `tasks list --pending` or `tasks
search QUERY --pending` for the canonical oldest-first queue of open named human
decisions and legacy waits (with explicit `coverage`). Open, answer, or withdraw
named decisions with `tasks decision open|answer|withdraw`; accepting a `drop` binds
to the displayed scope via `--seen-scope` and drops the task atomically, `approval`
binds to an exact commit or SHA-256 artifact pin, and `question` answers via
`--reply`. Open `drop` decisions hold execution, `assess`, and `curate`; open
`question` decisions hold `assess` and `curate`; open `suggestion` and `approval`
decisions hold `curate`. Use `tasks list --actions` or `tasks search QUERY
--actions` when you need the action explanation on rows. Default listings retain
their usual shape. Action explanations use the current host's claims and parks, and
the seven-day sample window. [Read-only actions](task-model.md#read-only-actions)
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
remain open and visible in ordinary list/search, while execution pickers and roadmap
omit them. A shelved dependency still blocks open dependents and triggers `check`'s
`shelved_dep` warning: replace the shelf with a dependency on the awaited task when
one exists, unshelve or drop the edge when the wait is no longer intended, or retain
both the shelf and the warning when the recorded wake condition is an intentional
wait no task can stand for (a note does not suppress the warning). Any currently
closed wake target or due date wakes review; missing targets still warn. Without a
valid checkpoint or with an unresolved target, a shelf is stranded unless due/closed
evidence already wakes it. Reads never unshelve it; `unshelve` returns it to an
unreviewed idea. Wake edges are independent of execution dependencies. Shelve open
descendants before shelving a goal. Renewing a shelf replaces its whole
checkpoint/target pair; edit cannot erase its required checkpoint.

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
and open counts, and `tasks revive` restores it.

```sh
tasks decay --pretty
tasks decay --all-projects --lifetime user=60d
tasks decay --apply
tasks revive demo-abcdef
```

`tasks decay` only reports until you pass `--apply`. The built-in lifetimes are 14
days for feedback of agent or unset origin, 45 days for user or mixed-origin tasks and 30 days for
everything else; a note on a task or a direct neighbour restarts its clock. Only
`idea`, `todo` and `blocked` tasks decay. Tag a task `keep` to exempt it for good.
Read `held`, `exempt` and the warnings before applying: `--apply` refuses while any
registered project is unreachable.

Decayed work stays findable:

```sh
tasks list --status dropped --tag decayed
tasks search "<phrase>" --status dropped --tag decayed --all-projects
```

A decayed task satisfies nothing, so its dependents stay out of `ready` and its goal
cannot complete. Settle each one of two ways: `tasks revive <id>` to bring it back,
or `tasks edit <id> --rm-tag decayed` to confirm the drop. A
`tasks feedback` report that matches only decayed feedback revives it.
[Task lifetimes and decay](decay.md) defines the clock, every exemption and hold,
the write order, what revive restores and the known gaps.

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

In pretty output, `state` names what stands between the row and someone finishing
it ([blockers lines](pretty-output.md#blockers-lines)).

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
itself takes for absent: when no project config lies above the current directory, a
command given a full id (`show`, `note`, `attach`, ..., and the id-valued read
filters `--parent` and `--under`) follows the registry and warns naming the marker.
A `.git` that is not empty, or cannot be read, anywhere git examined is broken
metadata and stays an `io` error for every command, as does an empty one for
commands with no full id, bare suffixes included. Those errors lead with running
from the project's checkout, `tasks -C <checkout> ...`, with an absolute `attach`
source, since a relative one resolves against the current directory; removing an
empty marker with `rmdir` is offered only when no repository belongs there.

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

`tasks --json prime --summary` returns halts, warnings, counts and the first rows of
each section in at most 12,288 bytes ([row caps and omission
counts](queries.md#prime-summary)). For full detail execute the returned argv as an
argument array and capture it to persistent task evidence; an incomplete summary is
never evidence that no work remains.

## Feedback, stamps and presentation

`feedback --project <prefix> "<title>" --category friction|gap|idea|positive`
records a tool observation in any registered, reachable, unretired project. Existing
matching feedback may recur; use `--new` for a distinct issue and `-b` for context.
Source is opaque evidence, while `--origin user|agent|mixed` records whose ask it
is. Unknown origin stays absent; the CLI does not infer it from author, parent or
session. Correct it explicitly with a note citing evidence. [Task
model](task-model.md#origin-and-provenance) defines field versus occurrence
precedence and provenance limits.

Creation can stamp `--agent`/`TASKS_AGENT`; completion can stamp `TASKS_MODEL`.
Inside a Codex tool call the CLI verifies the model through relay instead of
trusting those variables, and warns when it cannot ([stamp
resolution](task-model.md#agent-and-model-stamps)). `note --stamp` adds verified
native harness provenance when available. A session claim is not proof of native
provenance. Failure to establish provenance is reported rather than guessed.

For shell completion source the stub printed by `TASKS_COMPLETE=<shell> tasks`
in that shell's rc; zsh needs `compinit` first. Completion walks the live parser
and offers scope-aware task candidates; it is best effort and does not change
records. Unset the variable or use `0` to disable its activation.

Color is opt-in for pretty output and absent from JSON. Set `--color`,
`TASKS_COLOR`, `TASKS_THEME` and optional `TASKS_PALETTE` as described in
[configuration](configuration.md#environment-and-precedence). [Pretty
output](pretty-output.md) defines the sections of `show`, the colours of titles, IDs
and guides, and lane and goal headings. Set `TASKS_TEXT_SIZING` or `[output]
text_sizing` to `auto`, `always` or `never` to control large headings on Kitty
([configuration](configuration.md#host-settings-and-document-providers)). Activity
shading does not change priorities or work selection.
