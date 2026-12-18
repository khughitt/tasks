## Closing stale and duplicate tasks

Closing is `tasks drop <id> "<message>"`, never an edit of status. The message starts
`curate: stale;` or `curate: duplicate;`, names the pass, and carries the evidence, so
the reason is in the record. Run each form as `tasks -C <root> ...` ([§2](SKILL.md#2-one-root-per-task)):

    tasks drop <id> "curate: stale; <pass>; delivered: <commit> <one line>"
    tasks drop <id> "curate: stale; <pass>; premise gone: <commit, task id or document> <one line>"
    tasks drop <id> "curate: duplicate; <pass>; of <survivor-id>; folded in: <what, or nothing>"

A pass closes only a task it drew: in a sampled pass, a sampled task.

Before a *premise gone* or *duplicate* closure, read
`tasks show <id> --all-projects` for the closing task. Its `dependents` field and any
warning that a registered project is unreachable decide the guards below and the
re-point step.

Before the drop, record the task's status, review marks (`reviewed`, `awaiting_user`)
and deferral date for the undo: the drop clears them.

**A duplicate.** Before the drop:

- Pick the survivor: the task with more settled structure (scoped, linked to a spec or
  plan, parented, depended on) stays; on a tie, the older. A task that carries
  attachments is the survivor regardless: attachments and `files:` references resolve
  only on their own task, and curate-tasks does not attach. When the survivor is the task
  the pass drew and the other was not drawn, the pass closes nothing: the drawn
  task's verdict is `keep` or `refined`, and the other task is named in the summary's
  **proposed closures** with `not sampled` in place of a guard. A sampled pass also
  flags it, as [Incidental fixes](maintenance.md#incidental-fixes) says.
- Fold in anything only the closing task says: facts, a reproduction, the original
  report text, as a `--body` edit of the survivor. A duplicate feedback report folds in
  as a recurrence: its `from:` tag (`--tag`) and a one-line note on the survivor, which
  is the absorb note below.
- Re-point every open task that depends on the closing one to the survivor:
  `tasks dep <dependent> --on <survivor-id> --rm <closed-id>`. Dependents are the
  `dependents` field of `tasks show <id> --all-projects` read above; `search` does not
  read dependencies. That field lists closed dependents too. They are history and are left
  as they are: re-pointing one would rewrite a finished record and leave it depending
  on open work.
- Keep the user's ask visible. When the closing task carries the user's words (read as
  the last guard below reads them) and the survivor's origin is `agent` or unset, set
  the survivor's origin to what the merged record now is by the tasks skill's
  definition: `user` when every ask in it is the user's (a survivor whose origin is
  unset only because it predates the field, and which holds no ask an agent added),
  `mixed` otherwise. Write `tasks edit <survivor-id> --origin <user|mixed>` with the
  stamped evidence note the tasks skill requires for an origin correction (below).
  Without this the ask leaves the goals report, and a later pass could close the
  survivor on a "premise gone" judgment the guard was meant to stop. This is one more
  permitted edit, for this case only.
- Revalidate everything the closure writes. Take each one's `task.updated` when you
  first read it. Immediately before its first write the pass re-reads the closing task,
  the survivor and each open dependent, and checks each is still idea, todo or blocked, has the
  same update stamp, and has no live or unverifiable claim. Sampled and sweep passes
  also allow shelved survivors and open dependents. If any fails, nothing is written and
  the closure is skipped with the reason; a sweep retries it at its close.

Then write, in this order: the fold-in, the origin edit and its note, the re-pointed
dependents, the absorb note, and the drop last:

    tasks note <survivor-id> "origin: <user|mixed> after absorbing <closed-id>; <pass>; <evidence>" --stamp
    tasks note <survivor-id> "curate: absorbed <closed-id>; <pass>; <what was folded in>; dependents re-pointed: <ids, or none>"

**Guards.** The pass does not close, and records a proposal instead, when:

- the task is `doing`, has a live claim or a park, has open children, is a lane, is
  tagged `halt`, or recurs (`every`);
- the task has unsettled retained custody: off-tree evidence, a plan workspace or a
  worktree it still owns, or incoming custody another task named it to receive. `drop`
  does not refuse such a task and `check` stays clean, so the closure would leave the
  item without an open owner. Read the state with
  `tasks -C <root> retained state <id> --all-projects` before a closure, not by searching
  notes for `kept`: an item kept in one note may be released in a later one, and another
  task (across any registered or retired project, including across `moved_from`/`moved_to`
  chains, retired-prefix aliases, `[predecessor]` displaced suffixes and
  `[retention_lineage]`) can owe `kept` custody naming this task as `next_owner` with no
  `kept` note on `<id>` itself. Bare `retained state <id>` (`incoming.scope == "project"`)
  never clears curation closure. The guard holds whenever
  `tasks -C <root> retained state <id> --all-projects` refuses, `complete` is `false`,
  `incoming.scope` is not `"all_projects"`, `incoming.complete` is not `true`, `items`
  contains an effective `kept` item, `incoming.items` is non-empty, or `operations` has
  an unfinished retention operation. If `tasks -C <root> retained state <id> --all-projects`
  refuses (including an unrecognized `--all-projects` option on a secondary host that
  synced `tasks` `main` before rebuilding), treat custody as unresolved (the guard holds)
  and rebuild the host's binary with `just install` in the `tasks` main checkout before
  retrying. The guard holds for a duplicate too: moving custody to the survivor is a
  retained transfer, which a curation pass does not do;
- closing a duplicate would need a write to a survivor or open dependent that is
  `doing`, live-claimed or parked, or to an open dependent in another project, or to a
  survivor that is itself held: it has an open named decision (`decisions` with
  `state: "open"`), its latest format-1 note is a pending proposal, or it is an idea
  waiting on the user. The absorb note would interfere with that pending decision;
- both tasks of a duplicate pair carry attachments;
- the verdict is *premise gone* and the task has open dependents. A dropped dependency
  counts as satisfied, so the drop would offer agents work whose prerequisite will
  never exist. *Delivered* with dependents is closed: releasing them is correct;
- the verdict is *duplicate* or *premise gone* and `show --all-projects` warned that a
  registered project is unreachable. It still exits 0, and the dependents it lists may
  then be incomplete;
- the verdict is *premise gone* and the task carries the user's words: origin `user`
  or `mixed`, or, where origin is unset, an occurrence note labelled `user` or `mixed`,
  which is the tasks skill's reading rule. Whether the user still wants something they
  asked for is theirs to say. Delivered work and exact duplicates of such tasks are
  still closed.

Where the proposal is recorded: for a task that is `doing`, claimed or parked, in the
sweep's ledger or the pass's summary only, and nothing is written to the task. For
other writable cases open a named decision. Use kind `suggestion` for a proposal to
close delivered work, and `drop` for a premise-gone or duplicate proposal. Reuse the
same `--id <uuid>` on retry.

    tasks -C <root> decision open <id> --kind <drop|suggestion> --origin curate --text "<verdict>; <pass>; guard: <which>; <proposal>"

**Undo.** A closed task reopens only to `todo`, and any status change clears its review
and deferral fields. The summary, or a sweep's report, prints for each closed task the
lines that apply, in this order, from what the pass recorded before the drop:

- `tasks edit <id> --status todo`;
- for a task that was an idea or blocked, then `tasks edit <id> --status idea` or
  `--status blocked` (a closed task cannot go to either directly);
- for an idea that was reviewed, then `tasks note <id> "<why it was reopened>"
  --reviewed`, with `--awaiting-user` if it had that mark;
- for a task that was deferred, then `tasks edit <id> --defer <date>`.

For a duplicate it also lists the dependents re-pointed to the survivor and what the
survivor absorbed: undoing the closure does not move those back. The original review
date cannot be restored.

Nothing is closed for being low value, unclear, old or unlikely. Those are not verdicts
the user granted.
