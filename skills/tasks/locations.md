# tasks: project locations and routing

Part of the [tasks skill](SKILL.md). Read this file when a command reaches another project or path (`--project`, `--group`, `-C`, a foreign id), or you run `where`, `resolve`, `identity`, `notices`, `register`, `init` or `group`, or set a project color.

## Routing across projects

Id-taking commands route by prefix, retaining the current checkout for a matching prefix;
see [Project routing](../../docs/user-guide.md#route-across-projects).

ID-valued read filters route the same way: list/search/ready `--parent` and
`--under`, and next `--under`, select the named project inside or outside another
project. Literal `--parent none` carries no routing ID, follows ambient or explicit
scope, and conflicts with `--under`. Matching prefixes keep the local checkout/worktree. With both filters,
their canonical prefixes must agree unless explicit scope is set. `--project`,
`--group`, `--all-projects` and search's `--projects` take precedence; filters narrow that scope and a
target absent from it is `task_not_found`. Cross-project parent/ancestor predicates
cannot match even in a wide scope. Bare suffixes still mean the original cwd's
project (or `-C`), never the routed destination.

`--source` stays literal and supplies no scope. Outside every project use
`tasks list --all-projects --source ops-2fe949 --status todo` to find everything
filed from that exact reference, including other projects. With no ID filter or
explicit scope, filtered reads report `no_project` with scope guidance. A foreign
ID does not bypass malformed local config or broken Git metadata.

Completion for these read filters and `tree <id>` follows a typed foreign prefix,
keeps local/worktree IDs for a matching prefix, and honors explicit scopes. With
an empty fragment it offers local IDs only; outside a project it offers neither
registry-wide enumeration nor bare suffixes. Completion errors remain silent.

## Project colors

Project identity colors are assigned by an optional top-level `color = "#RRGGBB"` in
`tasks/.config.toml`, before any table headers. Use exactly six hex digits (either case);
invalid values fail with a typed config error. Change the value to recolor or remove the
key to restore existing styling. Init/reinitialization and prefix rename preserve it.
Pretty output paints a project's name in that RGB: prefixes in
`projects`, `groups`, `where`, `prime` and `resolve`; task ids and titles in table views (including `goals`), and in `show`/`next`
(the overview line included) by the project each id belongs to. IDs use a fixed shade
mixed 30% toward white from the project color (with bold added on goal IDs in `prime`
and `tree` pretty views, or bold alone without a project color; tree guide segments step
in OKLab by column depth 1–6 toward `fg` with a 3:1 contrast floor against `bg`, or dim
chrome without a resolved palette). Activity-aware titles use an independent
lightness range and may be lighter than IDs; higher activity increases contrast toward
the more readable of black/white against the theme background, with a 3.5:1 floor.
Project hue is preserved with chroma reduced to fit sRGB. `claims` stays
uncolored. Unassigned or unreachable projects keep existing styling; other columns keep
their roles. Existing `--color`, `TASKS_COLOR`, `NO_COLOR`, and auto
controls apply; stored IDs are unchanged. JSON carries the color as lowercase
`color: "#rrggbb"` on `projects` rows, `where`'s `project`, resolved `resolve` rows, and
`goals` rows (omitted when unset or unreachable, and by `resolve` with a warning when a config cannot
be read): read it there, never from config files.

`tasks graph` is plain by default. `tasks graph --activity` exports static
Mermaid or DOT styling in both JSON `text` and `--pretty` output (for example
`tasks --pretty graph --activity > graph.mmd`) without terminal escapes, theme
queries or selection changes: fill and label ink (bold at the top band) reflect
direct activity using the project color (falling back to `#808080` when unset),
and `#626262` border width (1, 3 or 5) reflects one-hop neighborhood activity
scored across the full local scan before filtering, so hidden closed
prerequisites and non-dependency links (`parent`, children, siblings, `related`,
`wake_on`) can still thicken a border. Styled Mermaid above 50,000 UTF-16 units
warns to use `--format dot` for large graphs while returning the complete source.

## Project locations

`tasks identity refresh [<prefix>...]` writes each entry's snapshot from its
registered root's committed `identity.toml`, including when run from a worktree.
No prefix selects the current project; rename aliases are accepted. `--all` takes
every registered prefix and reports absent roots as `unreachable`. Linked projects
use the overlay's committed identity. `--from <file>` seeds one project only, and
refuses `identity_committed` if the root already has a committed identity. A malformed
source, prefix mismatch or detached root HEAD gives an error without replacing the
snapshot. An unchanged identity keeps its timestamp. Writes preserve unrelated config
text and use one lock/commit per records repository, committing only configs whose
`[git] commit` is enabled. Rows report branch/commit after HEAD was read (except
`seeded`); every requested project is attempted, and any `error` row exits 1.

`tasks resolve --all` lists registered and discovered records-entry prefixes in
prefix order; discovered-only entries keep status `unregistered`. Enumeration keeps
literal keys while explicit inputs still follow rename aliases. A readable
`entry` adds config/records/checkout paths, layout, snapshot identity and optional
private fields without changing existing row fields. Unreadable entries produce
`entry_error` and a warning. `--all` conflicts with inputs and `--stdin`;
`--freshness` adds `entry.freshness` (`current`, `behind`, `unknown`) against the
root's committed identity (the overlay for linked projects). Path rows inside a
known records store add `records_store`, including the store root, missing suffixes
and symlinked ancestors. Resolve reads no task records and never writes or locks;
git runs only for requested freshness or the existing
unregistered-path fallback.

To find a project's code, run `tasks resolve <prefix>` and take `checkout`. It answers
from any directory, also for a project whose records are on another host (`routed` names
that host). `missing: true` means the registered `root` is not on this host. A
`resolved` row with neither is a broken registration: report its `entry_error`. See
[resolving a prefix](../../docs/project-operations.md#resolving-a-prefix-to-its-checkout).

`tasks notices` prints what this host must run to take up its records stores: one
row per unregistered entry whose checkout is here (`kind: unregistered`, with the exact
`tasks init`) and per rename another host made (`kind: unadopted_rename`, with the
exact `rename <old> <new> --adopt`); it prints nothing when there is nothing.
`tasks register [PREFIX...] [--explain]` runs those inits; see
[taking up synced records](../../docs/project-operations.md#taking-up-synced-records).
`check` errors `stage_missing`, `stage_invalid` or `stage_conflict` (registered projects
sharing a Git repository with different stages) and warns `word_collision` when another
entry claims one of the project's words.

Use `tasks where [PATH]` to find the project a path opens, including from a code
worktree with no `tasks/.config.toml`. Its `project` object names three locations:

| field | in-tree | detached | linked |
| --- | --- | --- | --- |
| `root` (what `tasks root <id>` prints for the registered project) | code checkout | code checkout | overlay project directory |
| `checkout` (code) | = root | = root | foreign code checkout |
| `records` (task records and working documents) | = root | `<records-root>/<prefix>` | = root |

`where` reports `kind: "in-tree" | "detached" | "linked"`; `linked` is true only
for `kind: "linked"`. An in-tree worktree reports its own locations. `holds_records`
says whether the repository keeps records; a detached code checkout normally reports
false, but true while HEAD still tracks the old config. `projects` rows always carry
`records`; an unreachable row omits `checkout` and `kind`. Two projects declaring one
checkout is `checkout_conflict`.

To create or pair a detached project, run in its main code checkout:

    tasks init --prefix <p> --records <records-root>

The records root must already exist. Init creates or adopts `<records-root>/<p>`,
with `tasks/.config.toml`, `[checkout] path` and `kind = "detached"`, and
`[git] commit = true`. The host registry keeps `[projects]` pointing at the code
checkout and a separate `[records]` table mapping the prefix to its records directory.
Nothing is written in the code checkout. Repeat the command on each host after sync;
`--records` excludes `--checkout`. Upgrade each host's binary before pairing: older
binaries cannot parse the detached config and drop `[records]` on their next save.

- `records_in_tree`: the checkout's working tree or index still has
  `tasks/.config.toml`. Preserve the records in the records repository first, then
  stage their removal with `git rm -r tasks` and rerun `init --records`; HEAD may
  still track the config while the index deletes it.
- `records_moved`: an old code branch still holds a config whose prefix is paired
  elsewhere. Rebase or merge the main branch; its old `tasks/` is read-only history.
  Plain `init` in a paired checkout also refuses this way: use the named
  `init --prefix <p> --records <records-root> --force` to pair it again.
- `records_unpaired`: a registered code root has neither config nor a `[records]`
  pairing. Run `init --prefix <p> --records <records-root>` there on this host;
  plain `init` is for a root that keeps no records elsewhere.

A linked project is created instead by running
`tasks init --prefix <p> --checkout <path>` in its overlay project directory. Its
config carries `[checkout] path`; its records and working documents stay in the
overlay. Commands in either kind's code checkout or worktrees open its records;
claims and parks name the code worktree, so resume there. `check` warns
`checkout_missing` when the code checkout is absent on this host.

For detached and linked projects, commit records in the records repository (under
`[git] commit` the CLI makes those commits), including before `git worktree add`.
Record completion after the code commit. Create worktrees only in the code checkout;
the shared records stay on the records repository's branch. For linked projects,
task ids never appear in the foreign code repository: its commits, branches, pull
requests and docs cite its own issue key when there is one, recorded with `--source`.

For read scopes, consult the command's `--help`: `--project <prefix>` reads the registered
root (including from a worktree), `--group <name>` a group, and `--all-projects` every
reachable project. On `tree <id>`, an explicit `--project` wins over the id's prefix.

A project group is a named set of registered projects, declared in this host's registry
and not synced. Each host declares its own groups.

- **Managing groups.** `tasks group set <name> <prefix>...` creates or replaces a group,
  and a retired prefix resolves to its live name. `tasks group rm <name>` deletes a group.
  `tasks groups` lists each group with whether each member is reachable.
- **Names.** Names use the tag grammar (lowercase letters, digits, `-`). A name cannot be
  a live or retired prefix, or a prefix an unfinished rename reserves. Registering a
  prefix (`init`, and `init --force` re-pointing one) and `rename` refuse a prefix that
  names a group. Groups may overlap.
- **Membership changes.** `rename` carries membership to the new prefix. `unregister`
  drops the prefix from every group, and deletes, with a warning, any group it leaves
  empty.
- **Reading a group.** Under `--group`, `prime` adds `group` and its `prefix` is null.
  Warnings about unreachable projects or unknown halt state name members only. A group
  whose members are all unreachable gives those warnings and empty results.
- **Errors and limits.** A misspelled name is `unknown_group`. `tasks claims` always reads
  every store.
