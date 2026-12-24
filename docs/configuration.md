# Configuration

Type: data model; document types 1.
Project and host TOML formats are currently unversioned. Related references are
the [task model](task-model.md) and [document protocol](documents.md).

Project settings are committed with records. Host settings and the registry are
local to a machine. Unknown host keys and malformed present files are
errors; unknown top-level project keys are currently ignored. Nested tables enforce
their own schemas; an absent optional host file uses defaults. Never repair an invalid local
project by silently selecting another checkout.

## Project settings

`tasks/.config.toml` belongs to the records directory for all storage kinds.
The supported top-level keys/tables are listed below.

| Key/table | Contract and default |
| --- | --- |
| `[retention_recovery]` | Optional explicit migration boundary for detached retained history; exact fields below. |
| `[[retention_lineage]]` | Rename-managed, ordered Git-anchored edges; omitted when empty. Fields and validation below. |
| `prefix` | Required `[a-z][a-z0-9]{1,7}` project id; agrees with registration and records. |
| `color` | Optional `#RRGGBB` project color, normalized lowercase in JSON (`projects`, `where`, `resolve` and `goals` rows). `check` warns with `color_missing` when unset; it never assigns a color. |
| `profile` | Optional single profile name using lowercase letters, digits and hyphens, with no leading hyphen. Absent means unassigned; tasks validates the grammar, not whether the profile exists. |
| `stage` | Project maturity: `experimental`, `pre-release` or `supported`. New projects start at `experimental`. Independent of `[retired]`. Projects without a declaration can still be read, but `check` errors `stage_missing` on an unretired one and `stage_invalid` on any invalid value. A copy that is not the registered one (a worktree branch cut before the declaration) takes the registered copy's stage, as `where` does; its own declaration, when present, must still be valid. Registered unretired projects whose code checkouts share one Git repository (one Git root, one test policy) must declare one stage: `check` errors `stage_conflict` in each, naming the other and the repository. |
| `shorthand` | Optional list of private aliases, each nonempty single-line text; defaults to empty. A project's prefix, snapshot name and aliases, and shorthand are the words that name it. `check` warns `word_collision` in a project when another catalogued entry claims one of its words, compared case-insensitively; a retired project's words belong to its successor, so that pair never collides. A warning, not an error, because a collision blocks neither project's records; routing consumers treat such a word as ambiguous. |
| `[identity]` | Optional snapshot of public identity, written only by tasks; fields described below. |
| `spec_dirs` | Optional list; defaults to `docs/specs`, `docs/designs`, `docs/superpowers/specs`, `docs/superpowers/designs`. |
| `plan_dirs` | Optional list; defaults to `docs/plans`, `docs/superpowers/plans`. |
| `[tags]` | Optional tag overrides and local definitions. Declaring the table also enables advisory checks for unknown tags on open tasks. |
| `[needs.<name>]` | Required nonblank single-line `meaning`, optional `exclusive = false`; unknown keys fail. Names use lowercase letters/digits/hyphens and no leading hyphen. |
| `[feedback]` | Optional nonblank single-line `scope` declaring the shared tooling the project owns for feedback routing; every registered, reachable, unretired project accepts `tasks feedback` by default. |
| `[attachments]` | Limits and multipart validator declarations described below. |
| `[growth]` | Optional positive `warn_bytes`; default min(65,536, floor(max_bytes/4)), at least 1. An explicit larger threshold is accepted with a warning, not clamped. |
| `[checkout]` | Required `path` when present; relative to records or absolute. Missing `kind` means linked; the other accepted kind is `detached`. Managed by init/relocation. |
| `[retired]` | Required `date` (real `YYYY-MM-DD` from year 1) and `reason` (nonblank single line without control characters); optional `successor` (well-formed prefix). Lifecycle metadata managed by retire/migrate. A malformed table is a `config` error on every open, `check` included. |
| `[predecessor]` | One retired generation: required `prefix`, `successor_alias` (the successor's former prefix), and a frozen `suffixes` array of six lowercase hex digits. Created by a two-step prefix handoff; reserves those suffixes for new task IDs and lets literal reclaimed-prefix IDs route to that generation. Unknown fields and invalid/self prefixes or suffixes refuse. |
| `[git]` | Only `commit`, boolean default false; opt-in scoped automatic record commits. |
| `[decay]` | Only `enabled`, boolean default true. `false` keeps the project's tasks out of `tasks decay`: its report row shows `"enabled": false` and no decays. Unknown keys and non-boolean values are `config` errors. See [rollout](#validation-and-rollout) before adding the table. |

`[identity]` requires `name`, `purpose`, `source` and `refreshed` strings, with an
optional `aliases` list defaulting to empty. Name, purpose and each alias are
nonempty single-line text. `source = "head"` requires `commit` and `blob`, recording
the root repository's HEAD commit and identity blob at refresh; `source = "seeded"`
accepts neither. `refreshed` records the refresh time in UTC (RFC 3339). Unknown
identity fields or sources are config errors. Never hand-edit the snapshot.

A retention lineage edge has exactly `version` (integer 1), `from_prefix`,
`to_prefix`, `layout`, `from_subdir`, `to_subdir`, `commit` and `retained_ref`
(strings). Subdirectories are normalized relative to the same records Git root
(`.` names its root); commit is a full lowercase 40-hex commit and retained_ref
is a named `refs/heads/` branch reaching it. Edges preserve layout, chain without
cycles or conflicting endpoints, and end at the live pairing. Each source config
at its cutover commit must contain exactly its preceding edges. Retention reads,
rename and check reject missing or inconsistent proof; an alias alone is not proof.
Rename writes these fields; do not hand-edit them to repair missing history.

A `[retention_recovery]` table declares one migration from the paired code Git
repository into detached records. It cannot coexist with rename lineage or another
recovery epoch. Every field below is required, including empty `manifest_bindings`
when no manifest needs relocation. Unknown fields, wrong types/versions, duplicate
tasks/refs/bindings and conflicting declarations refuse.

| Field | Contract |
| --- | --- |
| `version` | Integer 1. |
| `source_cutover` | Full lowercase 40-hex source commit named by the import trailer. |
| `destination_import` | Full lowercase 40-hex records import merge. |
| `source_ref` | Explicit local `refs/heads/...` branch retaining the cutover in the paired code repository. |
| `tasks` | Nonempty unique canonical task IDs, each with the enclosing prefix. Counts are declaration data. |
| `refs` | Nonempty unique entries containing exactly `original_ref` (original local branch name) and `endpoint` (full frozen source commit). |
| `manifest_bindings` | Unique entries containing exactly `task`, positive logical `ordinal` at the source cutover, and valid attachment name `attachment`. |

The source is the actual Git root at the configured paired checkout; tasks does
not search for objects, fetch them, or change the destination `Project.records`.
The import's final Git trailer block must contain exactly one each of
`Records-Migrate-Prefix` (the enclosing prefix), `Records-Migrate-Source`
(`source_cutover`), `Records-Migrate-Paths` (the sequence
`tasks docs/specs docs/plans docs/notes docs/superpowers docs/designs docs/reports`)
and `Records-Migrate-Citations` (`2`). This contract is pinned to ops
`bin/records-migrate` at `dd45550d3b3eec301bcea4cc97370714076c179e`;
body lookalikes, missing/duplicate trailers and older migration defaults refuse.

Both repositories must use SHA-1. Source configuration at the cutover must be
in-tree with the same prefix and no lineage/recovery; its prefixed imported
configuration must have the **same blob ID**. Listed task modes/blobs and entire
attachment-directory modes/tree IDs must match the import, including absence.
Current logical notes must preserve the exact source prefix, including provenance
and ordinals. Frozen endpoints precede the cutover, which remains reachable from
`source_ref`. Advancing that branch preserves recovery when it retains those
commits; deleting or rewriting away the required history blocks it.

An in-tree Basis with `records_subdir = "."`, the declared task path and a mapped
original ref selects the source and must precede its mapped endpoint. A current
detached Basis selects records and must descend from `destination_import`; this
also supports new tasks outside the list. Every other tuple refuses. Each
participant of an operation stays in one repository epoch; source operations are
read-only, while new operations use current detached inputs. See
[retained lifecycle](retention.md#migrated-in-tree-history) for proof, manifest and
check scope.

Older readers ignore this table and retain their pairing/layout refusal: they fail
closed. Use the updated writer for config edits; an older writer can discard an
unknown table. Rename refuses while recovery is present, containing the existing
rename-writer risk. Prepare and rehearse the exact complete configuration bytes in
a throwaway records clone with real sources read-only before activation; preserve
preimages and reject a changed live config. Reuse those tested bytes only under
separate explicit live-write/installation authority, including any rollback scope.

`spec_dirs`/`plan_dirs` define allowed working-document roots, not a public
reference index. Root lists must be nonempty and contain normalized relative
directories, with no empty, `.` or `..` components or colon in the first segment.
One trailing slash is stripped. Omitted lists use defaults; empty lists are errors.
See [documents](documents.md).

Attachment limits are byte counts. `max_bytes` is positive, default 2,097,152
(2 MiB). `multipart_max_bytes` defaults to 16,777,216 (16 MiB), with maximum
268,435,456 (256 MiB). `multipart_max_parts` defaults to 16, maximum 256.
`multipart_validators` is optional: absence refuses multipart publication; `[]`
explicitly declares no extra project validators. Entries have `match` and
`command` (an argv array). See [attachments](attachments.md#multipart-validators)
for matching, execution, cap and failure contracts.

Record-growth warnings report active record size, archived notes, attachments and
logical history, and suggest shortening the body only when `body_bytes` is at
least half of `record_bytes`; they do not authorize truncation or raise
attachment caps. `archive-notes` is a separate preview/apply protocol.

### Tag definitions

Every installation carries shared tag definitions, including offline projects
with no registry. A local entry supplies its project's meaning and can set an RGB
foreground:

~~~toml
[tags]
docs = { meaning = "Documentation for the public CLI.", color = "#79B8FF" }
hardware = "Work on the physical instrument."
~~~

A meaning is a nonempty single line. The table form accepts only the required
string `meaning` and optional `color` in `#RRGGBB` form. A local entry with no
color inherits the shared color when its meaning matches the shared text
verbatim. Delete the local entry to restore the shared meaning and color.

An empty `[tags]` table still enables checking. Omit the table for a standalone
project that wants shared meanings and free-form tags without warnings. With
checking enabled, all shared and local definitions count, and unknown tags on
open tasks produce advisory `undefined_tag` warnings. Generated feedback
origin tags keep their existing exemption.

Use the shared `needs-curation` tag to queue a task for sampled maintenance.
Before writing, check the `curate` action in `tasks show <id>`. Proceed if the
action is available or its only reason is `sample_recent`. Leave held tasks
alone because a new note can displace a legacy pending proposal.

Record why the task needs a look with `tasks note <id> "<reason>"`, then run
`tasks edit <id> --tag needs-curation`. Eligible flagged tasks skip the age
filter and take priority within the existing `tasks sample` limit. Sampled
maintenance removes the tag after a recorded verdict and keeps the reason note.

The JSON from `tasks sample` includes a `sample` object keyed by reachable
project prefix. Each value counts `eligible` tasks in that draw's pool after
filtering and `drawn` tasks in its returned rows. Both include zero. A group
or all-project request still uses one shared limit. Read warnings for missing
projects. Draw counts measure selection only.

## Registry and locations

The registry is `$XDG_CONFIG_HOME/tasks/projects.toml`, otherwise
`$HOME/.config/tasks/projects.toml`. No usable home/config root is an error.
An absent registry is empty; an unreadable/malformed one fails. Registry roots
are host paths, with leading `~/` expansion supported.

| Table | Stored value |
| --- | --- |
| `[projects]` | Live prefix to registered main checkout path. |
| `[records]` | Detached prefix to its actual records directory, already including the project directory. The key must be a live prefix (an alias key names the live prefix in its error) and the value's directory name must be that prefix: the pairing is `<records-root>/<prefix>`. |
| `[aliases]` | Retired prefix to canonical live prefix, flattened to one hop. |
| `[predecessors.<live>]` | Host copy of the live project's `[predecessor]`, populated by init and rename/adoption. The displaced-ID index is derived only from these tables, without scanning project directories. Each predecessor is distinct and cannot itself be an alias. |
| `[groups]` | Group name to sorted unique live-prefix array. |
| `[locations.<prefix>]` | Optional current `.worktrees` `storage` path and `former` array. Each former entry records `root`, optional `storage` and UTC `until` date. |

Group names use the tag grammar and cannot equal live/retired prefixes or an
unfinished rename's reservation. Members must be live registered prefixes.
Aliases and location history support old ids/paths; they do not make stale
checkouts writable. Commands normalize paths and validate collisions. Use
`init`, `group set`, `unregister`, `rename`, `retire` and `resolve` instead of
constructing migration state by hand. [Project operations](project-operations.md)
explains recovery, registered-main versus worktree routing, and location history.

Claims, mutation locks, proposal state, rename/move/migration journals and
provider caches are implementation state with command-owned formats. They are
not additional user settings. Do not synchronize or edit a claim to acquire work.

## Host settings and document providers

The optional host file is `$XDG_CONFIG_HOME/tasks/config.toml`, otherwise
`$HOME/.config/tasks/config.toml`. XDG must be nonempty and absolute; empty,
unset or relative XDG uses absolute HOME. If neither base is usable, configuration
resolution fails. The file accepts only the following sections and keys:

```toml
[identity]
relay = false

[docs.schemes]
# scheme = "document-provider-command"

[output]
headers = false
text_sizing = "auto"

[blob_stores.<store-id>]
# cache_dir = "/abs/path/outside/synced/checkout"
# remote = "tasks-crypt:"
# quota_remote = "gdrive"
# reserve_bytes = 107374182400

[decay]
feedback = "14d"
default = "30d"
user = "45d"
```

`[blob_stores.<store-id>]` binds a project's `[attachments] store = "<store-id>"` (matching `[a-z][a-z0-9-]*`) on this host. `cache_dir` must be an absolute path without `..` components outside the project's records and code checkouts. `remote` is the rclone crypt destination, whose directory must already exist (`rclone mkdir <remote>`, once per store; see [attachments](attachments.md#staging-upload-admission-and-cache-retries)); `quota_remote` is the backing Drive remote whose `rclone about <quota_remote>: --json` free bytes gate uploads; `reserve_bytes` must be a positive integer when uploading (optional on read-only hosts). Store bindings are resolved only when an operation needs that store, so metadata reads and historical store IDs remain readable without a binding.

`identity.relay` defaults false. Enabling it changes claim identity resolution
to run `relay whoami --json` after an explicit session override; a relay that is
missing, older than 0.4.0 or without an answer refuses a mutation that needs identity. It does not enable arbitrary note provenance strings.
See [ownership](ownership.md#identity-and-liveness).

Scheme names match `[a-z][a-z0-9-]*`; `files` is reserved. Commands must be nonblank
and NUL-free. [Documents](documents.md#external-providers) specifies the literal
argument, closed stdin, timeout, envelope validation and no-fetch behavior. No host config file
means no external providers. A configured command is executable host policy,
not a command copied automatically from a task record.

`[decay]` sets this host's lifetime for each task class used by `tasks decay`
([task lifetimes](decay.md#lifetimes-and-attention)). Each key is optional and
takes a positive `Nd` or `Nw` string, the grammar `every` uses (at most 36,500 days);
an unset class keeps its built-in lifetime, shown above. `--lifetime
<class>=<interval>` overrides a class for one run. Lifetimes are host-wide; a
project opts out with its own `[decay] enabled = false`.

`output.headers` defaults false and controls pretty table headers. Explicit
`--headers` or `--no-headers` overrides valid `TASKS_HEADERS=true|false`, which
overrides the file. The opposing global flags conflict, including across a
subcommand. JSON and non-table output gain no header decoration.

`output.text_sizing` is `auto` (default), `always` or `never` and controls whether
pretty lane and goal headings, and project prefixes in `projects`, use
kitty text sizing (OSC 66). `TASKS_TEXT_SIZING`
overrides it. `auto` scales when stdout is a terminal, colour is on,
`TERM=xterm-kitty` and `TMUX` is unset; `always` scales any `--pretty` output with
colour not turned off, piped included (for `less -R` and tests); `never` turns it
off. JSON and `--color never` never carry OSC 66. The sized text is output, not a
contract.

Ordinary invocations read and validate the complete host file once, sharing that
observation across presentation, identity and document providers before command
side effects. Invalid config or environment is an error even under a winning flag
or JSON output. Unknown keys, wrong types, duplicate definitions and invalid
TOML/UTF-8 fail; strings are not coerced to booleans. Only a missing optional file
or parent supplies defaults. A directory, unreadable file or dangling file symlink
fails; usable symlinks are allowed. Help, version, completion and the local-only
`attachments` eligibility query keep their host-config-free behavior.

Upgrade installed readers before writing new keys: older strict readers reject
them. That holds for `output.text_sizing` and for records carrying `long_title` or
`tldr` (format 3): install the new binary on every host that reads the records
before any of them writes either. Existing project settings and the registry remain separate contracts. The
cross-tool convention is in ops's `docs/user-preferences.md`.

### Single-host records routing

An enrolled host keeps `tasks/records-route.enrolled` and `tasks/records-route.toml`
beside its Tasks host configuration. The marker contains `1`. The descriptor
names the current host, the records authority, the former roots that must stay
closed, and the moved checkout identities. For example:

```toml
version = 1
host = "records-client"
authority_host = "records-authority"
retired_roots = ["/example/sync/records"]

[projects.demo]
checkout = "/example/sync/demo"
common_git_dir = "/example/sync/demo/.git"
aliases = ["olddemo"]
```

Use absolute paths. Record the checkout and Git common directory even when its
registration has been removed. The common directory covers linked Git worktrees.
The optional aliases cover former prefixes as well as the canonical name. Keep
the old root in the descriptor even when it is absent. Name it directly if a
parent alias is a dangling symlink, since the descriptor rejects that spelling.
A distinct checkout on the same host remains accessible if its records are
independent of the move. A checkout in a retired root, or reached through one by a
symlink, makes the descriptor invalid.

Install or restore the descriptor and marker together under the writer freeze.
Only absence of both leaves the host unenrolled. Missing, invalid or misbound
configuration refuses before any records access. On a client host a moved-route
refusal has kind `records_on_titan`, including through `tasks where`. `tasks resolve
<prefix>` is the exception: it
[answers with the moved project's checkout](project-operations.md#resolving-a-prefix-to-its-checkout)
and the authority host, from any directory. On the authority the descriptor fences
retired roots.

To qualify a candidate before installing it, run
`tasks -C <checkout> records route --config <candidate> --operation session`.
The supported operations are `session`, `test`, `commit`, and `maintenance`.
Supply the exact `--destination` for maintenance. The command reads the
descriptor and checkout identity, and returns `{"version":1,"status":"local"}`
for a permitted route.

## Environment and precedence

| Variable | Meaning |
| --- | --- |
| `TASKS_FORMAT` | `json` (default) or `pretty`; explicit format flag overrides a valid value. Invalid set values still fail. `--json` and `--pretty` conflict. |
| `TASKS_TEXT_SIZING` | `auto`, `always` or `never`; overrides `output.text_sizing`, default `auto`. Other values fail on ordinary invocations. |
| `TASKS_HEADERS` | Exactly `true` or `false`; explicit `--headers`/`--no-headers` overrides a valid value, then `output.headers`, then false. Empty, non-UTF-8 and other values fail on ordinary invocations even under a flag. |
| `TASKS_OWNER` | Advisory owner override, then git branch, then USER. Chosen value must pass owner grammar. |
| `TASKS_SESSION`, `TASKS_SESSION_PID` | Explicit claim identity and optional process identity; see ownership before using a PID across namespaces. |
| `CLAUDE_CODE_SESSION_ID`, `CLAUDE_PID`, `CODEX_THREAD_ID`, `CODEX_SESSION_ID` | Native claim/provenance inputs; thread is the Codex worker identity and differing session the root. |
| `TASKS_AGENT`, `TASKS_MODEL` | Filing and completion stamps outside Codex. Explicit `add --agent` overrides without consulting the environment or `relay`. When `CODEX_THREAD_ID` is set and nonempty, `tasks` instead resolves provenance once per process via `relay model --harness codex --json` (2 s deadline, 64 KiB stdout cap, stderr discarded): a verified answer stamps `codex/<model>[@<effort>]` and completion `<model>`, overriding inherited `TASKS_AGENT`/`TASKS_MODEL`; `not-under-codex` with another harness `H` uses `TASKS_AGENT`/`TASKS_MODEL` when `TASKS_AGENT`'s prefix before `/` equals `H`, else bare `H` with warning `model unverified: other-harness`; every other outcome stamps bare `codex` and no completion model with `model unverified: no-harness`, `model unverified: <reason>` (including `unbound-call` and `earlier-turn`), `model resolver timeout`, `model resolver missing`, or `model resolver failed`. Resolution never fails a write. Known limits: TUI shell escapes take the latest turn's model, a shell from an earlier turn stamps bare `codex` (`earlier-turn`), other harnesses under Codex need a matching `TASKS_AGENT`, and sandbox reparenting resolves `unbound-call`/`earlier-turn` when unbound. |
| `TASKS_MAX_COMPLEXITY` | Picker envelope `low/mid/high`; higher/unassessed tasks hidden. Supported flags override a valid value, not its validation. |
| `TASKS_WITHOUT` | Comma-separated unavailable needs; supported `--without` flags add to it. Environment names absent from scope are ignored. |
| `TASKS_COMPLETE` | Shell completion activation; unset/`0` disables it. |
| `TASKS_COLOR` | `auto`, `always`, `never`; default off. |
| `NO_COLOR` | Nonempty value (including `0`) suppresses auto and environment-selected color. |
| `TASKS_THEME` | `terminal` (default) or `default`; chooses terminal colors or shipped palette. |
| `TASKS_PALETTE` | Explicit `fg=#rrggbb bg=#rrggbb cyan=#rrggbb [magenta=#rrggbb]`, overriding palette discovery. |
| `COLUMNS` | Pretty layout width when available. Show caps prose at 100 columns and uses the available width for links. |

Explicit `--color always` and `--color never` take precedence. With no flag,
nonempty `NO_COLOR` suppresses `TASKS_COLOR`, whose default is `never`.
Explicit or configured `auto` requires a terminal with unset or empty
`NO_COLOR`. Flags and `TASKS_COLOR` are both validated. Color styles pretty output only. JSON never contains ANSI escapes. Project color is
used for prefixes and `show`; task ids use its fixed lighter variant. In multi-task
views (including `goals`), activity-aware titles use a shared OKLab lightness range while keeping the
project hue; chroma decreases where necessary to fit sRGB. On the builtin dark
palette, title lightness is `0.60 + 0.30a`, where `a` is activity from 0 to 1.
Activity combines meaningful lifecycle and work events with bounded attention from
immediate recorded neighbors; it does not change priority or picker order. Direct
activity has a five-day half-life, with daily burst damping and bookkeeping notes
excluded. The scale points toward whichever of black or white contrasts more with
the theme background (white on a tie), so higher activity normally means lighter
titles on dark backgrounds and darker titles on light backgrounds. Its cold end
is adjusted when needed to preserve 3.5:1 contrast after RGB quantization; the hot
end extends 0.30 lightness toward that ink, bounded by black/white. Unusual
backgrounds may narrow the available range. IDs retain their fixed project shade;
titles can be lighter than IDs and need not equal the original project color. In
`prime` and `tree` pretty output, goal IDs add bold emphasis (keeping the fixed
project shade when assigned, or bold alone without a project color), and tree
connectors step in OKLab across depths 1 through 6 from a muted project shade (or
muted `fg`/`bg` mix when unassigned) toward `fg` (or the higher-contrast black/white
endpoint when `fg` misses 3:1), repaired toward that endpoint whenever needed to
maintain at least 3:1 quantized contrast against `bg` (dim chrome without a
resolved palette; plain connectors with color off).
Unassigned project
titles stay plain. JSON task rows publish the same score as
[`activity`](task-model.md#json-and-errors), whether or not the project has a
color. Dates start from their
project's hottest title shade (cyan without a project color), fall off steeply
from today toward the dimmed foreground, and are clipped at six months; priorities use bold/color scales where available. Missing terminal colors
produce a warning and plain fallback; a palette without magenta disables only
priority colors. These presentation choices do not alter task values; the
[task colour recipes](#task-colour-recipes) define them exactly.

`tasks graph` stays plain by default; `tasks graph --activity` embeds static
canvas-neutral node styling in Mermaid (`classDef`, at most 12 used classes) and
DOT exports (`tasks --pretty graph --activity > graph.mmd`) and keeps the same
source in JSON `text` without terminal escapes or theme queries. Direct activity
(bands 0–7, 8–63, 64–191, 192–255) mixes `#d2d2d2` in OKLab toward the project
color fitted to lightness 0.80 (`#808080` when unset) with `#555555`/`#353535`/
`#151515`/`#000000` ink (bold at the top band, 4.5:1 minimum contrast); one-hop
neighborhood activity (0–95, 96–159, 160–191) sets the `#626262` outline width
(1, 3, 5). Scoring runs once over the full local scan before open-task
filtering, so closed prerequisites and non-dependency links can thicken a border;
selection, ordering and scalar `activity` fields stay unchanged. Styled Mermaid
over 50,000 UTF-16 units warns to use `--format dot` without truncating output.

`HOME`, `XDG_CONFIG_HOME`, `XDG_STATE_HOME` and related platform directories select
host files/state; configure them consistently for an isolated automation run.
Editor, clipboard and provider executables must be available on PATH when used.
Variables named for internal test stop points are not configuration interfaces.

### Task colour recipes

Pretty output paints task dates, priorities, ID shades, lane and goal headings and
tree rails by recipes that tasks publishes for other renderers in
[`task-colours.json`](task-colours.json). tasks embeds that
document and paints with its parameters, so the published data is the data in use.
Readers refuse any `version` other than the one they implement, before reading
further fields. A change to fields, input resolution or rendering semantics
increments the version; tasks-tui adopts each change to the data or cases through
an adoption task that names the tasks revision and the changed cases.

**Calendar days.** A pretty date label is the viewer's local calendar day. Each UTC
timestamp converts with the local zone's offset at that instant, and the reference
instant (the moment of rendering, read once per run) converts the same way. The
date's distance is the absolute difference of the two civil dates in days, whatever
the elapsed hours: an event at 23:30 local stays at distance 0 until local midnight,
and a 23-hour or 25-hour daylight-saving day still counts as one. A date-only value
(a deferral) is already a calendar day. A note header in `show` pairs that local
day with the local wall-clock time (`HH:MM`) of the same instant, so the two name
one local moment. Stored stamps, JSON, filters and a field that shows the exact
stamp keep their UTC spelling; an exact stamp is shaded by its local day. `calendar_cases` fixes four rollover cases in `America/New_York`; the
rollover test also checks each event's note header there.

**Palette.** The scales need foreground, background, cyan and magenta, resolved in
this order, with `TASKS_PALETTE` and `TASKS_THEME` both validated first whichever
wins:

1. `TASKS_PALETTE` (keys in any order; unknown, duplicate, malformed or missing
   required keys refuse) wins without asking the terminal.
2. `TASKS_THEME=default` selects `default_palette` without asking.
3. Otherwise the terminal is asked for OSC 10, OSC 11 and OSC 4 slots 5 (magenta)
   and 6 (cyan), fenced by a primary device attributes request, in one exchange
   bounded at 300 ms that keeps typed input. A redirected stdout is never asked.

A failed exchange (no terminal, typed input waiting, a timeout, fewer than four
replies, an unparsable reply) leaves date and priority shading off and warns with
the reason and the `TASKS_PALETTE` remedy. A palette without magenta keeps date
shading and leaves priorities on their fallback, with a notice when priorities
are shown. `palette_cases` lists the inputs, requests, resolved colors and notices.

**Color arithmetic.** Mixing interpolates in OKLab (Björn Ottosson's matrices) and
returns either end exactly at fractions 0 and 1. sRGB channels quantize by rounding
after clamping to 0–1. Contrast is the WCAG 2.x ratio.

**Title shade.** The readable ink is white when white contrasts at least as well as
black with the background, else black. A color at lightness `L` keeps its OKLab hue
and reduces chroma (24 bisection steps) until it fits sRGB. The cold lightness is
`title.cold_lightness`; when that shade misses `title.min_contrast` after
quantization, 20 bisection steps between it and the ink lightness find the
lightness nearest the target that passes. The hot lightness moves
`title.lightness_span` from the cold one toward the ink, clamped to 0–1, and is
repaired the same way.

**Date.** The recent end is the date's project title shade at full activity, or
the palette's cyan without a project color. The old end is the foreground mixed
`date.old_toward_background` toward the background. A date at distance `d` days
mixes from the recent end toward the old end by
`min(1, log1p(d / date.offset_days) / log1p(date.horizon_days / date.offset_days))`,
so equally distant past and future dates match. Without a palette dates are plain.

**Priority.** The scale's end is the foreground mixed
`priority.toward_background` toward the background; P0 to P4 mix from magenta
toward it by `priority.steps`, and P0 is also bold. Without magenta, P0 and P1 are
bold and P2 to P4 plain. Priority labels are always printed.

**ID shade.** A task ID's shade is its project colour mixed `id.toward_white`
toward white.

**Headings.** A lane heading takes its project colour. A top-level goal heading
(a goal directly under a lane, or a root goal with no lane above it) takes its
project colour turned in OKLCH by `heading.goal_turns[n mod len]` degrees, keeping
lightness and reducing chroma until it fits sRGB, where `n` counts the headed goals
before it among its siblings (the lane's children, or the roots) in display order:
neighbours alternate, and a goal's hue can change when an earlier sibling closes or
a filter hides it. A project colour with OKLCH chroma below `heading.min_chroma`
(or none) gives bold headings in the default foreground.

**Tree rails.** The ink is the foreground when it reaches `tree.min_contrast`
against the background, else the readable black or white. A rail at depth `d`
(1-based, clamped to `tree.depth_cap`) mixes from its start toward the ink by
`(d - 1) / (tree.depth_cap - 1)`; the start is the rail colour's ID shade (or the
ink without a colour) mixed `tree.start_mute` toward the background. A result below
`tree.min_contrast` moves toward the black-or-white ink (20 bisection steps) until it
passes. A lane's rails take the project colour and the rails inside a top-level
goal's subtree take that goal's heading hue.

`date_vectors` and `priority_vectors` give the expected RGB and SGR parameters at
truecolor for dark, light and low-chroma palettes, projects with and without color,
today, yesterday, seven days either side, the horizon either side and beyond.
`heading_vectors` give each project's lane hue and its first four goal hues (null
when the headings stay uncoloured); `tree_vectors` give the rail at depths 1 to 7
for each palette and project.

## Validation and rollout

Add a `[decay]` table to either file only after every host that reads the records
runs a binary that knows it. The host file's reader is strict, so an older binary
refuses the unknown table. The project file's reader ignores an unknown top-level
table, so an older binary reads the project as if it had not opted out, and one that
rewrites the file (`init`, `rename`, `retire`) drops the table, silently removing
the opt-out. A current binary reads, validates and keeps `[decay]` across those
rewrites.

Use `tasks check` after configuration changes. A read may report undeclared task
tags or unreachable foreign dependencies as warnings, while malformed settings
and unsafe storage fail. Configuration changes that affect synced records need
compatible readers on every host before new writers run. Moving storage or
changing a prefix needs the explicit journal/recovery workflow; editing registry
text is not a substitute for reconciling record and checkout identities.

The predecessor configuration is synced with records; its registry copy is host-local.
For example, `[predecessor]` with `prefix = "forge1"`,
`successor_alias = "forge2"` and `suffixes = ["0e720e"]` in the current `forge` project is paired with
`[predecessors.forge]` carrying the same values in `projects.toml` and alias
`forge2 = "forge"`. Both prefixes must be valid and distinct from each other and
the live prefix; all fields are required and unknown fields refuse. Init imports
the metadata and alias together, in either generation's registration order.
An identical existing alias is accepted. A conflicting alias, live project,
group or predecessor owner refuses before config or registry changes.

A metadata or alias mismatch refuses normal opens and is reported by `check`.
Re-pair through `init --prefix forge --force` in the checkout; for detached
records include `--records <records-root>`. A missing alias is repaired only when
its name is free or already targets this project; a conflicting owner is never
overwritten.
An absent predecessor registration does not remove the reservation or redirect an
old ID into the current project. See the
[two-step handoff and its current limits](project-operations.md#reclaiming-a-retired-predecessors-prefix).

### Task ID colour in JSON

Whenever a `projects`, `where`, `resolve` (including its nested `entry`), or
`goals` row contains `color`, it also contains `id_color`. This lowercase
`#rrggbb` value is the truecolor shade used by pretty output when it paints
that project's task IDs in colour. Consumers that paint IDs can use it directly.

### Terminal project-colour stand-in

`resolve` rows (including their `entry`) and `projects` rows expose `color_256`
next to `color`: an integer xterm-256 index, omitted when that row has no color.
Consumers use this value instead of deriving their own terminal approximation.
Tasks selects the nearest entry in OKLab from indices 16–255 that have at least
3:1 contrast against both `#1e1e1e` and white; equal distances choose the lower
index. This is a fixed fallback palette, independent of the caller's terminal.
The authored RGB color and existing pretty output are unchanged.

Pretty task and claim views use the copied HQ v1 palette for named harnesses
and models. The project resolver and prime summary use tasks' own project hues.
