# tasks: dependency, capability and quiet parks

Part of the [tasks skill](SKILL.md). Read this file when `start` refuses with `park_invalidated`, or you park with `--reason dependency`, `capability` or `quiet`, pass `--pin`, `--require` or `--declaration`, write a quiet-run `run:` note, or take a user through several items or questions.

## Parked discussion

A parked task can still be discussed. When a user answers a bounded set of items
(a review list, or a runbook they carry out) over one or more turns, use one park
for the whole phase, not a `start` and `park` per item. Only execution needs a claim.

1. **Release before the first question.** While claimed, save the artifact under review
   and settle this session's other active work. Park once. The next step names the
   items, the frozen revision, the worktree and what you do when the answers are in. A
   `review` or `decision` park links one named decision for the phase. Reuse an existing
   park only if its artifact, phase, worktree and next step still match. Then read
   `tasks claims --all-projects` and confirm that no `live: true` row is yours. With
   `TASKS_SESSION` set, your rows have exactly that `session`. Otherwise they have your
   harness's own session id (`CLAUDE_CODE_SESSION_ID`, or `CODEX_THREAD_ID` for a Codex
   thread), bare or after a `<harness>:` prefix. Do not compare with the session a park
   or note shows, which can be spelled differently. Park or finish any other claim of
   your own, parent and step tasks included, and leave other sessions' claims alone. A
   failed read, or not knowing your session id, does not confirm the release. Do all
   this before a native question tool too: it waits inside the turn, where no stop hook
   can remind you.
2. **Save each answer before the next question**, in one call from the recorded
   worktree: `tasks note <id> "<evidence>" && tasks show <id>`. The note names the
   revision, the items answered, each verdict, anything the answer authorizes or puts on
   hold and the items left. Answers given together share a note. When the reply completes
   a review round, add its `review:` note in the same call, before `show`. In the result,
   check that the task is open, the park is still this phase, no other session holds the claim
   and the revision still applies. If the task is closed, parked for another phase or
   claimed by another session, ask no more items, leave the claim and status as they
   are, and tell the user what changed; your note stands as evidence about the revision
   it names. If only the revision changed, the next action is yours. Record the round as
   `revise`, with or without findings, unless this reply already completed it: a round
   gets one note. Run `tasks start <id>`, withdraw the phase's linked decision (`tasks
   decision withdraw`) and do any work the reply authorized that still applies. Then
   freeze the new revision and park for the next round with a new decision. Tell the
   user what changed. Ask for the items it affects and those not yet answered; other
   answers still stand. If that leaves nothing to ask, do the remaining work instead of
   parking. If the note failed, read the record before retrying so that you do not
   duplicate it, and ask nothing further until the answer is saved. For a reply that
   only asks a question, run `tasks show` and answer without a note.
3. **Append evidence only.** Without a claim you may add notes that record answers,
   decisions, observations and hand-written `review:` rounds. Apart from the re-park in
   step 4, everything else waits for `tasks start`: editing files or task fields, flags
   that change review status, `gate:` notes, `tasks decision answer`, launching work,
   and anything that needs an exclusive resource. On a flow task the gate commands write
   the human review rounds after `start`, so save the verdicts as plain notes and write
   no `review:` note by hand. A park releases exclusive holds, so a procedure that must
   keep one between answers cannot run this way.
4. **Take work back in the same turn.** When an answer makes the next action yours (it
   authorizes a fix, or it is the last one), save it, run `tasks start <id>` in the
   recorded worktree with the usual pickup checks, confirm the answer still applies,
   settle the phase's linked decision with `tasks decision answer`, and do the work. Do
   not end the turn by promising to continue or leave the task parked on the user. If
   `start` refuses because another session holds the task, stop as in step 2. If it
   refuses with `stale_copy`, follow that error's remedy first: `park` refuses in the
   same checkout too. If it refuses for another reason, or the work is blocked, run
   `tasks park` again with the real blocker and who acts next, so the task leaves the
   user's queue unless the user must clear the blocker. This re-park needs no claim.
   When `start` refused, the linked decision stays in `tasks list --pending`, though the
   user has answered it, so say in the next step that the next `start` settles it from
   the saved note. Never use `--force` to keep the conversation going. A user who says
   stop, wait or only answer is obeyed first.
5. **A fix ends the review round.** Before the fix, record the findings so far as round
   n with verdict `revise`. Start, fix, freeze the new revision and park for round n+1
   with a new decision. The items left, and any accepted item the fix affects, are
   reviewed against the new revision. Separate items of one unfinished review are not
   separate rounds.

After an interruption or in a new session, rebuild the phase from the park and the
notes and check the revision. If a saved answer already makes the next action yours, and
the user has not asked to wait, take the work back as in step 4. Otherwise ask only for
what the record lacks. Silence, a timeout or a cancelled question is neither an answer nor an approval. The park holds no
claim, so it never expires into one. Workers still follow
[Worker handoff](claims.md#worker-handoff).

## Dependency parks

A `--reason dependency` park must bind to live state before anything is written:
the task must have at least one open `depends` edge, or—with `--waiting-on agent`—watch
an open named decision on a different open task via `--on-decision <task>:<uuid>`.
`park` refuses before mutating the record or claim store when no open dependency or
decision watch exists, when any direct `depends` edge is unresolvable, when
`--on-decision` targets the same task or a missing/closed/resolved decision, or when
open dependency edges form a cycle back to the parked task. The stamped stop note
records open direct prerequisites (`; open deps: ...`) and any watched decision
(`; on decision <task>:<uuid>`). `prime`, `prime --summary`, and `list --parked`
reconcile dependency parks against live edges and watched decisions read-only,
exposing `wait` (`cycle`, `unknown`, `open`, `met`, `unbound`) without modifying
task records or claim stores; an open or unknown `awaited_decision` holds agent
pickers (`ready`, `next`, `lanes`) and appears as `park_wait` in `actions` `reasons`
(moving to `signals` once met or unbound). Re-parking without `--on-decision` clears
a prior watch. Non-dependency waits belong under `--reason environment` or `edit --defer`.

## Capability escalation

Escalate on an observable trigger, not a feeling: the implementation needs a decision
the spec or plan leaves unresolved; investigation reveals interacting behaviour outside
the assessed scope; a bounded attempt makes no progress or has no way to establish
correctness. Record the evidence in a note, then
`tasks park <id> "<where it stopped and why>" --reason capability --complexity <level>`:
the level must be at least the task's effective rating (its record, or an existing
escalation, whichever is higher) and above your cutoff, and it is
written to the record and to the shared store so no checkout's picker offers it under
that cutoff again. When no level above the cutoff exists, `--waiting-on user` instead,
so a person can decompose or reassign it. An environment or credential failure is
`--reason environment` and never raises the rating.

## Quiet parks, pins and run notes

When a preflight or benchmark refuses on host load (CPU, GPU, load average, a
competing application), park with
`tasks park <id> "<the check to rerun, then what follows>" --reason quiet --waiting-on user --minutes <n>`.
`--waiting-on user` is what keeps `ready` and `next` from handing the window-queued
work to an agent by day; it does not say a person must attend. That is the
presence condition: the default `unattended` means a runner can carry the work out
once the window opens, and `--require user-present` means a person must run or attend
it. `--minutes` is the expected wall-clock length once started and is required;
the queue is read before bed. Without `--require`, the run needs an idle host and no
person (the desktop may stay up but nothing else runs). Name conditions with
repeatable `--require` instead; any `--require` leaves every axis it does not name
neutral, so `idle` is no longer implied:
- `--require idle --require tty`: the desktop session itself is the load and must be
  stopped first (`tty-preferred` suggests it; `wayland` needs an active desktop).
- `--require idle --require sessions-idle=all`: unattended, with every other harness
  session left open but quiescent (`sessions-idle=codex,pi` names harnesses).
- `--require idle --require user-present --require sessions-exited=all`: a person
  runs it with no harness session open. `sessions-exited=all` means zero sessions, so
  no agent can carry it out and `quiet --overnight` leaves it out; a scoped
  `sessions-exited=<harnesses>` stays eligible. A harness cannot be both exited and
  idle, and `sessions-idle=all` with `sessions-exited=all` is refused.
- `--require records-exclusive`: a records window that is not compute-bound (no
  `idle`); `stop-service=<name>,...` and `host=all|<name>` add services to stop and
  the hosts the run covers (default `host=current`).
`--require` is refused without `--reason quiet`.

For a job a quiet window may run without you, write a `quiet-job.v1` file and pass
`--declaration <file>`; it supplies `--minutes` and stays bound to the record after `start`.
Without one the park is listed as `undeclared` and no window runs it, though it can still be
run attended. Read [the reference](../../docs/quiet-jobs.md) before writing one. In short:
- Split the work into phases. Mark one `exclusive` only if sharing the host would spoil its
  result, and make a long one resumable with a small `unit_minutes`.
- Give `cpus` as a range the recipe really accepts and `memory` as one value.
- Pin the checkout the job runs in (`HEAD@<commit>`) and give each input file's sha256.
- Record a limit in `fixed` with its basis: the user's words and source, a decision id, or
  `"agent"` for your own call. Never present your own limit as the user's.
- Cite each accepted approval of another document in `approval[]` with every limit it set.
  An approval of the declaration pins the file's sha256 and is never written into the file.
- List in `needs` whatever no window supplies: root, a person, spend, a push.
Then run `tasks quiet-check <id>` and repair each `fail` or `unknown` row, or say in the next
step who clears it. To change a bound file, park again with the new one: approvals of the
old file no longer match it.

Add `--pin [<project>:]<ref>@<commit>[:<path>,...]` (repeatable, valid with any
reason) when the queued work was prepared against a ref, so a stale park is caught
before the window is spent. A pin without paths goes stale when the ref moves at all;
with paths it goes stale only when those paths changed, including touch-and-revert
and merges. Prefer path-scoped pins (lore-eabf70); use an exact fixed-base pin only
when the work really needs that base. Park refuses a pin that is already stale or cannot be
checked, and two pins on one ref (list their paths on one `--pin`). A pin is checked
on the host that parked it, at read time, and shows in `validity`: a `[?]` unknown
park still starts, with a warning, while an invalidated one (`ref_moved`,
`paths_changed`, `history_diverged`, `ref_missing`, `commit_missing`) is skipped by
`next`, `ready` and lanes, and `start` and `edit --status doing` refuse it with
`park_invalidated`. Refresh or re-park it, or start past it deliberately with
`tasks start <id> --force --reason "<why>"`, which records the override as a note.
Before booking quiet time, check whether a bounded share or a snapshot
would do. Rehearse the real Git-dependent runner in a disposable checkout
through launch and resume, including an unrelated advance and a bad input.
Record the result and full recipe on the task. For a moving landing pin the
reviewed topic and watch all changed and validation paths on main.
Before `start` clears the park, compare it to that recipe and capture each
valid tip (`observed_commit` or the unchanged pinned commit). Stop on a
missing, unknown or invalid required check even if you can claim for repair.

Only a truly fixed local main needs `--pin "[PROJECT:]refs/heads/main@COMMIT+hold=TASK-ID"`.
Omit the optional project and colon for a local target. Agree on the
target, reason, owner and release point. In that registered project with
detached records, create a separate task with `--tag merge-hold --related RUN-ID`
and block it. Record the full tip. Use the hold's full ID. Re-park old
exact quiet main pins before execution. Check the blocked status, tag,
run link and tip at pickup and before each dependent read. Git validity
alone cannot detect release. Close on cancellation or after the final read,
before the job lands.

Before integrating into a covered main, check
`tasks list --project PREFIX --tag merge-hold --json`. Proceed only on
complete success with empty tasks and warnings. Make the blocked landing
depend on each hold via `tasks dep`. Keep the run independent of its own
release. Prime warns about open holds. Cooperating writers must recheck
immediately before landing because a direct Git write can bypass this.

The next step lists the run's phases and their minutes
(for example build, run, analysis), plus any refusal or hang an earlier attempt of the
same recipe hit. The person then knows what can go wrong before they give up the
machine. `quiet` is not `environment` (a missing tool or a restart) and not
`decision` (a session the person must attend).
Every attempt at a quiet run ends with one note, refused attempts included:
`tasks note <id> "run: <actual> min (est <n>, <needs>); <phase> <m>, …; <outcome>[: <cause>]"`.
`<outcome>` is one of `passed`, `failed` (a check failed), `refused` (a preflight or
settle gate stopped it; time the attempt up to the refusal), `hung` (killed after it
stopped making progress), or `aborted` (stopped for any other reason). The agent that
resumes the task writes it. For a run the person started from a TTY, or one launched
detached, take the times from the run's own output. Example:
`run: 69 min (est 40, idle); preflight 1, build 4, smoke 64; hung: trace export`.
`<needs>` is `headless` when the park required `tty`, otherwise `idle`; any other
condition belongs in the next step, not in this note. Tools that compare estimates with
actuals parse this form, so keep it exact.

## Parked work in views

`prime` lists parked work first with where it was left; a park this host kept after
the record closed elsewhere is a warning naming the command that clears it (`tasks done
<id>`, or `tasks drop <id> "<why>"`), not a row. `ready` omits work waiting on
the user; `list --parked` is the picker's feed. `list --parked --waiting-on user
--all-projects` is the person's queue: everything parked on them, with each next step.
