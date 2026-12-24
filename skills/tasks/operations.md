# tasks: task operations

Part of the [tasks skill](SKILL.md). Read this file when you file anything but a plain scoped task (an idea, shelf, goal, lane, cross-project piece or recurrence), pass `--source`, `--agent`, `--follows` or a stamp, edit fields, needs or tags, append notes with `--stdin`, move or archive a record, change hierarchy or dependencies, resolve an id collision, run `tasks decay` or `tasks revive`, or a refusal or `check` finding names a decayed task.

## Editing fields

Never edit `tasks/*.md` directly. Use `tasks edit --help` for field flags, additive
and clearing semantics, and editor mode. A flagless `tasks edit <id>` opens `$EDITOR`
only when stdin is a terminal; otherwise it refuses before creating an edit copy or
running the editor. Pass field flags for automation, or `tasks edit <id> --editor`
to explicitly run a scripted or GUI editor without a terminal. `--editor` conflicts
with every field flag. Notes stay append-only; the editor permits
only trailing-space/tab cleanup in existing notes.
For a multi-line body, read stdin with `tasks edit <id> --body - < body.md`
instead of passing the body inline.
Prefer a defined tag (`tasks tags`); add a dictionary entry when a new tag is worth
keeping. See the [tag dictionary](../../docs/configuration.md#project-settings).

`--source <ref>` records where a task came from (a URL, a message id, a note); tasks never interprets it.
`tasks list --source <ref>` finds everything filed from one reference, matched exactly.
A sourced `add` is idempotent: when the project already holds a task with that same source
*and* title (its title or `long_title` equal to the given title or `--long-title`), in any status, the existing id comes back as `action: "reused"` and nothing is
written, so refiling a batch from one origin never duplicates. The other flags on a reused
call are ignored, not merged — `tasks edit` that id if the record should change.

## Batch notes and reserved prefixes

For several notes on one task, `tasks note <id> --stdin < notes.txt` appends one
per line in order with one save (and one record commit when enabled). It conflicts
with TEXT. Empty input or any invalid line, including a blank or whitespace-only
line or a malformed reserved retention note, refuses the whole batch before
writing; errors name the 1-based `stdin line <k>: ...` number (`retained_input`
for reserved retention syntax). The `retained:` prefix is reserved on every
non-migration write path (`note`, `note --stdin`, `edit`, status transitions) for
Retention-1 JSON item records with integer `"version": 1`; non-JSON `retained:`
prose refuses and directs ordinary prose to a non-reserved prefix such as
`Custody note: ...`.
Notes share one whole-second `at` timestamp, which is not a unique note identifier.
`note --stdin` guards the target before reading input; a missing/stale record
refuses without consuming the stream. Supply the same input again when
following a printed retry.

## Stamps and recurrence

For creation and completion stamps, see the [stamp contract](../../docs/task-model.md#origin-and-provenance)
and `tasks add --help` / `tasks edit --help`. The value is
`<harness>[/<model>[@<effort>]]`, the grammar in relay's `docs/adapters.md`
(Model resolution): `codex/gpt-6.1-sol@high`, `agy/gemini-3.8-flash-tiered` when
no effort is recorded, bare `agy` when the model is unverified. `tasks` stores any
nonempty single line as given and does not check the grammar. When `TASKS_AGENT` is unset, pass `--agent` on `add`
only with the parts you know; when unsure, pass nothing — never guess. `feedback`
has no flag: set `TASKS_AGENT` on that invocation when known.
Under Codex (`CODEX_THREAD_ID` set), inline `TASKS_AGENT`/`TASKS_MODEL` are
ignored in favour of `relay model --harness codex` (unless `source.nearest`
names another harness matching `TASKS_AGENT`'s prefix); `--agent` still overrides.
Under Claude Code the model half is the enclosing session's model.
Recurring sweeps use `--every 30d` (positive whole days or weeks, up to 36500 days;
goals cannot recur). `done` closes normally, anchors the next cycle, and writes an
occurrence note. A due recurrence appears in `ready` still marked `done`; use `start`
before closing its next occurrence. Early runs are allowed. `list --periodic` shows
what is coming up; `edit --no-every` stops recurrence and clears its anchor.

### Lifecycle provenance

Lifecycle notes carry native harness provenance; see the [lifecycle contract](../../docs/task-model.md#references-and-notes)
for fields, source selection, and marker limits. Every host reading stamped records
needs a current `tasks`. Do not set `TASKS_SESSION` merely for obs.
Use `tasks note <id> "<text>" --stamp` for gate notes.

## Ids and other operations

An id copied from a sentence or a list may carry trailing punctuation: every positional
task id and id-valued flag (`--parent`, `--depends`, `dep --on/--rm`, `feedback
--recur`) strips a trailing run of ASCII periods and commas before validation. Embedded
or leading punctuation, other punctuation, and whitespace are still rejected, and
records and output stay canonical.

Inside a project, every one of those inputs also accepts the bare six-hex suffix:
`tasks show 4f2a9c` is `tasks show sci-4f2a9c` when the cwd (or `-C`) is in `sci`. The
suffix always means the project you stand in, even when `--project` or another id sends
the command elsewhere, and a suffix missing locally is not found rather than searched for.
Outside every project it is `invalid_id`; use the full id there and for other projects.

- An unscoped thought: `tasks add "<title>" --status idea -b "<why>"`. Ideas never appear in `ready`.
- A thought to revisit later: `tasks add "<title>" --status idea --defer 60d` (or a date,
  `--defer 2026-11-10`); every status change clears the date, so scope it with
  `edit --status todo` first and defer it in a second command when both are wanted.
- Deliberate idea review: `/scope [<id>... | --tag <tag>] [--project <prefix>]`. The same
  skill re-scopes a `todo` or `blocked` task named by id: re-check its premises, then narrow it.
- Not now, but kept: `tasks shelve <id> "<what would bring it back>" --defer 30d [--wake-on <id>]...`.
  Shelving releases your claim and clears this host's park and escalation, so no park
  follows it: `park` refuses a shelved task, and unshelving one just to park it loses the
  dated shelf.
  The required future date is a review checkpoint; any named target currently done or
  dropped also admits the shelf to `list --needs-review`, even before the date and
  while unrelated execution dependencies remain open. `wake_on` is review evidence;
  `depends` still controls execution. A shelved prerequisite remains open and blocks
  open dependents, triggering `check`'s `shelved_dep` warning: replace the shelf with a
  dependency on the awaited task (`tasks unshelve <dep>`, then `tasks dep <dep> --on <awaited>`)
  when one exists, unshelve or drop the edge (`tasks dep <id> --rm <dep>`) if the wait is
  no longer intended, or retain the edge, shelf and warning when the recorded wake condition
  is an intentional wait no task can stand for (notes never suppress the warning). A dropped target prompts a decision, not proof of
  delivery. For manual/external conditions use prose and a date, without inventing a target.
  Shelves remain open and discoverable in ordinary `list`/`search`; `ready`, `next`,
  `sample` and `prime`'s roadmap/ready sections exclude them. A park another host still holds stays in `list --parked` for cleanup.
  Reads never change status or write a wake note. Due dates or closed targets produce
  `woken`; no date or an unresolved target produces `stranded`, with repair warnings
  for missing targets. Closed/due evidence takes precedence over repair. Old undated
  shelves remain readable and incidentally editable; renew them deliberately.
  Renew with `shelve` to replace the whole date/target pair, omitting targets whose
  evidence has already been considered. Targets leaving `wake_on` (at renewal, unshelve,
  done, or drop) move to `related`. `edit --no-defer` cannot erase a shelf checkpoint.
  Shelved goals, lanes, parents and recurrences may carry checkpoints; a shelf parent's
  date does not prevent a new child. Parsing accepts retained shelf metadata in editor
  drafts; writers and `check` enforce `wake_on` only on shelves and `every` plus `defer`
  only on shelves. Ordinary goal/parent/recurrence restrictions resume on shelf exit.
  `edit --status shelved` refuses; `tasks unshelve <id>` returns an unreviewed idea,
  clearing date/targets and preserving execution dependencies, history and links. On a
  condition met, complete that handoff in the same session or explicitly renew the
  remaining condition and date. Scope still skips live/unverifiable claims and respects
  human decisions. Reopening a target removes its wake evidence; a close/reopen entirely
  between scans is not an event delivery guarantee. The checkpoint bounds this gap.

- Move the same work to another project: `tasks move <id> --to <prefix>` from the
  source's registered checkout. The task must be open, unparented, childless and
  unclaimed; refusals name the edit or park that settles them, and destination
  validation still applies. It preserves fields, notes and live attachments, and carries
  this host's park and escalation. The source becomes a read-only `moved` tombstone;
  writes and new references refuse with `moved` and name the new id. Existing
  dependents follow the pointer; their owners swap references with the command in
  `check`'s `moved_dep` warning. Under `[git] commit` the move commits each opted-in root;
  otherwise commit each root its `paths` lists. Rerun the same command after interruption;
  `--explain` diagnoses without writes or locks. While pending, writes to both ids and both projects'
  lifecycle commands refuse with `move_pending`. Recovery covers process interruption,
  not power loss; the journal and carried park are host-local. Update every host's
  binary before moving synced records: older binaries cannot parse the new fields.
  For counterpart findings or manual undo, see the
  [recovery limits](../../docs/project-operations.md#move-manual-undo).
- <a id="growing-records-and-wide-checks"></a>A growing task record and wide checks:
  `tasks check` accepts `--project <prefix>`, `--all-projects` and `--group <name>` (with
  or without `--growth`; all conflict with `--staged`). Single-project checks (local or
  `--project`) omit `project` on findings and growth rows. Wide scopes (`--all-projects`
  and `--group`) walk reachable active projects via the shared registry scope, emit one
  combined report where every finding and growth row carries `project` (unreachable
  members appear as `project_unreachable` warnings, and retired projects are omitted
  unless named by `--project`), sort `growth` rows globally by `record_bytes` descending
  then `id`, and exit 1 when any covered project has errors. `tasks check --growth`
  reports active bytes and complete
  logical-history counts. `tasks archive-notes <id>` is a read-only lossless
  note-archive preview. The shared-reader rollout is complete and apply verifies
  its own result. The owner (the session holding or closing the record) may approve
  applying to its own shared record only as the sole writer, with no other live
  claim. Any other shared record needs the user's approval of the exact source hash.
  Coordinate one writer across hosts; local claims alone do not prove that.
  Write a stamped note on the target naming the applying host before previewing,
  then preview, obtain any required approval, and apply with
  `tasks archive-notes <id> --expect <source_sha256>`. Nothing writes to the target
  between preview and apply (`start`, `park`, and notes also change the hash);
  a stale hash refuses. Inspect apply's `verified` output, synchronize the records,
  and run `tasks check` on the other host. A preview alone authorizes no mutation.
  `tasks show` JSON contains every verified archived note in descriptor order,
  followed by the inline suffix. Physical Markdown can contain `note_archives`
  descriptors and only that suffix; read full history through the CLI, and classify
  record versus attachment paths before recursive parsing. Required segments are
  immutable and cannot be detached. On missing/hash/count errors restore exact
  segment bytes from a verified source at the matching Git basis; never skip or
  sanitize required history. When the body dominates (at least half of active
  record bytes), preserve exact body bytes before shortening it with `tasks edit
  <id> --body`. Archival reduces active rewrite cost, not total evidence or
  full-read cost; existing cap/layout limits remain in force.

- Decomposing: `tasks add "<piece>" --parent <goal>` for each part; `tasks dep` only
  for ordering between the pieces. `tasks dep <id> --on <new> --rm <old>` swaps a
  dependency in one save; any failure in the batch changes nothing. A goal that is committed work is a `todo` with a
  body, however large; `idea` is for uncommitted thoughts. Goal completion follows
  [effective membership](../../docs/task-model.md#goal-completion). `drop` refuses while any local descendant is
  open and has no override — drop or reparent the subtree first
  (`tasks drop <child> "<why>"` / `tasks edit <child> --no-parent`).
- An effort meant to run beside the project's other efforts:
  `tasks add "<effort>" --lane -p <0-4> -b "<why it exists and its first milestone>"`,
  then decompose it with `--parent` like any goal. Lead the body with that paragraph:
  `prime` and `tasks lanes` show it as the lane's guidance, skipping headings above it.
  Make a lane only for a standalone effort; a sub-effort inside a lane is an ordinary
  child goal, and a write that nests a lane inside a lane is refused (`nested_lane`).
  A lane's priority ranks it in the lanes view and decides which lane wins a contested
  exclusive need; it never reorders `ready` or `next`. Pause a lane with
  `tasks block <lane> "<why>"`: its subtree leaves `ready`, `next`, and `prime`'s ready
  list until `tasks unblock <lane>`. `ready` and `next` warn about the paused work;
  `prime` shows the lane as `paused` in its lanes block. `start` on a task inside a paused
  lane still works. Never pause with `shelve`, which removes the lane from execution views and
  needs its subtree shelved first. `check` warns about a lane with no steps yet.
- Dispatching several agents at once: mark each self-contained task with
  `tasks edit <id> --parallel`, then `tasks ready --parallel -n <N>` for the set to hand
  out. The marker asserts only that marked tasks do not collide with *each other* — it
  says nothing about unmarked tasks or about work already in flight, so read `prime`'s
  `doing` list before dispatching. Re-examine a task's marker whenever its scope changes;
  a stale marker is a wrong assertion. `--no-parallel` clears it.
- Blocking on another project: `tasks dep <id> --on <prefix>-<hex>`; the other project must be registered (`tasks init` there).
  Foreign dependencies use that project's registered records, even when the command
  runs in its worktree but routes a write elsewhere. For in-tree/overlay records,
  coordinate with the upstream owner to publish the record and necessary artifacts
  before linking, and publish completion before expecting downstream readiness.
  `show`'s claim/park fallback and discovery hints do not publish dependency authority.
  Detached code worktrees already share one records home; commit records there.
  Follow [record publication](../../docs/project-operations.md#publish-records-for-cross-project-dependencies)
  for path-scoped publication, divergent histories and the later code-branch merge.
  Restore from a feature branch only when registered paths have not changed since
  the branch point or incorporated publication; otherwise reconcile both histories
  with the owner first. Preserve newer notes, metadata and artifacts.
  A proposed plan child may be published with its review context, but each unapproved
  execution task stays blocked until approval. Publication grants no implementation
  or rollout authority. If publication must wait, keep the consumer blocked with a
  note naming the prerequisite; add the edge when it becomes resolvable. A refused
  dependency write creates no edge and does not itself block the consumer.
- Informational links: `related` holds non-blocking task ids the record cites; it never gates execution, review, or done. Writers link new citations automatically on write (from body text, notes, park next steps, shelve wake text, and close messages). Use `tasks edit <id> --related <id>` for links the prose does not name, and `--rm-related <id>` to remove one; `--no-related` clears the list.
- Work spanning projects: a goal in the hub project, then one
  `tasks add "<piece>" --project <prefix>` per affected project and one
  `tasks edit <goal> --piece <piece>` each, which marks it a piece and adds the
  dependency. `goals` counts declared pieces as the goal's work; the goal reaches
  `prime`'s closeout when all effective members and direct prerequisites close. Verify the outcome then.
  `tasks edit <goal> --rm-piece <piece>` unmarks one and keeps the dependency;
  `tasks dep <goal> --rm <piece>` removes both. `tasks root <id>` prints where a piece
  lives.
- Id collision after a merge (git add/add conflict on the same `tasks/<id>.md`): keep one
  file, rename the other to a fresh id, fix its `id` field, then run `tasks check` and
  repair any `depends` it reports. If `tasks/files/<id>/` exists, split it by ledger
  before `git add` resolves the conflict:
  1. For each name live only in the loser's notes, move `tasks/files/<id>/<name>` to
     `tasks/files/<new>/<name>`.
  2. For a name both records attach, the record at `git show :2:tasks/<id>.md` came from
     the `HEAD` side, and the one at `:3:` from the merged side. Write each side's
     `git show :<stage>:tasks/files/<id>/<name>` into its own record's directory.
  3. Before staging, confirm `git hash-object <file>` equals
     `git rev-parse :<stage>:tasks/files/<id>/<name>`.
  4. Identical bytes (stage 0 only) are copied to both directories. If the merge is
     already committed, use `<merge>^1:` and `<merge>^2:` in place of `:2:` and `:3:`.

  `check` catches a file left under the wrong id, but not swapped bytes under a shared
  name.
- `tasks tree [<id>]` shows the hierarchy; `tasks edit <id> --parent <goal>` / `--no-parent` moves a task.
- If `tasks tree --help` lists `--deps`, run `tasks tree <id> --deps --pretty` to
  trace children and prerequisites across projects. Follow references to their
  expanded rows. Add `--all` to include closed branches.

- If help lists `--frontier`, run `tasks tree <id> --deps --frontier --pretty`
  to see the observed next actions for one root. The report deduplicates shared
  prerequisites and shows each action's owner, supporting record, affected
  work and goals. A linked user park and its decision share one answer. Check
  the waits and coverage before interpreting an action as a way to advance
  work: independent holds can remain, and a doing task's resume evidence can
  be unknown on this host. Use ready or next for ordinary pickup selection.
- Tab completion for ids and flags: `source <(TASKS_COMPLETE=bash tasks)` in `~/.bashrc`,
  or the same with `zsh` in `~/.zshrc` after `compinit`. See the README.
- Throwaway projects get a throwaway registry: `tasks init` registers globally in
  `~/.config/tasks/projects.toml`, and that entry outlives the scratch directory it
  names. For a demo, a smoke test, or anything under a temp dir, run
  `XDG_CONFIG_HOME=$(mktemp -d) tasks init --prefix <p>` so the registration dies with
  it. If you forget, `tasks unregister <prefix>` removes the entry; project files are
  untouched.
- Curating the corpus: the `curate-tasks` skill, shipped beside this one, as a sampled pass
  (`/curate-tasks`: random open tasks, one bounded maintenance pass each) or a whole-project
  sweep (`/curate-tasks --all`). Either may close stale and duplicate tasks. Never part of
  the session protocol.

## Task lifetimes and decay

An open task past its lifetime with no attention can be decayed: closed as `dropped`,
tagged `decayed`, and restorable. See [task lifetimes](../../docs/user-guide.md#task-lifetimes-and-decay)
for classes, attention, exemptions and holds.

- `tasks decay` without `--apply` is a read: it writes, repairs and commits nothing, so
  run it whenever the user wants to see what would decay. Run `tasks decay --apply` only
  at the user's request, never on your own initiative. After an apply, read `skipped`
  (`changed`, `member_skipped`, `refused`, each with a `detail`): a skip is not a failure,
  and the run exits 0. `--apply` refuses while any registered project is unreachable.
- To keep a task from decaying, tag it `keep` (`tasks edit <id> --tag keep`). A
  `tasks note` on the task or a neighbour (its parent, children, prerequisites or
  dependents) restarts its clock; a field edit that writes no note does not.
- Only decay adds the `decayed` tag (`reserved_tag` otherwise), and only the tracker
  writes the notes `decayed: ...`, `revived`, `decay confirmed` and `reopened`
  (`reserved_note` otherwise): reword the note.
- A decayed task satisfies nothing: its dependents wait, it wakes no shelf, and its goal
  cannot complete. `check`'s `decayed_dep`, a `done` refusal that marks an entry
  `(decayed: ...)`, `decayed_goal_members`, and the frontier's `dependency_decayed` and
  `decayed_member` rows name such a task. Settle each by whether the work is still
  wanted: `tasks revive <id>` restores it to the status it decayed from, with its decayed
  ancestors and prerequisites; `tasks edit <id> --rm-tag decayed` confirms the drop, after
  which it satisfies its dependents. Removing the edge (`tasks dep <id> --rm <ref>`)
  settles a `decayed_dep` wait that is no longer intended.
- `tasks edit <id> --status todo` and `--no-tags` refuse on a decayed task and name both
  commands. A `revive` refusal names its own remedy: a done or deliberately dropped id
  reopens with `tasks edit <id> --status todo`; a decayed record with no single standing
  receipt is confirmed with `--rm-tag decayed`, then reopened; a member in a retired
  project needs `tasks unretire` first, a project lifecycle change to raise with the user.
- A failed `revive` write exits 1 after committing what landed; run the same command
  again to finish. A revived goal's decayed children stay decayed (`left_decayed`).
- `tasks feedback` revives a decayed feedback task the report recurs on (or one named by
  `--recur`) and records the recurrence there, with a `revived <id> to <status>` warning;
  `--new` files a separate report instead.

## Follows

Set follows explicitly with repeatable `add --follows REF` or `edit --follows REF`;
remove with repeatable `edit --rm-follows REF`, clear with `edit --no-follows`.
Follows requires neither closure nor waiting, and asserts no replacement. Never
infer it from prose, source, concerns notes, dates, subject similarity or a plan.
Fields may overlap when each assertion is independently true. Preserve existing
source/related values: no historical conversion or backfill, including on touch.

A new deferred follow-up filed from a brief keeps that brief as source and sets
`--follows OLD`; it can name several predecessors. Source/title add reuse writes
nothing, including supplied follows: explicitly edit the returned task if needed.
A new correction to closed work sets follows and keeps the existing exact note
`concerns: <task-id> <defect|change|extension> — <one line>`; do not reinterpret
historical concerns. Until lore/obs adopt coordinated conventions, retain their
existing source/concerns requirements and set follows additionally when justified.
Ordinary plan steps use parent, not automatic follows. A cross-project effort's
hub declares its pieces (`--piece`), which keeps them as dependencies for completion
and counts them as its work; source alone supplies no membership or prerequisite. New work continuing a dropped task may follow it;
a replacement does not satisfy the dropped obligation automatically. A move is the
same work: follow its live successor, not its tombstone merely because it moved.
If provenance is uncertain, leave source unset. If a stronger relation is uncertain,
keep a prose citation/related rather than inventing it.

Show and next display outgoing follows, including foreign and unresolved ids,
and direct incoming followed-by rows (open or closed). Plain show searches locally;
next uses its existing local/group/all-project scope. An absent incoming field means
none found in that readable scope, not none elsewhere. Move-history matching follows
the focal work only; incomplete history warns once and keeps direct matches. Old/new
ids agree over the same complete scan/history, while local results across projects
can differ. A moved follower contributes only via its in-scope live successor.
`show --all-projects` widens that search to every reachable registered project;
next already has wider scope when it selects the focal task. No links are rewritten, and follows never affects next eligibility.
