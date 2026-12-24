# Queries and result selection

Type: data model; document types 1.
Query options and results are currently unversioned. This defines how read
commands select, order and summarize tasks, and what they reject. The
[user guide](user-guide.md) shows which command to use when. Record fields and
JSON rules are in the [task model](task-model.md), layouts in
[pretty output](pretty-output.md), and settings in [configuration](configuration.md).

## Record filters

Repeated values of one filter generally widen selection. Different filters narrow
it. Repeated `--tag` and `--need` require all named values. An explicit status
filter replaces a read command's default pool. `none` selects an absent size,
complexity, process, origin or parent. `--parent none` selects unparented (root)
tasks across `list` (every mode), `search` and `ready`, follows ambient or explicit
project scope without ID routing, and cannot be combined with `--under`. `--under`
selects a parent's descendants. Literal source, plan and reference strings do not
change project routing.

Use `--exclude-tag TAG` on `list`, `search`, `ready` and ordinary `tree` to hide
tasks with that tag. Repeat the option to hide tasks carrying any named tag.
Combine it with `--tag` on list, search or ready to require tags and exclude
others in the same query.

Use `--min-priority N` on `list`, `search`, `ready` and ordinary `tree`
to select P0 through N. A repeated `--priority` selects any of its values
within that threshold.

`TASKS_MAX_COMPLEXITY` hides higher-rated and unassessed tasks from `ready`,
`next` and `prime`; `--max-complexity` overrides a valid environment setting for
one supported call. `TASKS_WITHOUT` is a comma-separated list of needs the
session cannot meet. `--without` adds to it and must name a need declared in
scope; unknown environment names have no effect. Reports include hidden counts.
These are selection constraints, not permission to perform a host operation.

## Time windows

These rules apply to `list`, `search`, `ready` and ordinary `tree`. `tasks recent`
has its own `--since` ([Recent activity](#recent-activity)).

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
reject `completed` and `closed`. See [Retrospective
queries](user-guide.md#retrospective-queries) for live corpus window recipes.

## Tree and project sections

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

## Row order

`list` and literal `search` sort by `--sort`, whose keys are below. `--reverse`
reverses the chosen order, and `-n` cuts rows after every filter and the order. Any
other key is refused.

| `--sort` | Order |
| --- | --- |
| `priority` (default) | P0 first, then newest `updated`, then id |
| `updated` | newest `updated` first, then id |
| `created` | newest `created` first, then id |
| [`focus`](#focus-order) | highest score first, then P0 first, then canonical id |

Other views have a fixed order and refuse `--sort` and `--reverse`: `ready` by
priority, size (smallest first, unset last), oldest `created` and id;
`list --parked` most recently parked first; `list --deferred` soonest date first;
`list --periodic` due recurrences without a completion first, then by due date, then
those with nothing pending; `--pending` oldest first; and ranked search by score.

## Focus order

`list`, literal `search` and ordinary `tree` accept `--sort focus`. Scope, a tree
root, record filters and literal matching determine which tasks compete. The
command ranks those matches once, reverses the whole order for `--reverse`,
then applies `-n` across all projects. Without a limit every match survives.
Zero returns no rows. Grouping and nesting happen after the cut, so a tree
can display a lower-scoring parent above its selected child. If the direct
parent misses the cut the child becomes a root.

Within each project, `tree --sort focus` orders roots together and siblings
at every depth by the same focus ranking. A visit to a grandchild counts
once toward each ancestor's score, even if the session visited several
children. `--reverse` reverses the sibling order at every level.

Ordinary `tree` also accepts `-n` and `--reverse` without a sort key. They use
the filtered tree order (priority, size, creation time, canonical id)
before splitting into project sections. Its only explicit sort key is
`focus`. Dependency and frontier trees reject all three options.

The score is `visits + 0.5 × spread + 0.1 × effort`. One scan and clock supply
the evidence. Filters restrict candidates, so a closed child or a neighbour
excluded by a text filter can still contribute.

- **Sessions.** Count a stamped start or resume, or a stamped creation whose
  occurrence says `user` or `mixed` and cites no different origin session.
  Each distinct harness session contributes once, at its first qualifying
  touch through the invocation time. Its weight halves every five days.
  `visits` is the sum of these weights. Workers count. The stamps cannot
  establish who initiated a session.
- **Spread.** For each group of neighbours in the captured scope, count
  distinct sessions that did not touch the task itself, using their earliest
  qualifying touch in that group. Divide the weighted sum by the square
  root of the group size and add the nonempty groups. The groups are parent,
  siblings outside lanes, prerequisites, dependents and a single group for
  related and wake-on links. Only direct evidence travels one hop.
- **Effort.** The existing direct activity score uses dated lifecycle events
  and work notes. Bookkeeping and duplicate lifecycle receipts add nothing.
  An unstamped note can affect effort without creating a session.
- **Goals and lanes.** Pool sessions over the goal itself, its descendants
  and reachable declared pieces, including their members. One session
  touching five children counts once for that goal. Use the highest direct
  effort in the group and zero spread.

Only focus results add `score`, `visits`, `spread`, `effort`, `sessions` (the
unweighted count), `unstamped` (otherwise qualifying events missing a session)
and `unresolved_pieces` (distinct missing declared pieces) to each JSON row.
The response adds `focus.omitted` for the number of matches cut by the limit
and `focus.coverage` explaining attribution limits. Check scan warnings too.
`--pretty` keeps the usual task rows. Use JSON for scores, session counts,
coverage and the omitted count. Conversations with only ordinary notes
do not contribute visits.

### Project focus

`projects --sort focus` ranks reachable, non-retired registered projects by
distinct qualifying sessions across all of each project's tasks (open and
closed, excluding moved tombstones). Each distinct session counts once per
project at its earliest qualifying touch, with the same 5-day half-life and no
spread or effort term; splitting one session's work across more tasks leaves
the project's visit count unchanged. Ties break by canonical prefix. `--reverse`
flips both score and tie-break. `-n/--limit` cuts projects after sorting for
any `projects --sort` key. Under `--sort focus`, retired projects leave the
ranking without a warning, unreachable projects leave it while keeping their
reachability warnings, each JSON row adds `score`, `visits`, `sessions` and
`unstamped`, and the response adds `focus.omitted` and `focus.coverage`.
`--pretty` keeps the compact projects table. Without `--sort focus`, `projects`
defaults and JSON fields stay unchanged.

In multi-project `list` and `search` (`--all-projects` or `--group`),
`--top-projects N` narrows the requested scope to its N highest-focus projects
using that same project ranking before filtering tasks or matching text. It
never widens the scope when the chosen projects hold no matches. The response
adds `top_projects` with `limit`, `selected` (chosen prefixes in focus order),
`excluded` (eligible projects cut by `--top-projects`, kept separate from
`focus.omitted` for matching tasks cut by `-n`) and `coverage`, while keeping
incomplete-coverage warnings (unreachable projects and unsupported records) and
limiting `list --pending` `coverage.unavailable_projects` to genuinely
unavailable projects. `--by-project` groups after selection and leaves
membership unchanged. `--top-projects` is refused on single-project scopes and
with `search --projects`.

## Goal order

The default `goals --sort project` groups canonical project prefixes A–Z, then
shows newest activity (the newest update on the goal or any member).
`--sort activity` instead ranks all goals by activity; `--sort priority` ranks P0
first, then activity. Open ties use work total descending and id ascending.
`--reverse` reverses every key, including ties, within each open/closed section;
it never moves closed goals ahead of open ones. Under `--closed`, closed rows use
closure dates instead of activity and tie on id, without a descendant-total key.
Sorting applies to JSON array order too; no JSON fields or counts change.

## Literal search

`tasks search` matches a literal, case-insensitive substring in the title, long
title, tldr or body by default. Use `tasks search --word "new tab"` to require a
word boundary at both ends of the phrase. A text edge or a neighboring character
other than a Unicode alphanumeric character or underscore counts as a boundary.
For example, `--word tab` matches `Tab` and `tab-completion`.

## Ranked search

`tasks search --ranked` scores each term independently. A term can match in the
short or long title, tldr, body, notes (including archived notes) and tags.
Identifiers such as `src/filter.rs` contribute both the path and its components.
Quote flags after `--`, as in `tasks search --ranked -- "--all-projects"`.

Ranking uses BM25 with a bonus for an exact phrase in the short title, tldr or
body. Words are ASCII letters and digits. Common stop words and single letters
are ignored, so a query such as `the` returns no rows. This is lexical search.
It does not infer synonyms or read attachment contents. It skips lifecycle
markers and attachment records. Newer park options can still match as note text.

Filters choose the pool before scoring. Open tasks are the default. Use
`tasks search --ranked parser --status done -n 10` for completed work. The default
limit is five across all projects. `-n` replaces it, and `--pretty --by-project`
groups the results after the cut. Each result adds `score`, a number where higher is
better, and `matched_fields`, a list drawn from `title` (short or long), `tldr`,
`body`, `notes` and `tags`. Compare scores only for the same query and pool. JSON
retains full precision. Pretty output rounds to three decimal places. Direct
dependency warnings cover only returned tasks. Scope, scan and review warnings can
still appear at `-n 0`.

Ranked search conflicts with `--word`, `--sort`, `--reverse`, `--pending`,
`--parked`, `--waiting-on`, `--periodic` and `--deferred`.

## Recent activity

`tasks recent` returns up to ten tasks with recorded activity in the past 14 days,
newest event first; `-n` changes the row limit. Its `--since` takes only whole days
or weeks, and `0d` includes all recorded dates through now. The current project is
the default; `--project`, `--group` and `--all-projects` select the same scopes as
other reads. Each entry in `tasks` has:

| Field | Meaning |
| --- | --- |
| `id`, `title`, `status`, `tags` | the task's own values |
| `first_sentence` | the first sentence of the body, empty when it has none |
| `parent` | the parent id, or null |
| `last_activity` | UTC time of the newest event in the window |
| `events` | count in the window by event kind; kinds with no event are absent |

Event kinds are `created`, `started`, `reviewed`, `done`, `dropped`, `parked`,
`resumed`, `released`, `takeover`, `shelved`, `unshelved`, `reopened`, `revived`,
`decay_confirmed`, `halt_override`, `need_override` and `notes`, which counts every
other authored note. The log uses lifecycle timestamps and retained notes. Generated
bookkeeping and a changed `updated` timestamp alone contribute no activity.
Historical reopens without a recorded event have no date to display.

Full `prime` shows where the project has been active. Its `recent` array contains up
to three distinct goals or standalone tasks with dated activity in the past 14 days.
Each task contributes to its outermost local parent below its enclosing lane, or to
itself when it stands alone. The row's `id` and `title` name that goal or task. If a
descendant supplied the latest event, `latest_task` gives its `id` and `title`;
otherwise it is absent. `last_activity` and `events` have the meanings above and
describe the contributing task.

## Tag counts and definitions

`tasks tags` returns `tags`, most used first and then by name. Each row has `tag`,
`meaning` (text or null), `count` (selected tasks carrying the tag) and `projects`
(that count by project prefix).

In a multi-project `tasks tags` usage row, a meaning appears when all projects
contributing matching tasks agree on it. If those projects disagree, including
when only some define the tag, the meaning is null and the row has a warning
listing the contributor groups. When all contributors lack a definition, the
meaning is null and there is no conflict warning.

`tasks tags --definitions` returns the effective definitions for one project,
including unused tags. An explicit `--project PREFIX` selects a registered project.
Definitions mode accepts neither `--status` nor a multi-project scope.

The pretty output identifies the project's checking mode. The JSON response includes
`checked`, sorted `definitions`, and `warnings`. `checked` is true when the project
has a `[tags]` table, so `tasks check` warns on undefined tags. For example, a
response abbreviated to one definition is:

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

Each definition has its `tag` and one-line `meaning`. The origin is `shared` or
`project`, according to where the meaning comes from. The effective color is a
lowercase `#rrggbb` string when set and null otherwise. See
[configuration](configuration.md#tag-definitions) for how local overrides are
resolved.

## Single-task summary

Use `tasks --json show ID --summary` for a single task in at most 12,288 stdout
bytes, including the final newline. It preserves the body, ownership, resolved
links, inventory and warnings. The view keeps the creation note when present and
fits whole recent notes in stored order. `summary.notes` counts total, shown and
omitted notes, including archived history. `summary.complete` means every note is
present, and `summary.byte_limit` is the limit in bytes.

For decisions that depend on omitted history, run the `summary.full` argument
array and direct stdout to a file, or repeat the same JSON command without
`--summary` (for example, `tasks --json show ID > task.json`). This is a fresh
read. If required detail alone exceeds the limit, the command returns
`show_summary_too_large` and the same full-read method applies.

## Prime summary

`prime --summary` returns complete halt/warning evidence, counts and bounded rows in
at most 12,288 UTF-8 bytes. Initial row caps are five each for ready, doing, lanes
and roadmap, and three each for parks, goal closeout and recent activity. To fit,
whole rows are shed in roadmap, lanes, closeout, ready, parked, recent, doing order.
For `recent`, the omission counts compare the summary with the three-row sample
available in full `prime`. Omission metadata includes counts and the first omitted
item; rows are not silently clipped. If required metadata alone exceeds the bound,
the command fails explicitly.

`summary` holds:

| Field | Meaning |
| --- | --- |
| `byte_limit` | the limit in bytes |
| `complete` | true when no section omits a row and no roadmap descendant is omitted |
| `sections` | one entry each for `ready`, `doing`, `lanes`, `roadmap`, `parked`, `closeout` and `recent`: row counts `total`, `shown` and `omitted`, then `first_omitted` (the first omitted id, absent when none) and, for `roadmap` only, `descendants_omitted` |
| `full` | the argument array that returns full detail |

## Graph export

`graph --format mermaid` or `dot` renders dependency edges in work order, plain by
default. Passing `--activity` adds static activity styling to both Mermaid and DOT
exports without changing task selection, ordering or scalar JSON views: stronger
fill and label text (bold at the top band) show recent direct work on the task,
while a heavier outline (`#626262` at width 1, 3 or 5) shows activity one hop away.
Scores run once over the full local scan before hiding closed tasks, so a heavy
outline can come from a hidden closed prerequisite or a non-dependency neighbor
(`parent`, children, siblings, `related`, `wake_on`). Uncolored projects fall back
to neutral `#808080`. JSON keeps the `GraphOut` envelope with styled source in
`text`; pretty output prints the same source without terminal control codes
(`tasks --pretty graph --activity > graph.mmd`). Styled Mermaid source over 50,000
UTF-16 units appends a warning advising `--format dot` for large graphs while
keeping the full source.
