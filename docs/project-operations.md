# Project operations and recovery

Type: guide; document types 1.
This guide covers project adoption, routing, record commits and lifecycle recovery.
See [ownership](ownership.md) for claims and [documents](documents.md) for link resolution.

Use the CLI for ordinary changes. Migration and recovery span records, checkout,
registry and host-local state; preserve every verified copy before deleting one.
Pause other hosts' writers when changing shared identity/storage. Local locks
cannot prevent unsynced remote writes. These procedures cover process interruption,
not power loss: rename/move/migrate do not promise fsync durability.

## Layout and adoption

| Kind | Registered root | Checkout | Records |
| --- | --- | --- | --- |
| in-tree | code checkout | root | root |
| linked | overlay project | foreign code checkout | root |
| detached | code checkout | root | separate records project |

`tasks init --prefix <p>` creates/registers in-tree records. From an overlay use
`init --prefix <p> --checkout <code>` for linked records. From the code main
checkout use `init --prefix <p> --records <existing-records-root>` for detached
records at `<records-root>/<p>`. --checkout and --records conflict. Detached init
writes prefix, checkout path/kind and git.commit=true in records, creates spec/
plan roots and pairs the host registry; nothing is written into code. Existing
config/comments are retained. Commit configuration changes separately.
After pairing, init (including `--force` and `--records`) refreshes the identity
snapshot from the registered root's committed `identity.toml`, without committing
configuration. No committed identity is silent; any refresh failure keeps the
previous snapshot and warns with the error and `tasks identity refresh <prefix>`.
Pairing still succeeds and init exits 0.

For existing records, declare custom spec/plan roots before init if needed;
configured lists replace defaults. Install the shipped tasks skill, adopt its
process/workspace policy in the project's agent guide, require prime at session
start and check before completion. Add checks only with a pinned binary source;
do not silently skip a missing tool. [Configuration](configuration.md) lists keys.

`where` reports project root/checkout/records/kind and holds_records. Within git
it stays in that repository, reports whether the project is registered there, and
reads the stage and retirement flag from the registered configuration. Outside
Git it walks configs without checking registration. The JSON `stage` field is
null when absent or invalid, with `stage_error` for invalid declarations.
An older worktree without a local config can report its registered policy while
ordinary task operations still require their usual records location.
`holds_records` also
recognizes tracked config in HEAD even when deleted locally. `root <full-id>`
prints the registered root. `projects --paths` displays detached record locations.
`projects` JSON rows add `name` and `purpose` from the snapshot when present and
reachable; the pretty table does not show them. Discovered-only entries appear in
`resolve --all`, not `projects`. In the pretty table a coloured prefix brightens
along the title scale with the project's last change (hot today, cold from the date
scale's horizon on; a retired project's at the cold end), and with kitty text sizing
each prefix draws at one of five sizes from 1.2x to 2x normal by its task count
against the largest listed project, on a log scale (the largest at 2x), and each
project row takes two terminal rows: the prefix draws from the upper one, bottom-aligned
when smaller than 2x, and the other columns on the lower one, so a row's name and
numbers share a line ([configuration](configuration.md#host-settings-and-document-providers)).
`resolve` is read-only: path classification precedes full ids and prefixes, and
id resolution does not prove a task exists. Each batch item can be resolved,
unregistered, ambiguous or invalid without failing other rows; registry errors
still fail the command. Use show to verify a task. Paths report via/location and
optional worktree/relpath; retired prefix aliases resolve while registered.

`resolve --all` lists every catalogued prefix in prefix order, including entries
discovered under a records store that this host has not registered. It conflicts
with positional inputs and `--stdin`. Registered projects retain their existing
resolution statuses and fields; discovered-only prefixes stay `unregistered`.
Enumeration keeps literal catalogue keys; explicit inputs still follow rename aliases.
Each readable records entry adds `entry`: config, records and declared checkout
paths, layout kind, shorthand, stage and optional profile, `color`, derived
`color_256` and `id_color`, retirement and feedback scope. A snapshot adds name, public aliases, purpose and source/refreshed metadata
(plus commit/blob for a HEAD snapshot). Unset optional fields are omitted.
An unreadable or malformed entry adds `entry_error` and a warning while other rows
continue. Path rows within a known records store add its root as `records_store`,
including the store root itself, missing suffixes and symlinked ancestors. An
in-tree project's own repository is not a records store.

`resolve --freshness` compares the registered root's committed identity (the
overlay root for a linked project). It adds `entry.freshness`: `current` when the
identity blob matches (or a seeded snapshot still has no committed identity), `behind` when
the committed identity differs, and `unknown` without a snapshot or accessible
root, or when git fails. Git failures also warn. Resolve reads configs and
registry metadata only: it never reads task records, writes or takes mutation
locks. Without `--freshness`, it runs no git except the existing fallback for an
unregistered path. An attachment write that a stopped command left behind stays as it
is until a command works on that project's records.

### Resolving a prefix to its checkout

A prefix named as an argument or through `--stdin` also says where the project's code
is on this host. Rows for `--all`, ids and paths do not carry these fields.

| Project on this host | `checkout` | Also |
| --- | --- | --- |
| Registered, config readable | the config's code checkout (the overlay's target for a linked project) | |
| Registered as detached, records directory does not exist | the registered root | `entry_error` |
| Registered in-tree or linked, root does not exist | none | `missing: true`, `entry_error` |
| Not registered, records moved to another host | the [records route](configuration.md#single-host-records-routing)'s checkout | `routed: {prefix, records_host}` |
| Not registered or routed | none | |
| Registered, anything else wrong, such as a registration left behind after its records moved | none | `entry_error` |

`status` is unchanged, so a routed row is still `unregistered`. `routed.prefix` is the
canonical prefix when the input is an alias. A `checkout` need not exist: the config or
route is the authority for where it belongs. To use the answer, take `checkout` when it
is set, treat `missing: true` as absent at `root` and `unregistered` as unknown here,
and treat anything else as an error to repair.

No `checkout` is in a retired records root or reaches one through a symlink. A config
that declares one gives its own row `entry_error` instead of `entry`, for `--all` too.
A records route that names one is invalid and fails the command.

## Taking up synced records

For a single-authority deployment, retire the former synced path before
resuming writers. A client removes each moved registration with
`tasks unregister` while writers are frozen and retains its identity in the
host-local route descriptor. The authority re-pairs its active code checkouts
to the new store. Keep independent registrations and retirements accounted for
in the [cutover inventory](records-sync.md#freeze-and-bind-the-inventory).

The registry is per host; the records stores are shared. Two commands bring a host
up to date with what other hosts put in a store it already knows (the parent of a
registered records entry; see `resolve --all`).

`notices` prints what this host must run, one row per item, and prints nothing,
in either format, when there is nothing; it exits 0 whenever it ran (a malformed
registry is an ordinary error, exit 1). It reads what `resolve --all` reads and
runs no git, so it suits a session-start hook. Rows are:

- `unregistered`: a discovered records entry that is not retired, is not the new
  name of a rename below, and whose checkout exists on this host. `command` is the
  exact init: `tasks -C <checkout> init --prefix <p> --records <store>` for a
  detached entry, `tasks -C <records> init --prefix <p> --checkout <code>` for a
  linked one, `tasks -C <records> init --prefix <p>` for an in-tree one.
- `unadopted_rename`: another host renamed a prefix this host still registers.
  `old` is the registered prefix, `prefix` the new one, and `command` is
  `tasks -C <checkout> rename <old> <new> --adopt`. It is found when a registered
  prefix no longer opens and an entry under another prefix sits at its registered
  root (a detached records directory moved, or an in-tree or linked config renamed
  in place), and for a [prefix handoff](#reclaiming-a-retired-predecessors-prefix)
  whose predecessor table this host has not imported while it still registers the
  successor's former prefix; the predecessor's rename is listed first.

JSON is `{"notices":[{"kind","prefix","old"?,"command","detail"}]}`. `--pretty`
prints one line per row: ``tasks: <detail>; run `<command>` ``. Entries that
cannot be read, retired entries and entries whose checkout is elsewhere are not
notices; `resolve --all` shows them.

`register [PREFIX...]` runs that init for every `unregistered` row, or only for the
named prefixes, each of which must be one: a named prefix that is registered,
retired, a rename's new name, absent from every known store, or whose checkout is
not here refuses with `validation` before anything is registered. `--explain`
lists the rows without locks or writes. JSON is
`{"explain","results":[{"prefix","kind","records","checkout","command","outcome","detail"?}],"warnings"}`
with outcome `would_register`, `registered` or `error`; every row is attempted, an
`error` row carries the init failure as `detail`, and any `error` row exits 1.
Init warnings are carried with the prefix in front. A retired entry is registered
only by its explicit init, and renames only by their `--adopt` commands.

## Missing record files

`show` and `doc` read a local task first, then the checkout named by that
exact task's held claim or park. An unavailable recorded checkout stays an error;
discovery does not bypass it. With no recorded location, `task_not_found` may
name physical record files observed in other Git worktrees of the same records
repository. Each hint offers explicit canonical `tasks -C <project> show <id>`
inspection; the failed command never returns a sibling task or reads a document.
The retry performs ordinary history, attachment and document validation afresh.

In-tree searches preserve the project's nested offset. Linked projects search
overlay worktrees, not code worktrees. Detached projects already share records
and never resurrect historical code-tree copies. Multiple matches remain
ambiguous, including identical files. Missing listed roots, malformed/unreadable
files, observed changes and exhausted limits make the search incomplete, never
proof that the task was deleted. No dependency or readiness authority changes.

Discovery inspects at most 64 other locations, reads at most 64 KiB per config,
1 MiB per physical record and 8 MiB total (including rechecks), and displays eight
matches and eight unresolved locations with omitted counts. Non-UTF-8 paths
require manual inspection. Symlinks/special files in the config or record
position are unresolved. This is bounded file observation, not an atomic
snapshot or a wall-clock bound on blocked filesystem I/O.

Missing-record writes use the same observations when no exact-task claim or park
names a checkout. An exact write retry requires one stable match, a complete
search, the same known original shorthand project, and known occupancy. Unknown
occupancy or foreign/unknown shorthand offers canonical show inspection only;
changing `-C` must not rebind secondary bare task IDs. Nothing is written or
consumed from command inputs during the refusal.

Another session's Live or Unverifiable claim on any task in the discovered
records home withholds ordinary write retries. `note` may instead name an explicit
in-place append alternative, retaining the holder's claim. For a main records
checkout seen from its Git worktree, unoccupied guidance leads with integrating
the record into the caller's branch before offering the explicit main write.
Occupied main calls for coordination, not waiting for main to merge elsewhere.
This more helpful discovery guidance is distinct from the existing strict
claim/park missing-record remedy, which retains its behavior.

For linked projects, a code checkout/worktree claim occupies the registered
overlay records home that current routing opens. It does not occupy every
overlay branch with the same code binding. Mapping reads no task histories and
shares the discovery location/config-byte limits; incomplete mapping withholds
all write retries, including notes. Known occupants remain visible alongside
uncertainty. Feedback recurrence does not enter missing-record discovery.

`note --stdin` checks the target record before reading the stream. A missing or
stale-record refusal does not wait for input or EOF. When a retry is offered,
supply the same input again; the printed command cannot transport stdin. Batch
validation remains all-or-nothing, including review flags and empty-line errors.

## Publish records for cross-project dependencies

Foreign dependencies use the upstream project's **registered records**, including
when the command runs in an upstream worktree but routes a write to another
project. Same-project dependencies use the invoking checkout's records. Inspect
`tasks projects --paths` and `tasks where` to distinguish these layouts:

- **In-tree:** code worktrees have separate records. Publish a new upstream
  record into its registered checkout before adding the foreign edge. Publish
  its completion there before expecting downstream readiness.
- **Linked:** the registered overlay holds the records. Integrate records from
  an overlay branch into that overlay, rather than into the foreign code tree.
- **Detached:** code worktrees share one records home. Write and commit there;
  no record-only code-branch integration is needed. Follow any commit warnings.

A direct `show` may read a missing record from its claim or park location, or
offer an inspection hint from worktree discovery. Neither publishes the record
or changes dependency authority. Check a refused ID and the registered storage
first: an unregistered project or unavailable storage is not evidence that the
task exists in a worktree. Restore registration/storage before trying publication.

### Publish an in-tree or overlay record

Coordinate with the upstream owner before Git operations in either checkout;
the CLI's host-local mutation lock does not serialize manual Git, editor writes
or another host. Commit both histories first and inspect the publication diff.
Include only the needed task records (including required parents and prerequisites),
their required archive segments, attachments and linked documents. Preserve
attachment ledgers and exact payload versions.
Do not include runtime/configuration changes just to expose a dependency.

If the registered paths are unchanged since the branch point (or since the last
publication incorporated by the feature branch), restoring those paths from the
committed feature branch and making a path-scoped commit publishes them:

```sh
git -C <registered-checkout> restore --source=<feature-branch> -- tasks/<id>.md
git -C <registered-checkout> add -- tasks/<id>.md
git -C <registered-checkout> commit -m "chore(tasks): publish dependency record" -- tasks/<id>.md
```

Add needed artifact paths to each command. Verify their registered working tree
and index are clean before restoring, and compare those paths against the known
branch point or publication revision; a clean working tree alone does not prove
the registered history is unchanged. A restore replaces the whole file and is
unsafe when newer or divergent registered content would be lost.

For divergent histories, first merge the registered branch into the upstream
feature branch with its owner. Resolve the same task's record by retaining both
note histories and needed artifacts, with deliberately chosen authoritative
frontmatter. Do not fabricate a newer `updated` stamp. Same-stamp sibling records
must have identical resolved bytes before retrying a CLI write. Commit the
resolution, then publish just the reconciled paths, checking that registered
content has not advanced again. Run `tasks check` in both record homes and
verify the downstream dependency view and readiness after publication.

Keep the record-only publication as an ordinary commit, rather than a Git merge
that claims to have integrated omitted runtime changes. The eventual code merge
is a separate operation. A newly added task whose final bytes were published
identically merges cleanly. If the two copies differ, the later merge can have an
add/add conflict; resolve the same record's histories together, preserving newer
registered notes and metadata. This is not a collision between two different
tasks and does not call for a new ID. Merge the registered branch back into the
feature branch when practical to reconcile published records before code
integration. Do not overwrite another owner's active copy to make the merge pass.

### Publication and approval

Publishing a proposed plan's child is bookkeeping and does not approve the plan,
authorize implementation or activate runtime changes. Preserve its proposed
status and review context, and block each unapproved execution task with the
existing `tasks block` command before publication; record the actual review wait
on the task that owns the review. A foreign edge to that child waits for its
completion; creating the edge grants no execution or rollout authority. If the
upstream owner cannot publish it yet, keep the consumer blocked with a note
naming the intended prerequisite and link it after publication. A failed `dep`
write creates no edge and does not block the consumer by itself.

## Identity snapshots

`tasks identity refresh [<prefix>...]` refreshes records-entry snapshots from each
registered root's committed `identity.toml`. With no prefix it selects the current
project; rename aliases select their live prefix. `--all` selects every registered
project, reporting missing roots as `unreachable`. The registered root supplies the
identity even when invoked from a worktree or linked code checkout; linked projects
use the overlay's identity, relative to its directory within the repository.

The source is pinned to one captured HEAD commit and blob, never working files.
Malformed identities produce `identity_invalid`, a declared different prefix produces
`identity_prefix_mismatch`, and detached root HEAD produces `root_detached`; none
replaces the snapshot. No committed identity gives `no_identity`, preserving any
snapshot. `--from <file>` seeds one project only, with `source = "seeded"`, and refuses
`identity_committed` if the root has a committed identity, even a malformed one.

Only `[identity]` is replaced, preserving other config text. An unchanged identity
keeps its bytes and refresh timestamp; a HEAD move with the same identity blob also
keeps the original snapshot provenance. Refresh first holds the canonical project
mutation locks in prefix order, reloads/revalidates registration and refuses pending
lifecycle operations. Changed registration or alias routing while waiting gives an
explicit retry error. Each records repository is then locked across its batch and
receives one commit for changed configs opting into `[git] commit`, with
subject `chore(tasks): refresh identity snapshot for <prefixes>`. Configs without
that switch remain uncommitted; commit failures/deferred commits are warnings.

JSON returns `results` and `warnings`. Each row has `prefix` and `outcome`
(`refreshed`, `unchanged`, `seeded`, `no_identity`, `unreachable` or `error`), plus
snapshot metadata, changed fields and error detail when applicable. Every row that
read HEAD carries `branch` and `commit`, including later failures; `seeded`,
`unreachable` and failures before HEAD omit them. All requested projects are attempted,
and any `error` row makes the command exit 1.

`tasks check` compares its snapshot with the registered root's committed identity
(the overlay for linked records). A stale snapshot adds an `identity_behind`
warning naming `tasks identity refresh <prefix>`. Freshness never adds an error
or refuses a commit, and check does not refresh or write the snapshot.

## Detached pairing and relocation

Remove in-tree tasks/config from working tree and index before detached init;
otherwise `records_in_tree` refuses. A staged removal with HEAD still tracking
it is permitted so the removal commit can pass checks. Code main roots cannot
overlap other projects or share their common git directory. Projects may share one
records root and its repository: the derived `<records-root>/<prefix>` is checked,
not the root. It is refused when it contains or lies inside another registered
project's root or records directory, or when it is in another project's code
repository, including a worktree stored elsewhere. Other entries of the same
records root, in-tree and linked ones included, are not a conflict unless an
in-tree entry shares the derived directory's repository as a separate worktree
when the records root itself is not in that repository.
Init refuses a linked worktree, a records root that is a file,
a derived path that exists as a file or a symlink whose target is broken or not
named `<prefix>`, a nonexistent records root and duplicate checkout declarations.

The records directory is `<records-root>/<prefix>`: the registry's `[records]`
value's name is the prefix, and a key that is an alias instead of a live prefix
is a registry load error naming the live prefix.

Run detached init on each host after records sync. A missing pairing yields
`records_unpaired`; a paired records directory that exists without a config
names the re-pair command; an old branch still keeping in-tree records yields
`records_moved` and is read-only history until merged/rebased. Plain init in a
paired checkout cannot undo detachment. Present invalid configuration never
falls back to another layout.

Before moving code, refresh `init --prefix <p> --force` on other hosts while old
root/storage exist (add --records for detached projects). Move the checkout,
then run the same detached init with --force at the new root on each host.
The first host rewrites a gone old checkout's config path and warns; commit that
config. A still-existing recorded checkout refuses relocation. Other hosts
repoint only their registries after synced config names the new root. Config is
restored if registry save fails. Until repaired, registry-wide reads name the
required command rather than guessing.

Location history keeps absolute current storage and former root/storage/until
tuples per host. Init/rename/adopt refresh it; unregister removes it. Preserve
all history when manually backfilling a pre-history move. Old binaries can drop
locations/records tables, so upgrade every registry writer first. A dangling
unchanged-root link retains recorded storage; a changed root clears current
storage when it cannot be found. Removed worktree paths can still resolve through
recorded former storage, without making that checkout writable.

## Record commits

`[git] commit = true` opts record writes into scoped commits, once per git worktree,
serialized per repository under `$XDG_STATE_HOME/tasks/claims/.commit-<common_hex>.lock`.
Default false is manual. Validated record saves and new task creation take that
lock before publishing a record or changing its claim and keep the same guard
through the commit. Prefix and any holds locks come first. A writer interrupted
while waiting at that boundary leaves the record, claim and index unchanged.
Commits from different worktrees of the same repository share the guard and
use their own indexes. When a forced start writes its halt audit in a separate
Git repository, it commits the attempted override in the authority before it
takes the target's commit lock. Commits include command record/attachment paths plus
anything a hook stages; concurrent git staging can also land. Subjects are
`chore(tasks): <verb> <ids>` (add/feedback include title, capped at 72 characters),
without attribution trailers. Migrate uses its source/successor/count subject
and ids in the body. Configuration edits from init/rename/retire/unretire are
not auto-committed.

Read-only status and diff calls run with `GIT_OPTIONAL_LOCKS=0` so they never
create `.git/index.lock`. Index-mutating Git calls retry briefly on transient
`index.lock` contention without unlinking `.git/index.lock`. Before staging,
each commit records its own paths and staged blobs in a per-worktree ledger
(`.commit-<git_dir_hex>.staged`); if a commit is interrupted or fails to
unstage on cleanup, the next commit in that worktree recovers its own staged
entries while still deferring on foreign staging.

A failure to take the pre-write guard aborts the operation. After a write,
`commit_unavailable`, `commit_deferred`, `commit_failed` and cleanup warnings
leave the record in place and preserve the write's success exit status. An automatic record
commit also defers with `commit_deferred` when a write adds or changes a local
`--spec`, `--plan`, or `input`/`context` `--ref` pointing to a records document
that is absent from the Git index, leaving both the record and document unstaged
and naming the combined `tasks commit <id> <doc-path> -m "<msg>"` recovery command.
Inspect paths/index,
clear the cause, then run `tasks commit [--project <p>] [<id|path>...] [-m <msg>]`
to commit specific task IDs (`tasks/<id>.md` plus `tasks/files/<id>/`),
records-relative paths (such as `docs/specs/...` or `docs/plans/...`, which
require `-m <msg>`), or with no targets every uncommitted file under `tasks/`;
this explicit command ignores the switch and fails if it cannot commit.
Retired projects allow explicit config (`tasks/.config.toml`) and working-document
path commits; task IDs, task directories and ordinary no-target sweeps remain refused.
Git repository selection ignores inherited hook GIT_DIR/COMMON_DIR/WORK_TREE/
INDEX_FILE, except the migration guard deliberately checks the committing index.

Prefix and records commit locks remain blocking kernel locks. A contended lock
prints a stderr notice after 2 seconds, then no more often than every 30 seconds,
identifying the project or records repository, lock path and elapsed seconds.
Known records/common-directory labels are bounded and control characters escaped.
Linux holder PIDs come from a device-and-inode match in `/proc/locks`; a PID is a
kernel snapshot, while unavailable, malformed or mismatching observations stay
explicitly unavailable. With a PID the notice adds the holder's `cmd=` (its argv,
quoted and cut at 160 characters), `running=` for the deepest process down its
single-child descendant chain (such as the check a pre-commit hook started;
omitted when the holder runs none), and `waiters=`, the count of blocked `->`
entries on the same lock, this process included. Flock grants are not FIFO, so
the count is not a queue position. Each part reads `unavailable (<reason>)` when
its `/proc` read fails. Neither is permission to steal, unlink or kill a holder.
One acquired-after-wait line follows a displayed notice. Diagnostic failures are
nonfatal and never enter JSON warnings or prevent a record commit; no holder
sidecar or timeout is introduced. Same-prefix writers remain serialized for the
whole operation, including retained payload inspection.

## Staged checks

`tasks check --staged` audits a project's records as the index Git will publish them,
for a records repository's pre-commit hook. It reads the index Git names in
`GIT_INDEX_FILE` (a temporary index for a pathspec commit; relative to the working
directory, as Git sets it for hooks), or the repository's own index outside a hook. A
`GIT_INDEX_FILE` naming no index of the repository and worktree holding the records, as in
a code checkout's hook, is refused (`staged_snapshot`): that commit publishes no records.
An index belongs to the repository an exported `GIT_DIR` names, else to the Git directory
it lies in, else (an index named by hand, outside every Git directory) to the repository
of the working directory, whatever `-C` says.
The check writes the staged tree of the records directory with `git write-tree --prefix`
from a private copy of the index, so it takes no index lock and changes no index, and opens
the project from that tree's config at its real records path, so relative checkout
paths, registry comparisons and Git reads are those of the project itself. A staged
config whose prefix differs from the working copy's is refused.

Plain `tasks check` remains the full audit of the working tree. It also accepts the
shared read-scope flags (`--project <prefix>`, `--all-projects`, `--group <name>`,
with or without `--growth`; all conflict with `--staged`): single-project checks match
local output, while wide scopes combine every reachable active project into one report
with `project` set on each finding and growth row, unreachable members reported as
`project_unreachable` warnings, `growth` sorted globally by `record_bytes` then `id`,
and a non-zero exit when any covered project has errors. In a Git-backed records
directory it also refuses a task record the index changes from HEAD to an unsupported or
malformed one. That guard reads the index being committed in the records repository's own
hook and the repository's own index everywhere else, a code checkout's hook included.

Two routes give the verdict, and the exit status and findings follow `check`:

- The full staged audit copies the staged tree to a private temporary directory with
  `git checkout-index` and runs every rule of `check` with records content (task files,
  note archives, attachments and records documents) read from that copy. Unstaged
  edits neither hide nor block what the commit publishes. Findings name the records
  directory, not the copy; paths a record names are still compared with the records
  directory. Other projects' records, including another project staged in the same
  commit, are read as they stand in their registered checkouts: the hook checks each
  staged project, but a cross-project dependency or cycle is judged against the other
  project's working tree. An interrupted check can leave its copy, a private
  `tasks-staged-<pid>-*` directory under the temporary directory, behind.
- The ordinary-note route accepts, without the full audit, a commit whose only change
  to the project is plain notes appended to one existing record. It requires that
  HEAD's records tree is one a staged check on this host already accepted, checked
  against that HEAD or an ancestor; that the staged tree differ from HEAD's only in
  that record, modified in place; that both versions parse with the same fields
  (besides `updated`), body and note archives; and that no appended note is a ledger,
  multipart, retention, archive or move note. It then validates the lineage and the
  HEAD retention history of the records HEAD changed since the accepted check. The
  route never refuses: anything it cannot establish goes to the full staged audit, and
  it reports no warnings. Projects declaring retention recovery always take the full
  audit.

Each passing staged check records its HEAD, HEAD's records tree and the accepted tree
under `$XDG_STATE_HOME/tasks/staged-checks/`, keyed by repository, records path and
project and by the running binary (version and file identity), the project registry and
the host configuration; a change to any of them starts again from a full audit. A record
written by another version is replaced; one this version cannot read refuses the check
and names the file to remove. The note route
does not revisit what lies outside the staged tree and may have changed since the
accepted check: other projects' records, the code checkout, external documents and Git
refs. The next full staged audit, or a plain `tasks check`, reports those.

The records repository's hook selects the projects with staged paths, refuses a project
directory whose index holds files but no config, skips a directory removed whole, and
runs `tasks check --staged -C <project>` with an absolute `GIT_INDEX_FILE`. Every host
writing the repository needs a `tasks` that knows `--staged` before the hook calls it.

## Record-write timing log

Every record write that reaches the commit path and every `tasks check --staged` run
appends one JSON line to `$XDG_STATE_HOME/tasks/timing/record-writes.jsonl` (or
`~/.local/state/tasks/timing/record-writes.jsonl`), beside `claims/` and
`staged-checks/`. Record-write lines are appended only after the repository commit lock
is released, so logging adds nothing to the lock hold. Appends are non-blocking and
best-effort: a failed or refused log write never fails, delays or warns on the command
and never enters JSON output. When appending would push the active file past 10 MiB, a
non-blocking rotation shifts up to two backup files (`record-writes.1.jsonl`,
`record-writes.2.jsonl`), bounding host-local storage to at most ~30 MiB.

The log holds verbs, IDs, the records repository root, timestamps and durations only:
no note text, titles, commit messages or paths outside the records root.

Every line carries `v` (`1`), `kind`, `at` (UTC RFC 3339 with millisecond precision,
`YYYY-MM-DDTHH:MM:SS.mmmZ`), `prefix` (project prefix, or comma-separated sorted
prefixes when one commit covers multiple projects) and `records_repo` (canonical
records repository top-level path):

- `kind: "record_write"` — `verb` (command verb, such as `"note"`, `"add"`, `"commit"`,
  `"identity refresh"`, `"retained"`), `prefix_lock_wait_ms`, `commit_lock_wait_ms`,
  `hold_ms` (total commit-lock hold), `staging_ms`, `commit_ms` (`git commit`, including
  hooks and staged checks), `cleanup_ms` (ledger removal, post-commit verification or
  failure unstaging), `outcome` (`"committed"`, `"deferred"`, `"failed"` or
  `"nothing_to_commit"`), and optional `commit` (Git commit SHA when `outcome` is
  `"committed"`).
- `kind: "staged_check"` — `route` (`"note"` or `"full"`), optional `reason` (present
  when `route` is `"full"`: `"guard_error"`, `"recovery"`, `"no_head"`,
  `"unvalidated"`, `"not_one_record"`, `"not_append"`, `"structured"` or
  `"note_check_failed"`), `wall_ms`, `tree` (staged records tree Git object ID), and
  `outcome` (`"passed"`, `"failed"` or `"error"`).

## Move tasks and resume

`tasks move <id> --to <prefix> --explain` diagnoses without locks/writes. Fresh
move requires an open, unparented, childless, unclaimed task in its registered
checkout and a live destination. Destination docs/needs/dependencies validate.
Apply without --explain preserves fields, notes and live attachments, carries
this host's park/escalation, and leaves a read-only moved tombstone. Archived
note segments remain at both identities. Existing dependents follow moved_to;
new writes/refs to the tombstone refuse and name the replacement command.

MoveOut reports source/new id, fresh/resumed/complete recovery, attachments,
park, inbound dependents and per-root paths. Commit listed paths when auto-commit
is off. Inbound scanning cannot inventory unreachable projects. A successful
rerun writes nothing; interrupted --explain says resume. Rerun the exact command
to finish forward from the host journal. Pending journals freeze both ids and
project lifecycle operations with move_pending; reads continue. Check separates
reachable absent/mismatched pairs (move_incomplete) from an unreachable/unparsable
counterpart (move_counterpart_unreachable). The latter proves nothing about
completion. Other hosts' parks stay keyed to the old id.

### Move manual undo

Prerequisite: surviving journal and verified source/attachment recovery bytes.
Pause writers. There is no undo command. Restore first, delete last:

1. Restore source_text; verify SHA256 equals source_digest.
2. Restore every journal attachment in the source directory with its journal
   digest, copying back from destination if necessary. If neither copy matches,
   preserve both and journal and stop; restore from verified git/other-host backup.
3. Restore source_park and source_escalation verbatim under the source id and
   confirm each reads equal.
4. Only after verification remove destination store entries, attachment directory
   and record. Never remove the sole matching attachment copy beforehand.
5. Remove journal last. Any failure leaves it and both projects frozen.

A forward rerun can finish instead only while every attachment has a matching
copy. Neither direction can reconstruct bytes from a digest alone.

## Prefix rename and adoption

`rename <old> <new> --explain` diagnoses without writes/locks/authorization checks.
Apply requires clean tasks/, no live claims and at most one git worktree. It
renames files/ids/local edges/config/registry and attachment directories, and
moves References paths at or under `tasks/files/<old>-<hex>` to the renamed
directory; body prose and notes keep their old spellings. Aliases
keep old spellings resolving while registered. A dependency's retired/live
spellings mean one edge; remove/add cannot rewrite it in one call.

Retained history adds a Git-backed source/lineage check: all operations must be
completed or proved reconciled and tasks/.config.toml must match HEAD. The edge
anchors the source commit/ref and old/new records subdirectories; historical
notes and attachment contents remain unchanged. No general move/migrate exception
is granted. See [retention](retention.md#project-rename-and-historical-locators).

Pending inventory freezes writes; rerun the same rename to finish forward.
Unexpected destination attachment directories (R9), missing on both sides (R10)
or source attachments appearing after inventory (R11) refuse recovery. Inventory
from pre-attachment binaries cannot load and blocks mutations host-wide: finish
with that binary, then explicitly move each task's attachment directory.

After another host's synced rename, `rename <old> <new> --adopt` updates only this
host's registry and stores. Live old/new claims block it. Use the refusal's
release/adopting remedy for unverifiable old claims only after the holder stops.
Detached rename moves the whole records project directory and updates pairing;
commit the directory rename with `tasks commit --project <new>` and no targets.
A completed rename leaves a host-local receipt in `tasks/rename-commit/` under
XDG_STATE_HOME (or `~/.local/state`). This commit route verifies the frozen config
and task digests, includes source deletions and destination additions under the
repository lock, and removes the receipt on success. A changed or missing task,
changed config or remaining source file refuses the commit and keeps the receipt;
a failed Git commit also keeps it. The default subject is
`chore(tasks): rename <old> -> <new>`; `-m` overrides it. In-tree renames use the
same receipt route for `tasks/`. Rehearse with isolated XDG_CONFIG_HOME and
XDG_STATE_HOME, never against live host stores.

### Reclaiming a retired predecessor's prefix

A retired project's records can be renamed and adopted without unretiring it.
The retirement date, reason and successor stay intact, and task edits remain
blocked. Move its checkout separately, using `init --force` with the existing
records pairing to record the new location.

For one retired predecessor and one fresh successor, reclaim the predecessor's
old prefix in two committed steps. For example, with `forge` retired in favor of
`forge2`:

1. Run `tasks rename forge forge1`, then `tasks commit --project forge1`.
   Sync the committed records before proceeding.
2. Run `tasks rename forge2 forge --explain`, then `tasks rename forge2 forge`
   and `tasks commit --project forge`.

Step 2 requires a reachable, retired `forge1` whose successor names `forge2`,
with no predecessor of its own, unfinished operation, claim, park or escalation.
Its completed Step 1 receipt must be cleared, its tasks must be committed, and
its former detached records path must have no uncommitted deletions or additions.
The two generations' six-hex suffixes must be disjoint; a collision refuses with
both IDs before any files change.

The predecessor must name the successor's immediate current prefix. If it names
an older alias of a successor renamed before handoff, the operation refuses with
an unsupported prior-successor-alias-history diagnostic. That alias still
identifies the successor on this host, but the single `successor_alias` field
cannot preserve additional earlier aliases and carried pointers on a fresh host.

Step 2 freezes the predecessor prefix `forge1`, successor alias `forge2`, and
predecessor suffixes in the successor's `[predecessor]` config and the host
registry's `[predecessors.forge]`, installs `forge2 -> forge`, and updates the retired config's
successor to `forge`. The rename inventory pins both configs' old/new digests;
rerunning the same rename completes interrupted stages. The receipt verifies the
predecessor config as well as the renamed task files. In a shared records Git
repository, the receipt commit includes that config. With separate in-tree
repositories it commits the successor and warns to run
`tasks commit --project forge1 tasks/.config.toml -m "chore(tasks): update successor"`
for the predecessor separately.

A host registered before cutover adopts `forge -> forge1` before
`forge2 -> forge`, even if both directory changes arrive in one sync. Run the
first adoption from the archived predecessor checkout and the second from the
successor checkout. After a checkout move, repeat
`tasks init --prefix forge --records <records-root> --force` there. A reversed
adoption order refuses with the missing first step.

Literal `forge-<old-suffix>` IDs route to `forge1`; `forge2-<new-suffix>` routes
through the host's alias to the current `forge`. `forge2-<old-suffix>` and a bare
old suffix in the new project remain not found. New task IDs reserve the frozen
predecessor suffixes, even when `forge1` is unregistered. A fresh host imports the
predecessor table and its required `successor_alias` when pairing the successor.
Register the final projects in either order with ordinary `tasks init --prefix
<p> --records <records-root>` from their checkouts (omit `--records` for in-tree
records). Reads of old IDs name the missing predecessor until it is registered;
after both registrations, carried migration links and `tasks check` resolve
through the imported alias. No manual alias creation is needed.

Init, rename and adoption accept an identical alias but refuse a name owned by
another alias, live project, group or predecessor before changing configs or
registry. If the shared metadata and host alias disagree, normal opens refuse
and `tasks check` reports `predecessor_registry_mismatch`. Re-run the appropriate
`init --force` command above to restore a free or identically owned alias;
conflicting ownership must be resolved first.

Current limit: later renames of either generation participating in a handoff also refuse before
mutation, because this single-predecessor format cannot preserve every historical
literal prefix after another rename.
A retired project's declared successor must remain registered and reachable to
check that bound against shared configuration. Register and pair the successor
before attempting an initial retirement rename; registering only the predecessor
or unregistering the successor does not permit later participant renames.
`unretire` also refuses for a handoff participant: clearing retirement would erase
shared successor evidence and permit a later rename to break historical routing.
For an ordinary retirement, `unretire` remains available once its declared
successor is registered and reachable; on an already active project it remains a
no-op.

### Prefix rollback

Prerequisite: surviving inventory and recoverable pre-rename bytes. There is no
single-command undo; git checkout alone leaves new untracked files and host state.
Scope every action to inventory entries; never blanket git clean tasks/.

For a retention rename, preserve the inventory's frozen config_payload together
with its fingerprints. Source commits and retained refs must remain available on
resume. Do not regenerate an edge from a later HEAD. Rollback restores the exact
source config/lineage with the owned task paths; never replace unrelated registry
or records changes. Do not delete protected attachments to get past a refusal.

1. Restore each missing source and verify its `from` digest before deleting its
   destination, and delete only when destination digest equals `to`. On failure
   keep destination and stop. Outside git, removed source bytes may be unavailable;
   forward recovery is then the only supported route.
2. Restore old prefix config if that stage landed. For detached directory moves,
   restore the old directory location and verified config before repairing pairing.
3. Restore the old registry project key, remove new key and old→new alias, and
   repoint every alias whose pre-rename target was old. Restore detached records
   pairing and groups/location history from a verified pre-change registry copy.
   Inventory is not a full registry snapshot; if the prior state is unknown,
   preserve both states and stop rather than reconstructing it by assumption.
4. Restore old claim-store parks and escalations from parks_store with ids
   re-prefixed, verify them, then remove the new store.
5. Remove the old-prefix rename inventory last. Keep it on every failure.

## Successor migration

`migrate --to <successor> --draft <file>` drafts one decision per open task in tree
order. Decide carry, drop or close; drop/close requires reason. Carry can settle
parent (carried id, successor task, none), rm_depends, links=drop and replacement
body. Drop/close release lists acknowledge every open outside dependent;
close includes carried dependents under their source ids, while carried tasks
remove edges to drops themselves. Explain reports all refusals, successor tree,
reasons/releases, wakes, inbound edges, removed edges/links and body diffs.

Review the exact `migrate <file> --explain --pretty` output with the user; commit
the decided list in source records before apply. Pause every other host's writers
of both projects through completion and sync. Apply, rerun that exact list after
interruptions, commit reported paths, then `retire --successor <successor>`.
The local journal freezes both projects except exact repair commands the refusal
names. It runs forward; there is no rollback command. Migration notes bind
`list: sha256:<digest>`. Resume revalidates but cannot detect unsynced remote writes.

A [decayed record](task-model.md#decayed-records) is closed, so the draft gives it
no decision and the migration leaves it in the source project with the other
closed records. It still satisfies nothing: a close decision whose task depends on
a decayed record reports that dependency as still open (`open_depends`, and
`still open:` in the closing note), as it reports an open one. Settle it with
`tasks revive <id>` or `tasks edit <id> --rm-tag decayed` before drafting when the
closure should not record it as open.

### Journal-less successor recovery

If the journal is lost after record writes, the refusal classifies unfinished
items. Keep the list unchanged and reconcile item by item:

1. For remaining carried attachments remove a source file only if the tombstone
   ledger says `detached: <name>: moved to <new id>` and destination SHA256 equals
   source. Never remove a note segment named by source note_archives; restore a
   missing/corrupt segment from a descriptor-matching copy or history.
2. For each carried park/escalation, compute expected destination by re-keying
   source to new id; change only park worktree to destination resume root. If
   destination absent, write and verify expected before removing source. If equal,
   remove source. If different, keep both unchanged and stop for human reconciliation;
   a newer destination park is normally retained, but never assumed equivalent.
3. For dropped/closed store entries, verify dropped/done record with this list's
   digest in its migration note before removing the source entry.
4. Commit uncommitted paths by pathspec in each repository, then rerun the same
   migrate command. Expected recovery is complete, not a newly invented migration.

Journal loss after only attachment copies can classify fresh; check reports prior
unledgered copies as attachment_orphan. Preserve/verify them before explicit
detach/removal. Journal-present manual undo follows move undo per task, verifying
every restoration before any destination removal; journal last. Other hosts'
parks remain source-keyed. Power-loss recovery is not promised.

## Retirement and backfills

`retire --reason "<why>" [--successor <prefix>]` runs in the registered records
directory (the project root for in-tree and linked projects) and refuses open
work in any checkout, live claims or unreadable linked worktrees.
It writes retired date/reason/canonical successor. Writes from old worktrees then
refuse retired_project. Explicit reads warn; group/all-project reads omit it,
projects keeps the row and old ids still resolve. Explicit config and document
commits, prefix renames and rename adoption remain available. `init --force` may repoint a retired project while
preserving its exact retired date, reason and successor. If its old in-tree
checkout was moved away, init adopts the config at the destination; a reachable
retired authority cannot be replaced with an active or differently retired config.
Unretire requires a valid stage and removes the table for a project outside a
handoff. Commit the configuration separately. A handoff participant
keeps its retirement and shared successor evidence. Unregister removes host registration/aliases/history,
not shared task history. Broader project lifecycle coordination belongs to ops.

Decayed records are closed, so they neither block `retire` nor need settling
first; they stay with the retired project. A retired project takes no writes, so
its decayed records can be revived or confirmed only after `tasks unretire`, and
`revive` refuses a whole call whose set reaches one, naming `tasks unretire`. A
task in another project that depends on one of them waits on it, and `check`
reports `decayed_dep` there. Its owner settles the wait by removing the
dependency (`tasks dep <id> --rm <ref>`) or by unretiring the project and then
reviving or confirming the decayed record.

`tools/review-backfill` and `tools/wait-backfill` are one-time migration helpers,
not ordinary review commands. Use --tasks to pin the binary, --root for the
project and a persistent --state directory. --freeze-only writes a per-prefix
snapshot without applying. Review backfill freezes unreviewed ideas whose latest
scope/curate note establishes prior review. Wait backfill freezes stranded ideas
with unchanged list/show stamps; it follows moved references and auto-decides only
one resolved open target. Judge entries need leave, awaiting_user or dep decisions.

Before --writers-paused apply, pause every record writer on every host. The flag
confirms operator coordination; a local live-claim check is additional protection,
not distributed exclusion. Every snapshot is validated before applying; each
unchanged eligible entry gets a checkpointed outcome, changed entries are reported,
operational failures remain retryable. Keep snapshots for reruns and inspect all
failed/uncommitted/remaining/undecided results: exit 0 alone does not mean all
decisions were applied. Recover record commits with tasks commit before writers
resume. Do not weaken stamp checks, invent evidence or delete the helpers as part
of documentation migration.
