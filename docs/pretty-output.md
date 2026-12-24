# Pretty output

Type: data model; document types 1.
Pretty layouts are currently unversioned: they are presentation and may change.
JSON is the automation contract, so do not parse these tables. This defines the
columns, symbols, order, wrapping and colour of `--pretty` views. The
[user guide](user-guide.md) covers the commands, the [task model](task-model.md)
the fields and JSON, [queries](queries.md) selection and order, and
[configuration](configuration.md) the colour and text-size settings.

## Goals table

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

## Work column and tree layout

Pretty `prime` (across `closeout`, `lanes`, `roadmap`, `ready` and `doing`) and
`tree` also reserve a left-aligned `work` column for goals of every origin,
including childless lanes, childless declared-piece hubs and closed ancestors of
open work; leaf rows leave `work` blank, and `list`, `ready`, `search`, `parked` and
standalone `lanes` keep their existing columns. Each goal cell uses the same full
membership before display filtering (hidden completed children and foreign
declared-piece subtrees still count, and selecting `tree <id>` keeps the goal's full
counts while starting at depth zero): `4/7`, `4/7 +3`, or `-` / `- +3` when
committed work is zero, plus `?N` (`- ?1`, `- +3 ?1`) for distinct unresolved
declared-piece targets encountered during the membership walk. Unlike `goals`,
`prime` and `tree` do not walk ordinary `depends` for `work`, so `?N` reflects
missing declared pieces only; `doing` goals read from another claimed checkout use
that checkout's scan. Tree containment stays local to each project (foreign pieces
contribute to `work` without becoming local child nodes), drawn with three-cell
guides (`├─ `, `└─ `, `│  `, `   `) decided after display filtering. Rails continue
alongside wrapped rows. When the table is too wide for the terminal, `tree` and
`prime`'s roadmap put metadata below each task and wrap titles under their branch.
Very deep rows keep the nearest guides that fit alongside the ID. IDs stay whole in
the output so they can be copied even when the terminal soft-wraps them. Standalone
tasks and subtrees whose parent is missing appear below the main tree. In `prime`,
standalone ready tasks appear in Ready and other ungrouped tasks follow the roadmap.
The **Ungrouped tasks** heading aligns with the task IDs and uses lane heading size.
In an ordinary tree, branches with visible children come before sibling leaves,
with each group keeping its existing order. With `tree --sort focus`, standalone
roots stay in rank order among goals. Siblings keep their focus order at every
depth. When any displayed goal is present, a
wrapping legend at the bottom explains `work`, local containment in `prime`, and the
`+N` and `?N` markers when present. Empty trees stay empty and leaves-only views
omit the legend. Work metadata is computed only for resolved pretty output
(`--pretty` or `TASKS_FORMAT=pretty`); JSON shapes and `prime --summary` are
unchanged.

## Type markers

Pretty task tables (`list`, `ready`, `tree`, `prime`'s rows) mark each row's type
in one column using `≡` for a lane, `◆` for any other goal (a record with children
or declared pieces), and `p` for a recurring record. `tree` places this column at
the far left and leaves its heading blank. The column appears only when some row
needs it.

## Relationship rows

In pretty `show` and `next`, each linked task appears once with its relationship
labels to the right of its ID. A linked task sits under its direct parent when
that parent is also linked. The shown task stays outside this list. On narrow
terminals, relationship labels, weights and titles wrap under the ID with guides
that connect siblings. Unresolved links remain visible.

Pretty `show` and `next` list one row per canonical task ID under `links`. Retired
prefix spellings group under the canonical ID even when the target is unreachable. A
move tombstone and its successor keep separate rows.

Each row shows its roles, ID, status, priority, size, complexity, process, updated
date, and full title. The weight columns use the list table's spellings (`P2  m  low
direct`) with `-` for an unset field; an unresolved target's row leaves them blank.
Roles and rows follow this order, with the highest-precedence role setting the row
position and ties keeping the order within that role. The order is `parent`,
`piece`, `depends on`, `dependent`, `wake on`, `follows`, `followed by`, `child`,
`source`, and `related`. A piece covers its dependency role. A row shows `related`
only when it has no other role. Long role lists and titles wrap under their own
columns when the table fits. On narrower terminals, each row wraps with indented
continuation lines.

Resolved rows use the target's live status and recency-colored `updated` date
(`YYYY-MM-DD`). An unresolved row shows `?` for status and `(unresolved)` for
its title, with a blank date. JSON keeps separate relationship fields and their
existing ID spellings.

## Show sections

Pretty `show` prints its sections in this order (overview and description always,
the rest when they have content): overview (the title, the tldr, then one `key:
value` row per field starting with `id`), links, parked, escalated, description,
references, decisions, files, blobs and notes. It wraps prose at the terminal width
up to 100 columns. The links section uses the available terminal width. Piped output
is unwrapped.

## Blockers lines

Pretty `blockers` output is one labelled line per root, whatever `--headers` says: `state` names
what stands between the row and someone finishing it, most pressing first (`cycle`,
`user`, `shelved`, `idea`, `deferred`, `waits` on its own open or unresolved
dependencies, `blocked`, `claimed`, `parked`, then `doing` or `todo`). Titles clip to a
known terminal width and stay whole when piped. The footer counts the roots and folded
rows, explains the columns and states the scope and coverage; warnings it restates
(history, a cut scope) stay in JSON and out of the pretty warnings section. Park step
text and claims are in `show`.

## Colour and activity

In multi-task views, colored titles with more recent direct or neighboring activity
move through a shared lightness range. On the builtin dark palette, lightness is
`0.60 + 0.30a` for activity `a` from 0 to 1. Higher activity normally makes titles
lighter on dark backgrounds and darker on light backgrounds, keeping at least 3.5:1
contrast. The project hue is preserved, with reduced chroma where needed; unusual
backgrounds may limit the range. IDs keep their fixed project shade, independently
of activity, and active titles can be lighter than IDs. In `prime` and `tree` pretty
views, goal IDs add bold emphasis (retaining the fixed project ID shade when
assigned, or bold alone without a project color; standalone `lanes` and nested lane
pick/active references stay non-bold), and tree guide segments step in OKLab by
column depth (capped at depth 6) from a muted project shade (or muted `fg`/`bg` mix
when unassigned) toward readable foreground with at least 3:1 contrast against `bg`
(dim chrome without a resolved palette; plain connectors when color is disabled).
Activity does not change priorities or work selection. JSON rows carry the score
behind the shade as [`activity`](task-model.md#json-and-errors).

## Lane and goal headings

In `tree`, `prime`'s roadmap and lanes sections, and `lanes`, each lane and each
top-level goal (a goal directly under a lane, or a root goal with no lane above it)
gets a heading line with its title above its row; the row keeps its id, metadata and
title suffixes. Lane headings are bold in the project colour; each top-level goal
heading is bold in a hue that alternates between neighbours, the project colour
turned in OKLCH one way or the other
([recipe](configuration.md#task-colour-recipes)), and the rails inside its subtree
take that hue. A project with no colour, or one too close to grey, gets bold
headings in the default foreground. On Kitty, text sizing draws each word as a
single block (lanes 1.5x, goals 1.25x, two terminal rows each). A heading with a
word that exceeds Kitty's block width uses one bold, normal-sized line. Set
`TASKS_TEXT_SIZING` or `[output] text_sizing` to `auto`, `always` or `never`
([configuration](configuration.md#host-settings-and-document-providers)). Headings
clip with `…` using the number of columns they occupy.
