# Documents and references

Type: guide, data model; document types 1.
This covers working-document resolution and reference/provider formats, currently
unversioned. Related
contracts are the [task model](task-model.md) and [configuration](configuration.md).

This reference combines using documents with their small reference and provider
formats: resolution rules are needed to interpret the stored values correctly.

## Working documents and resolution

`tasks docs` lists working Markdown files in each project's records directory.
The first matching location determines the kind, independently of task links.

| Location | Kind |
| --- | --- |
| Directly under configured spec roots, then plan roots | `spec`, then `plan` |
| Directly under `docs/notes/` | `brief` for `*-brief.md`, `handoff` for `*-handoff.md`, otherwise `note` |
| `docs/entities/gene/index.md` | `guide` |
| `docs/entities/gene/<symbol>-hgnc-<digits>.md` | `gene` |
| `docs/entities/dataset/geo-gse<digits>/<slug>.md`, including `index.md` | `dataset` |
| `docs/process/YYYY-MM-DD-<kind>-<task-id>-<slug>.md` | `brief`, `handoff`, `report`, `review`, `decision`, `receipt`, `ledger` or `retro` |

Slugs and filename symbols use lowercase ASCII letters and digits with single
hyphens between words. Use a valid calendar date and canonical task ID. Paths
sort by name within each project. Scan `docs/process/` rows for the most recent
creation day. Editing a document leaves its date and position unchanged.
Discovery checks names only. It excludes symlinks in the two new trees and
aliases that escape the records root in flat directories.

Repeat `--kind` to widen selection. Older reports and reviews, including
`*-report.md` and `*-review-report.md`, remain notes because the suffix cannot
reliably distinguish their purpose. Filtering by report or review emits one
coverage notice, even for no matches. Use
`tasks docs --kind report --kind review --kind note` to include older
candidates along with other notes.

`--search` matches title, body or filename stem (the file name without `.md`, not its
directories), so a creation day or slug finds a dated record. Each row contains project, kind,
stored path, absolute file, first H1 title (else stem), and tasks linking that exact
path through spec, plan or ref, including closed tasks. A non-UTF8 file is listed
under its stem with a warning and never matches search; broken `.md` symlinks warn,
and unreadable files fail. Detached code reference documents are not listed here.

`--spec` and `--plan` accept local paths within configured roots, bare names
searched within those roots, or external references. A configured root list
replaces defaults. `--step` requires a plan and an exact heading in it. Drift
checks link plan headings and task steps; moved-only historical links do not
cover current local plan headings. A plan whose every linking task is closed and
names no step ran inline under one task, so its headings draw no `unlinked_step`
warning; any open linker, or a closed one holding a step, keeps every uncovered
heading visible. A heading delivered by a task that cannot link it (in another
project, or already holding another step) is covered by a `step owner: <id> <exact
heading>` note on a live task that links the plan, when that id resolves to a live
task; the latest such note on a task wins and `step owner: none <heading>` retracts
it on that task. `tasks note` refuses a malformed declaration. An uncovered declared
heading's warning names each declared owner and why it does not count (`project <prefix>
is not reachable here`, `no such task`, `moved to <id>`, `lookup failed: <error>`),
and `step_owner_invalid` reports, on the declaring task, a malformed note, a declaration
naming a heading that is not a step heading of the plan, or one whose owner does not
resolve; a plan whose coverage is not audited judges no declaration. A commit appending
a declaration takes the full staged audit. Missing plans on closed tasks can be historical
warnings; open work still requires its linked local plan.

Resolution checks records first, then a records main checkout when applicable,
then (for detached projects) the invoking code worktree and code main checkout.
The records repository's commit hook has no invoking worktree: it judges the staged
records index, then code main. A document or plan heading that exists only on a code
branch therefore resolves for a command run in that worktree but fails the automatic
record commit, until the branch reaches code main.
The first existing candidate wins. A detached code reference is an intentional
public-code location and does not produce `ref_in_main_checkout`; an ordinary
main-checkout fallback is reported. Present unreadable files fail instead of
falling through. Root strings such as `docs/specs` remain valid project working
document locations even when a particular code repository keeps none there.

## Task references

`add --ref` and `edit --ref` accept entries stored as bullets in the managed
References section before Notes:

```text
- <handle> (<relation>[, required][, kind=<kind>]): <reference>[ — <description>]
```

Omit `- ` in the CLI argument. Handles match `[a-z][a-z0-9-]{0,31}` and are unique.
Relations are context, input and output. Kind is a descriptive
`[a-z][a-z0-9-]*` label. Attribute order is fixed as above. Descriptions use
space/em-dash/space. Decoded targets must also be unique within the task.

Targets are normalized repo-relative files/directories (no trailing slash),
`files:<name>` attached items, or `<scheme>:<remainder>`. Cross-project `@`
references are unsupported. Whitespace, quote or backslash requires double
quoting with only `\"` and `\\` escapes. Changed inputs/context must exist locally
or be attached; outputs may be pending. External shape is validated without
fetching for ordinary ref-entry validation. Saving a new or changed external
reference (any relation) whose scheme has no `[docs.schemes]` entry on this host
still succeeds and warns in `warnings` without running a provider.

For a document the task reads and revises in place, use one required output:

```text
guide (output, required, kind=runbook): docs/runbooks/recovery.md — read the current procedure and revise the recovery steps
```

Read the existing version in the inventory's required reading order, then update
that same target. A required output can be pending if it is genuinely new. Use
`output` alone for a new document unless its current version should be read
whenever present. If a document you expect to revise shows as pending, check the
reference spelling and location before starting. Fresh completion checks that
the output exists. Reading and revising the existing version are task obligations.

`edit --ref` replaces a handle in place or appends it. `--rm-ref` removes named
handles; `--no-refs` conflicts with both. Body citations use `[ref:<handle>]`;
unknown/malformed citations fail saves and open-task checks. Citations inside
CommonMark code spans/blocks are literal; notes are not audited. Remove body
citations together with entries. `list --ref`, `search --ref` and `--plan`
filters compare the stored reference exactly without fetching or alias expansion.

## Execution report placement

For a small final report authorized for the task's records, declare an
attachment output and attach the report under that name on the same task.

```sh
tasks edit <id> --ref 'report (output, kind=report): files:execution-report.md'
tasks attach <id> <report-path> --name execution-report.md
```

An ordinary attachment output passes fresh completion when the task's live
attachment ledger names the file and it exists in safe attachment storage.
Verify publication and exact bytes separately when relying on a particular
version. Give revised evidence a new attachment name and update the reference.
Follow the [attachment limits and storage rules](attachments.md).

For an evolving report authorized for the project's records or private overlay,
use a records-relative output such as
`report (output, kind=report): docs/notes/execution-report.md`. Fresh completion
checks presence at the resolved path. Pin the repository, commit, path and hash
separately for a review that relies on a particular version.

For a report that stays on its host, follow the
[tasks skill's placement guidance](../skills/tasks/retention.md#artifact-placement-and-retention)
and the [retained lifecycle](retention.md). Cite the owning task and the member
path in its workspace manifest. Inspect the custody history from another host
with `tasks retained state <owner-id> --host <owning-host>`. To rely on the raw
report, retrieve the pinned manifest and compare the file's SHA-256 with the
manifest entry on the named host. Declare any authorized portable summary as its
own output. Fresh completion checks the summary using its declared target's
rules. Verification of the host-only report remains a separate custody step.

## Read and completion gates

`tasks doc <id>` with no target lists the task's documents: the
`show.inventory` rows as `{id, inventory, warnings}`, or under `--pretty` the
`show` references section (nothing when the task has no documents).

`tasks doc <id> <name>` prints one document. A bare name reads the spec or plan
link (`spec`, `plan`), a reference handle, or an attachment by name, declared as
a reference or not. Two ways to the same target (a handle on the spec link's file,
an entry for `files:<name>`) are one document; a name that reaches two different
documents fails `ambiguous`, naming the form that selects each. `ref:<handle>`,
`files:<name>`, `--spec` and `--plan` each select one kind and take at most one
target. A name that reaches nothing fails `doc_not_found`, naming the listing.
A read prints exact UTF-8 body bytes, without newline/envelope/color/header even
with --json/--pretty. Directories/binary files fail `ref_not_text`; missing or
pending targets fail `doc_not_found`. Attachment reads require live audited
storage; logical multipart reads reconstruct verified text and individual
members cannot be used to bypass the logical declaration.

`show.inventory` orders spec, plan, explicit refs, source, then unreferenced
attachments by name. A live multipart attachment is one row under its
logical name (`files:<name>`); its catalog and part members get no row of their own.
Rows contain origin/location/status and entry metadata.
Refs resolving to the same spec/plan merge into that row; attachment refs replace
standalone rows. Spec and plan are always required, then refs marked required.
Missing outputs are pending; inventory never fetches external refs. Full Task
JSON has nonempty refs; summary rows omit them.

Every fresh done transition (including editor/edit and recurring/reopened
completion) requires local output files and attachments to exist. Special files
are refused. `--force` cannot bypass `ref_output_missing`. Produce the outputs
or explicitly remove their refs; drop and external outputs are not checked.
Repeating done on an already closed task still releases its claim even when an
output has since vanished.

## External providers

Schemes match `[a-z][a-z0-9-]*`; the nonempty opaque remainder can include
spaces/quotes/colons/slashes but no CR, LF or NUL. A colon in the first path
segment reserves external syntax; `docs/plans/x:y.md` remains local. Working
document roots cannot contain a first-segment colon. Host configuration declares
trusted scheme commands; `files` is reserved for attachments.

Tasks invokes `sh -c '<command> "$1"' -- <remainder>` with stdin closed: the
remainder is one literal argument. The provider returns one UTF-8 JSON object
with nonempty single-line, NUL-free string `id` and string `body`; extra fields
are allowed. Successful writes store canonical `<scheme>:<id>`. Each strict
fetch has 30 seconds, 2 MiB stdout and a diagnostic prefix of at most 200 stderr
bytes. Remaining process-group members are terminated on shell exit or limits.
Providers must not daemonize or escape that group; escaped jobs remain their
responsibility, although pipe reads stay deadline-bounded.

Writes fetch changed spec/plan external links and verify a step only when its
plan/step changes. Alias changes count; unrelated edits work without a provider.
Document export and moving a task with an external step require successful
reads; a move without a step preserves external references without fetching.
Results are reused within a resolver/read, not an advertised durable cache.

`check` spends one five-second budget with up to four concurrent fetches,
prioritizing open stepped plans, other open plans, open specs, then closed-only
plans; references sort lexically within tiers and shared references fetch once.
Missing schemes/attempted failures warn `doc_unreachable` per open task;
unfinished references produce one priority-ordered `doc_unchecked` summary.
Local checks continue, and available plans still fail missing steps. Malformed
host settings are fatal.

`show`/`next` spend at most five seconds fetching a stepped external plan.
Unavailable open plans warn and omit step_found; closed plans warn historically
and use false. Without step, these commands do not fetch; specs never trigger
their optional fetch. External paths display stored references, local paths
absolute filenames. `--no-fetch` runs no provider for show/next/doc: show/next
omit external step_found without availability warnings; doc fails external
reads with `doc_not_found`. Local reads continue normally. For `files:<name>`
references backed by a blob attachment, `doc` verifies and streams UTF-8 text
from the local cache or fetches on demand; `--no-fetch` permits verified cache
hits and fails explicitly on a cold cache without contacting the remote, and
binary blobs fail `ref_not_text` before emitting stdout.

## Failures and rollout

Missing local plans for open work, unsafe attachments and unreadable present
files remain errors. A closed missing plan warns with step_found false when a
step exists; a readable plan still checks its heading. A skipped fetch establishes
neither availability nor absence. Exact stored-string filters do not discover
equivalent provider aliases.

Upgrade host binaries before adding provider settings, and every synced-record
reader before creating external links. Remove settings before downgrading the
host and remove external links before downgrading all readers. Workflow activation
requires the separately owned ops provider pilot: three clean full-backlog checks
per host with its real wrapper/web app, under five seconds with no doc_unchecked.
This reference neither activates providers nor claims that pilot has passed.
