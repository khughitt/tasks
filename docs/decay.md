# Task lifetimes and decay

Type: protocol; document types 1.
The decay and revive protocol is currently unversioned. It closes open tasks that
have gone without attention, records how to restore them, and restores them on
request. The [task model](task-model.md#decayed-records) defines the decayed record
and the [JSON reports](task-model.md#decay-and-revive), [configuration](configuration.md)
the lifetimes and opt-out, and [retention](retention.md) the custody clearance. The
[user guide](user-guide.md#task-lifetimes-and-decay) shows ordinary use.

## Participants

The operator chooses the scope and whether to apply. The CLI reads every
registered project's records, this host's claim store and the retained-custody
state, selects the set, and writes under each project's lock. Neighbouring tasks in
other projects can hold or restore a task, so an unreachable project limits both
commands.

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

## Lifetimes and attention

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

## Exemptions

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

## Holds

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

## Report

`tasks decay` reads the current project by default, or `--project`, `--group` or
`--all-projects`. Without `--apply` it is a read: it writes no record, repairs no
claim store and commits nothing. It prints the report: the lifetimes in effect,
the tasks that would decay, `held`, `exempt`, a per-project row with its open
count, the trend and warnings. An unreachable registered project is listed in
`unreachable` with a warning that the set may be wrong; the run still exits 0, as
it does when nothing would decay. `--pretty` prints the per-project table, the
list and the trend.

## Apply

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

## After decay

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

## Revive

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

## Trend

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

## Failures and known gaps

[Apply](#apply) lists why a run refuses or skips a task, and [Revive](#revive) what
refuses a call and how to resume one that failed partway.

Three cases can still leave a live task beside a decayed one: a neighbour noted
between its reread and the write, a dependency on a task added in another project
while the run writes, and a goal skipped after its member was written (the
required order writes a piece, or a child the goal depends on, first). `check`'s
`decayed_dep` warning shows the waits, and `tasks revive` settles each.
