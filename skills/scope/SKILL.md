---
name: scope
description: Use when asked to scope captured ideas, review an idea backlog for next actions, re-scope an already scoped task, clear the `*` review queue, or run /scope.
---

# scope

Turn one bounded idea cluster into evidence-backed next actions and handoffs. Invoke deliberately:

    /scope [<id>... | --tag <tag>] [--project <prefix>]
    /scope --sweep [--limit <members>]

On Codex, use `$scope` in place of `/scope`. For `--sweep`, read [sweep.md](sweep.md)
before selecting work. It coordinates ordinary single-project passes across the review queue.

Do not ask the user to choose a cluster. Do not `tasks start` selected ideas: this is a
review pass, and each member must remain unclaimed until its verdict is written.
Explicit ids may also name scoped tasks to re-scope (see "Re-scope a scoped task").

## 1. Select and fix the root

Explicit ids are the exact batch. Otherwise discover candidates with:

    tasks list --needs-review [--tag <tag>] [--project <prefix>]

It returns the scope queue: JSON rows with `needs_review: true` and a `review_reason`
(what a person sees marked `*` in a `--pretty` table). Select the first tier
with eligible unclaimed rows, retaining the coherent-cluster and bounded-batch rules
within that tier:

1. Unreviewed ideas and woken ideas or shelves.
2. Stranded ideas.
3. Unassessed leaf todo/blocked rows without process, each a re-scope.
4. Stranded shelves, including legacy undated shelves and unresolved wake targets.

`woken` means new closure/date evidence for an idea, or ANY currently closed wake
 target or due checkpoint for a shelf. Shelf execution dependencies, future dates and
 resource/user execution gates do not suppress review evidence. `stranded` means an
 idea has no recorded wait/new evidence, or a shelf lacks a checkpoint/has an unresolved
 wake target. Due/closed shelf evidence takes precedence over repair; an unresolved
 target is never satisfied. Ordinary list ordering does not implement these tiers.
A goal whose pieces live in other projects holds them as `depends`; rate its leaf
closeout, usually `--process direct`.

Reviewed ideas and unassessed todo/blocked leaves stay out while they wait on an open
`drop` or `question` decision (or legacy format-1 `proposal:` note, open/unresolved dependency,
`awaiting_user`, or future deferral). Incidental notes and attachments never clear named
decisions or those waits. Todo/blocked rows leave after a re-scope sets process. Explicit ids bypass
review-queue exclusion only: they must remain unclaimed ideas, shelves, or todo/blocked
re-scope members at revalidation. Keep the three-document ceiling.

Fix one task-command root before member reads, and use `tasks -C <root> ...` for
every later task command:

- Unscoped: run `tasks where` to discover the project, even without a config in code.
  For `kind: "in-tree"`, use `.project.root`, including a project nested below the
  git top level. For `detached` or `linked` invoked in its code worktree, use that
  worktree's top level (from `git rev-parse --show-toplevel`); otherwise use
  `.project.root`. Keeping the code worktree as the command context preserves
  detached document fallback there.
- `--project <prefix>`: resolve a selected id with `tasks --pretty root <id>`, or parse
  `.root` from the default JSON object; then run `tasks -C <root> where`.

Keep `.project.records` and `.project.checkout` from `where` as separate locations.
Read this project's code and git history in the selected project's `checkout`. For an
unscoped pass in a detached or linked project's code worktree, use the chosen `<root>`
instead. Read working documents under `records`, using `tasks doc` for linked
references; detached projects also resolve retained documents in the code tree.
Write new handoffs under `records`. It is already `<records-root>/<prefix>` for a
detached project; do not append the prefix again. Task commands, this project's
records and code, and every document write stay in the fixed root; read-only evidence
from another registered project (its records via `tasks --project <prefix>` / `tasks
root`, its plans, ledgers, or the tool a feedback idea names) may be read from that
project's registered checkout, never from a worktree of either project. The only writes
there are the cross-project findings §5 lands ("Land findings owned by another project").

Foreign ids in an unscoped batch, or no local project for an unscoped pass, require a
corrected invocation before any write.

From the eligible rows, choose the largest coherent group sharing a parent, source, tag,
or subsystem; break ties by oldest creation. Take roughly 3–5. If no pair exists, take
the oldest three singletons. A smaller pool yields a smaller pass. An empty pool gets a
short result and no writes.

## 2. Gather evidence

Run `tasks -C <root> show <id>` for each provisional member. Save `task.updated`; also
read its body, links, notes, top-level `claim`, and relationships. Read each source,
parent and relevant `tree`, named code and specs, useful history (`git log -S` or
`--grep`), open duplicate candidates, and any existing brief or attached draft spec.
Keep this project's task reads in the fixed root, its code evidence in the chosen code
checkout, and document reads at their resolved paths; read-only evidence from another
registered project (its records via `tasks --project <prefix>` / `tasks root`, its
plans, ledgers, or the tool a feedback idea names) may be read from that project's
registered checkout, never from a worktree of either project. Keep a finding that
another project owns for §5's cross-project writes; never only summarize it.

For a mindful source, confirm the local CLI form, strip only the optional `mindful:`
wrapper, and pass the full typed reference to `mindful --json show`:
`mindful:thought:<uid>` becomes `thought:<uid>`; an already typed reference stays intact.
Keep the task's stored source unchanged. Try this canonical reference before calling
context unavailable. A failed lookup is not evidence that the source is missing or
inaccessible: record command/tool failures separately from unavailable source evidence.
Name genuinely unavailable context as an unknown; never invent the missing finding.

### Find the originating ask

Follow each member back to the ask that led to it, and record the outcome. Read its
origin by the reading rule first: when the `origin` field is set, it is the record's
origin and supersedes every occurrence label; when the field is absent, the origin is
unknown, though any occurrence label `user` or `mixed` means the record carries some of
the user's words.
Retrieval has two stages: the filing event always comes first, and an older request,
when the record names one, is found only from the filing event's evidence, never
searched for directly by the record's id or time.

**Stage 1: the filing event, in the filing session.**

1. From `show`, take the occurrence notes and pick the occurrence wanted, usually the
   creation (the first note whose text is `created` and whose `at` equals `created`);
   for feedback, each `feedback from` recurrence in turn.
2. Take that occurrence's filing session from its stamp (`harness_session`), and for a
   Codex worker also `root_session`. With no stamp, the outcome is unavailable.
3. Locate that transcript with the `session-logs` skill: live stores, archived stores
   (`archived_sessions`) and other harness homes on this host. A Claude Code subagent
   inherits its parent's `CLAUDE_CODE_SESSION_ID`, so when the parent transcript
   `<session>.jsonl` dispatches an `Agent` instead of running the call directly, search
   `<session>/subagents/agent-*.jsonl` alongside it (`hq-4d77cc`). Use `hq-c411df`'s
   reader once `obs-d98663` ships.
4. Bind the occurrence to its call. Deduplicate `api-request-blob` records (which repeat
   earlier `tool_use`/`tool_result` blocks without timestamps) by `tool_use` id first.
   Candidates are the `tasks add` or `tasks feedback` calls in that session whose
   arguments fit the occurrence (title or summary, flags) and whose time fits the note's
   `at`. A call refused by a hook before it ran (`PreToolUse` or hook error with no
   tracker output) never executed and is excluded, not treated as an unreadable result.
   A call whose invocation starts after the note's `at` second (or finishes before `at`)
   does not fit `at` and is excluded on time, except under the id-only sourced `add`
   rule below when stderr was not captured. A `show` or any other mention of the id is
   not a candidate. What a candidate's result shows decides how strongly it binds:
   - **Full result:** JSON output naming the id and an action; `feedback --pretty`'s
     `<action> <id>` is full except for `at`. A `reused` action excludes the candidate;
     a matching action (`created` for a creation, `recurred` for a recurrence) keeps it.
   - **Id-only result:** `add --pretty` prints only the id, and on reuse adds the stderr
     warning "<id> already carries this source and title; reused it, wrote nothing".
     Settle the action from the rest of the call. The reuse warning is in the captured
     result: excluded as a reuse. The call has no `--source`: a creation, since only a
     sourced add can reuse. A sourced call without that warning, where the transcript
     captured stderr: a creation (Claude Code's Bash capture merges stderr into
     `toolUseResult.stdout` and leaves `stderr` empty, so a normal Claude Code Bash
     result captures stderr inside `stdout` unless the command redirected stderr away or
     an excerpt stripped it). Otherwise it is unsettled: still a candidate, but either a
     creation or a reuse.
   - **Unreadable result:** a candidate on arguments and time alone.

   The outcome:
   - **matched:** exactly one candidate remains, and its result is full and either
     carries `at` equal to the note's `at` or is the only full-result candidate whose
     time and arguments fit this occurrence.
   - **inferred:** exactly one candidate remains, and it binds without a full result: an
     id-only result whose action the rest of the call settled, or an unreadable result
     whose time and command text match. This covers a created title that differs from
     the command text.
   - **ambiguous:** more than one candidate remains, or the only one left has an
     unsettled action. An id-only sourced add without captured stderr is ambiguous
     between creation and reuse even when it is the session's only candidate; beside
     another call in the session with the same source and title (even one that started
     after the note's `at`), both are listed so the unsettled creation-or-reuse pair is
     visible. Two recurrences in one session with equal summaries in the same second (in
     JSON too: `at` has whole-second precision), or concurrent subagents under one
     Claude session, are also ambiguous. List the candidates and any unsettled action;
     never pick one.
   - **unavailable:** no candidate remains although the transcript was read. Record what
     was searched.
5. Read the request, the action, the tool result and any later correction around the
   bound call, not only the nearest human turn. A human turn can contain pasted agent
   text, so quote the user's own words apart from pasted text, and say when they cannot
   be told apart.

**Stage 2: an older request, when the occurrence names `origin_session`.**

6. From the bound filing call, collect what points into the older session: transcripts
   read, the user's words quoted, the record's body and references. Then open the older
   session and find the request those point to: **matched** when the filing session's
   evidence names a specific location in it (such as a `session-logs` read that printed
   the turn), **inferred** when the request is found by content, **ambiguous** when
   several turns fit. The record's id and the filing time are not anchors here; the
   request predates both.
7. When the older session cannot be read, the older request is unavailable. The filing
   event's outcome stands on its own.

Record one outcome per stage, with its evidence, in the member's audit note (§3):
matched, inferred, or ambiguous with its candidates; unavailable (no stamp; the session
is not in this host's stores, which can mean another host or a pruned store; or the
transcript was read and no candidate remains); or lookup failed (a tool error, recorded
separately from unavailable evidence, as for a source above). Records do not name the
filing host, so a session filed on another host is a stated limitation, not a search.

When the evidence settles whose ask it is and the field does not already say so, plan a
correction: `--origin <user|agent|mixed>`, or `--no-origin` to withdraw a judgment so the
occurrence labels speak again. Evidence that the user did not ask means `agent`; evidence
of a user ask means `user` or `mixed`. Write nothing here: §6 applies it after
revalidation, and the stamped audit note's `origin:` segment cites the evidence. Notes
keep their labels as history.

Confirm the cluster from this evidence. Leave unrelated provisional members untouched.
Before authoring, search for both an existing brief and an attached draft spec so a
rerun updates the existing handoff.

Before creating research, search open research across related goals, including goals
owned by ideas excluded from this batch. Reuse an existing task when its question
overlaps; batch membership does not make the same unanswered question new work.

## 3. Choose one verdict per member

| Verdict | Use when | Required result |
|---|---|---|
| `scoped` | Approach and context are established and correctness has a check | Rewrite the body to say why, done, and where to look; set `todo`, priority, size, complexity, and process by the tasks skill rubrics; decompose into children under that idea if needed |
| `briefed` | Decisions remain that a brief can frame | Keep `idea`; cover it in the handoff and add research or design follow-ups only when needed; make it depend on each follow-up that wakes it (§5). A brief that leaves nothing to wait on is not `briefed`: use `question` or `shelved` |
| `question` | Only the user can resolve it and a brief adds no value | Keep status; collect the questions under one `## Open questions` body heading if helpful and open a named `question` decision with `--scope-verdict` (use `--replace-awaiting-user` only when confirming conversion of a legacy format-1 `awaiting_user: true` idea) |
| `shelved` | Worth keeping, but not worth reviewing now | Run `tasks -C <root> shelve <id> "<wake condition>" --defer 30d [--wake-on <id>]...` |
| `drop` | It landed, its premise is gone, or another task covers it | Keep status; open a named `drop` decision with `--scope-verdict` citing the supporting commit or id |

`scoped` is exceptional. Unknowns do not establish priority, make investigation
automatically low complexity, or justify implementation tasks that disguise unresolved
decisions. Preserve the full source material when shortening bodies.

For a shelf, gather the latest human condition, subsequent notes and each target's
current outcome while it remains shelved. `wake_on` is ANY-of review evidence, distinct
from execution `depends`; never copy all execution dependencies into wake targets.
If it should return to ordinary idea review, revalidate, then `tasks -C <root> unshelve
<id>` before the scoped/briefed/question/drop-proposal procedure. This clears date and
targets and preserves the dependencies and full history; it grants no execution permission.
A pending user decision becomes an idea with a named `question` decision (opened with `--scope-verdict`). If the condition remains unmet or unknown, keep the full human condition and
renew with an explicit future date and only remaining unresolved completion targets.
Omitted targets are removed (targets dropped from `wake_on` stay linked as `related`);
remove already-considered closed targets to acknowledge that evidence. For a manual/external
trigger. `--no-defer` cannot erase a checkpoint. On a condition met, complete the
unshelve-to-review handoff in this session or record and renew a concrete remaining
condition; an acknowledgement note alone is insufficient. Reads do not unshelve.
Reopened/recurring targets become open again; a close/reopen between scans may be
missed until the checkpoint. There is no event-history guarantee.

Choose `--process direct` when the task or reviewed plan settles the outcome,
approach, and verification; choose `--process planned` when written design and plan
reviews are needed. Set it explicitly alongside size and complexity, including on
children. Do not derive it from those fields, parentage, or document presence.
Missing process remains unassessed, and assigning it never makes an idea executable.

When a member's work uses a shared resource the project declares in `[needs]` (an idle
host, the owner's judgement), record it with `--need <name>` on the task you scope or
create. Never invent a name: an undeclared one is refused. Propose the vocabulary entry in
the handoff brief instead.

Every successfully processed member receives exactly one audit note. For `drop` and
`question`, open a named decision and record the stamped scope verdict in one atomic
write (generate one random lowercase UUIDv4 and reuse it on retry):

    tasks -C <root> decision open <id> --id <uuid> --kind drop|question --origin scope --text "<request text>" --scope-verdict "scope: drop|question; <what changed>[; origin: <stage outcomes>]"

Pass `--replace-awaiting-user` with `--kind question` only when confirming conversion of
a legacy format-1 `awaiting_user: true` idea into a named question. This marks an `idea`
reviewed and leaves a `todo` or `blocked` leaf's status and process intact; incidental
notes or attachments never clear the named decision. For `briefed`, set the review flag
in the same write:

    tasks -C <root> note <id> --reviewed --stamp "scope: briefed; <what changed>[; origin: <stage outcomes>][; brief: <path>]"

Write every scope and brief note with `--stamp`, so a later agent can find the session
behind a requirement edit. For a woken or stranded idea, gather the closed follow-ups'
outcomes as evidence (§2) before choosing; the new audit note re-stamps the review, so
edges closed earlier stop counting as new. Whoever answers a named drop runs
`tasks decision answer <id> <uuid> --accept "<text>" --seen-scope <token>` (dropping the
task atomically) or `--decline "<text>"` (re-evaluating remaining holds); whoever answers
a named question runs `tasks decision answer <id> <uuid> --reply "<answer>"`; whoever
answers a legacy format-1 wait records it with `tasks note <id> --no-reviewed "<answer>"`,
which readmits the idea with the answer.

`scoped` and `shelved` change the status first, which clears the flag; their audit note
is a `tasks note --stamp` without `--reviewed` (refused on a non-idea).

Never write a legacy `proposal:` note or `--awaiting-user` flag for a new drop or
question: use `tasks decision open --kind drop|question` instead. A shelf also retains
the separate note written by `shelve`. Never execute `tasks drop` or add `--parallel`.

### Re-scope a scoped task

Every `todo` or `blocked` member, explicit or drawn from the queue, is a re-scope: re-check the premises its body rests
on against the current code, tools and linked work, then narrow it to what is still open.
A `doing` task belongs to its session and is skipped. Gather evidence as in §2, enough to
test the premises, not to do the task. Choose one verdict:

| Verdict | Use when | Required result |
|---|---|---|
| `rescoped` | Premises hold, or the evidence establishes the replacement for a failed one, and work remains | Rewrite the body in its existing shape (why/done/where, or §5's five fields for research, `Ideas it wakes` intact): keep every fact, mark what is now established so the next session does not re-derive it, and narrow what remains; re-rate size, complexity and process; status unchanged; decompose as for `scoped` |
| `confirmed` | Premises hold and nothing narrows | No body edit; set `--process` if it is missing |
| `briefed` or `question` | A premise failed and a decision remains | `tasks -C <root> edit <id> --status idea` first, then the idea rules above apply (`briefed` uses `--reviewed`; `question` opens a named `question` decision with `--scope-verdict`) |
| `shelved` | As for an idea | As for an idea; `unshelve` returns it as an idea, so the wake condition says it was scoped |
| `drop` | As for an idea | Status and process unchanged; open a named drop decision with `tasks -C <root> decision open <id> --id <uuid> --kind drop --origin scope --text "<proposal>" --scope-verdict "scope: drop; <what changed>[; origin: <stage outcomes>]"` |

When the evidence answers the whole task (common for research), the verdict is still
`rescoped`: record the finding in the body and narrow the remaining work to recording the
result and running its `Ideas it wakes` notes, so the task closes through `done`.

The audit note for `rescoped`, `confirmed` and `shelved` is
`tasks -C <root> note <id> --stamp "scope: <verdict>; <what changed>[; origin: <stage outcomes>]"`
without `--reviewed` (refused on a non-idea), naming the evidence (versions, commits) the
premises were checked against. `drop` writes its stamped verdict through `--scope-verdict`
on `decision open` above. A re-scoped task's priority changes only with the user's say.

## 4. Write the handoff

For unresolved cluster decisions, write or update one roughly one-page brief.
Apply [working document placement](../tasks/references.md#choosing-a-working-document)
within the fixed root (§1). Keep an existing brief's path, date, owner, kind and
handle. Keep specific project destinations. Otherwise use the authorized
`docs/notes/YYYY-MM-DD-<topic>-brief.md` route unless the project adopted v1.
Never put the brief in unauthorized records.

For a new v1 brief use the first member that passes §6 revalidation as the
owner before naming the file. This works even when a new goal needs the path
as its source. Do not start the idea. Choose an unused slug and handle and
declare the output on the owner **before** writing, using the actual ID and
local creation day.

    tasks -C <root> edit <owner-id> --ref 'brief (output, kind=brief): docs/process/YYYY-MM-DD-brief-<owner-id>-<topic>.md'

Put `Owner <owner-id>` in the first paragraph below the single H1 for v1.
On a rerun verify the owner and reuse the output. If its owner cannot be
revalidated for writing, leave the brief untouched and report the blocker.
Both routes use the same six sections.

1. **Problem** — the ideas' shared outcome in the reader's terms.
2. **Current behaviour and evidence** — observed behavior, paths, and commits.
3. **Constraints** — existing specs, invariants, and open work.
4. **Alternatives** — two or three supported options and the current lean.
5. **Unanswered questions** — each question and who or what can answer it.
6. **Proposed decomposition** — follow-up task ids and the ideas waiting on each.

Use `<records>/docs/specs/` with `Status: draft` only when the handoff already presents one
reviewable design; attach that document through `--spec`. Write at most three briefs or
draft specs in one pass. A brief is not attached as a spec. Link the existing
file as an input on every task scoped with it, including follow-ups that use it.
On a task that owns the output, keep that output instead and mark it required
for mandatory reading.

    tasks -C <root> edit <id> --ref 'brief (input, required, kind=brief): <brief-path> — context and questions for this work'

Use the actual handle and records-relative `<brief-path>`, even when the
file is outside the code checkout. `add` and `edit` require a local `input` or `context`
reference target to exist when the task write runs, and a records repository's
staged check (`tasks check --staged`) requires any linked records document to be in
the git index, so commit a new brief before input links or together with the linking
records. The prospective output may precede its file. Apply the
[committer's check](../tasks/commits.md#working-document-check) before each v1
document commit, including any initial draft and the final real-ID revision.
Stamp the command and result separately from the single scope audit note.
Use a two-stage write order:
first write or update the brief on disk with named follow-up roles and clearly marked
pending ids (such as `<pending>`, never fabricated task ids) — and under `[git] commit = true`,
either commit that initial brief first so subsequent `--ref` writes auto-commit
cleanly (committing the final real-id revision afterwards), or leave it uncommitted
until step 5 and expect `commit_deferred:` on the linking writes; next file or reuse the
follow-up tasks with `--ref` pointing at that existing brief; then replace the pending
ids in **Proposed decomposition** with the returned real follow-up ids before committing
the brief (together with any deferred linking records via `tasks -C <root> commit <id>... <doc-path>... -m "..."`) in the repository holding `records`.
Reuse the existing handle on reruns; mark `required` only when the brief must be read
first. In a body the pass rewrites, cite the actual handle (for example
`[ref:brief]`) and say why it matters.

Reuse a parent shared by all members. Otherwise create one priority-2 `todo` goal whose
source is the brief path, and parent only previously unparented members beneath it.
Members already owned by different goals retain those parents and are associated through
the handoff and audit note. Preserve every existing source; do not rewrite shared goals
incidentally. Research and design follow-ups are children of the cluster goal.

Decide lanes yourself; the user overrides from the summary. A lane makes its subtree one
stream: `tasks lanes` offers one pick from it at a time. It is not a lock: a live claim
holds back only the claimed task and any step needing an exclusive resource it holds, and
other steps stay eligible in `ready` and `next`. Before creating a cluster goal, and for
each existing goal the pass touches (reused, or the parent of a re-scoped member; no scan
of the rest of the backlog), read `tasks -C <root> lanes` and apply these in order:

1. **An existing lane owns the work.** When a lane already covers the same subsystem,
   files or state, parent the new cluster goal, or a touched top-level goal, under that
   lane with `--parent <lane-id>`. It stays an ordinary goal: lanes cannot nest.
2. **The lane test.** A top-level goal (`lane: false`, outside every lane) is a lane only
   when it has at least two open or blocked steps that share code or state closely
   enough that they should be worked one at a time. It is not a lane when it has at most
   one open or blocked step left, is a finite closeout or audit batch, or is an umbrella
   whose children can run concurrently. A single-item cluster never gets `--lane`.
3. **Act when the test clearly holds.** Create a new cluster goal with `--lane` and lead
   its body with the guidance paragraph: why the effort exists and its first milestone.
   For a touched top-level goal, set `--lane`; when its body does not already lead with
   such a paragraph, prepend one in the same `edit --body -`, keeping the existing body
   below it. Revalidate a touched goal as §6 does a member before writing it, and skip it
   when it changed or holds a live claim. Never change its priority.
4. **Report only what stays ambiguous** as a lane candidate in the summary (§7), without
   writing it: a goal where the test's serialization question cannot be settled from
   the record and code.

Never set, report or propose a lane for a goal already marked `lane: true` or for a
sub-effort inside an existing lane: a cluster inside a lane gets an ordinary child goal.
Each goal a step changes or reports carries its counts in §7: open todo steps
(`tasks -C <root> list --under <goal> --status todo`) and open descendants (the goal
row's `open_descendant_count`), so the reader sees the stream's size, not the size of
this pass's batch.

Reuse an existing goal, handoff, and open research task when its question still stands.
If a new goal would have neither member nor follow-up children, do not create it merely
to hold a document; keep the association in member notes.

## 5. Make follow-ups answerable

For new work continuing earlier work, explicitly set `--follows <earlier-id>`;
source remains the actual filing origin. Use the tasks skill's relation table:
ordinary decomposition uses parent, and dependencies record waits. Do not retype
historical links or infer continuation merely from a citation or shared subject.

A research task title names the outcome in 2-5 words, with a one-line `--tldr`
(the tasks skill's title guidance). Its body has all five fields:

```markdown
Question: Does the existing rename API require loading the profile first?
Where to start: the rename_profile implementation and its panel caller, linked from the brief.
Bound: Trace that call and reproduce one rename of an unloaded profile; no new UI implementation.
Expected result: Record the observed behavior and a recommendation on this task and in the brief.
Ideas it wakes: On completion, run `tasks note <id> --no-reviewed "<finding>"` on each named waiting idea, before this result's branch merges.
```

Replace the example with real paths and waiting ids. Set priority, size, complexity,
and process from the tasks skill rubrics; investigation can be mid or high. File a
high-complexity `Design <topic> from the brief` task only when unresolved questions require design, and make it
depend on prerequisite research. One measurement question does not also need a design
task.

In the same pass that files or reuses a follow-up, record each wait as an edge: run
`tasks -C <root> dep <idea> --on <follow-up>` for every idea its `Ideas it wakes` names.
Complete the real-id brief decomposition, `Ideas it wakes` instructions, `--ref` links,
and `dep` edges before writing the members' final scope audit notes.
The edge puts the wait in the record (`show`'s `depends_on`) and keeps the block when
the idea is later promoted to `todo`. When the follow-up closes, the edge readmits the idea by itself; the wake note still carries the finding to it.

A wait on an event or an approval is recorded the same way, as a dependency on a gate
record (the tasks skill's **Record gates as prerequisites**), never as a defer date
chosen to follow the event. A reassessment task is made a prerequisite of each record
it gates. When the evidence shows a ruling or event change has moved a gate, update
the records it holds that are members of this pass, under §6. For other local records
it holds, file the task that will update them. For foreign records, land the finding
through **Land findings owned by another project** below. Never shift their dates
mechanically.

### Land findings owned by another project

A defect, gap or follow-up that another registered project owns is landed there in the
same pass. Do not leave it in the summary or in a local body for a later executor to
file. These are the only writes a pass makes outside its fixed root, one per finding:

1. **Note an existing record.** When an open record in the owner project already covers
   the finding (the foreign task a member depends on, or a hit from
   `tasks search "<phrase>" --project <owner>`), append one note:
   `tasks -C <root> note <foreign-id> --stamp "<finding>; found by a scope pass on <member-id>"`.
   Immediately before it, run `tasks -C <root> show <foreign-id>`. Skip the note when the
   record is closed, its claim is live or unverifiable, or its notes already carry this
   finding from an earlier run. The CLI accepts a note on a record another session holds,
   so this check is the only guard. A note skipped for a claim or closure falls back to 2,
   citing the foreign id in the new record's body.
2. **File a new record.** Otherwise, file it in the owner project. Use
   `tasks feedback --project <owner> "<one line>" --category <category>` when the finding is
   about that project's tooling. Otherwise use `tasks -C <root> add "<title>" --project <owner>
   --status idea --source <member-id> --origin agent -b "<finding, evidence, and the member
   that found it>"`, with `--origin user` or `mixed` when the user asked for it. The source
   links the record back, and a rerun with the same source and title reuses it instead of
   filing a duplicate. When a local member waits on the new record, add the edge locally:
   `tasks -C <root> dep <member> --on <new-id>`.
3. **Nothing else.** Never edit another project's records: no field, status, dependency,
   parent, reference or review-flag changes, and no drop, shelve, start or park.

These writes reach the owner's registered checkout through `--project` and id routing;
never pass `-C` a worktree of either project. A refused write (`retired_project`,
`stale_copy`, `task_not_found`) is reported with its error kind and is not retried.
Follow a `moved` refusal's new id once.

When a local member waits on the delivery (an edge from 2, or an existing dependency on
the record noted in 1), the note or new body also carries the wake-and-close step for
the delivery owner: `On delivery, run tasks note <member-id> --no-reviewed "<what
landed>"` for an idea, or a plain note for a todo. The member's owner then closes or
narrows it against what landed. The edge readmits the member when the record closes,
but only this step tells the delivery owner that someone waits and what to send. It
belongs inside that single note or body: it is not a further write.

## 6. Revalidate, write, and record

Immediately before each member's first write, run `tasks -C <root> show <id>` again.
Compare top-level `claim.live`, `task.status`, and `task.updated` with the first show.
Skip the member without any write or audit note if it changed, has a live claim, or is
no longer in the status it had at the first show (idea, shelved, or a todo/blocked
re-scope). For queue-selected shelves, also recheck `needs_review`; a target may have
reopened since selection. Treat unverifiable claims as live and skip them. Documents may name skipped members only as related context; do
not say they were processed. If every member is skipped, create no goal or document.

Revalidation comes once, before all of a member's writes, so its own writes cannot trip
the comparison. Once at least one member is confirmed unskipped, execute writes in this
order:
1. Follow §4 for placement and any owner output first. Write or reuse the brief
   (within the three-document ceiling) with named follow-up
   roles and pending ids for any new follow-ups, and create or reuse the cluster goal.
2. File or reuse follow-ups with valid `--ref` links to the existing brief, replace
   pending ids in the brief's decomposition with the returned real ids, and record
   `Ideas it wakes` instructions and `dep <idea> --on <follow-up>` edges.
3. Land each cross-project finding (§5): note an existing foreign record after its own
   `show` check, or file a new one, then add any local `dep` edge on the new id.
4. Apply each unskipped member's verdict edits (including any missing brief input
   under §4 without replacing an owner's output, and any
   `--origin <value>` or `--no-origin` correction planned in §2, in the same `edit` as
   its other field changes when it has them), then write its `--stamp` audit note last,
   whose `origin:` segment names the stage outcomes and the evidence for the correction,
   and whose `cross-project:` segment names any foreign id noted or filed for it.
5. Apply the [working document check](../tasks/commits.md#working-document-check)
   to every affected commit including retries. Commit any new brief
   or draft spec before or together with the task records that link it (never commit a
   linking record ahead of an uncommitted document, which `tasks check --staged`
   refuses). Under `[git] commit = true`, the CLI commits each task write as it lands
   and defers (`commit_deferred:`) writes that link an uncommitted records document;
   resolve deferred linking records together with the new document using
   `tasks -C <root> commit <id>... <doc-path>... -m "docs(<prefix>): <summary>"` (or
   commit `<doc-path>...` first, then `tasks -C <root> commit <id>...`), and resolve
   any other `commit_deferred:` or `commit_failed:` warning with
   `tasks -C <root> commit <id>...` plus `tasks -C <root> commit <doc-path>... -m "docs(<prefix>): <summary>"`
   for any remaining updated document; otherwise commit
   only the records and documents the pass wrote with
   `tasks -C <root> commit <id>... <doc-path>... -m "chore(tasks): scope pass"` (or
   `tasks -C <root> commit <id>... -m "chore(tasks): scope pass"` when no documents were
   written), unless that project's profile or own instructions decide commits differently,
   in which case leave them uncommitted and list the uncommitted paths in the summary.
   A cross-project write commits in the owner's records when the owner sets `[git] commit
   = true`; read its commit warnings the same way, and otherwise list it as uncommitted
   in that project. Never commit by hand in the owner's repository. Never push.

Write task records only through the CLI and handoffs through explicit paths under
`records`. On a rerun or after a partial failure, reuse the existing brief, goal, and
follow-ups, preserve the exact successful operations when a later command fails, report
exactly which writes succeeded, and never leave fabricated task ids or report skipped or
failed writes as complete. The check
is not a lock; propagate a CLI race failure. There is no per-member approval checkpoint.

## 7. Summarize and rerun

Lead with the cluster outcome and what remains in the queue, linking any handoff
document once in the lead, then one line per selected member with a bold verdict or skip
reason (`- <id> — **<verdict>**: <short reason>`; a re-scoped member names what is now
established, and a shelved member names the short revisit trigger and checkpoint date),
and name the project's commit or why none was made (listing any uncommitted paths left by
the project's profile or instructions). Add one line per lane decision §4 acted on (a goal
created or marked `--lane`, or parented under an existing lane): the goal id, the action,
a short reason, and its counts (`<n> open todo, <m> open descendants`), so the user can
override it. Add one line per cross-project write (`- <foreign-id> — **noted** or
**filed** in <prefix>: <short finding>`), and one per cross-project finding left unlanded,
with its skip or refusal reason. Never close a finding by saying that a scope pass does
not write to other projects.
Then include only nonempty groups that need user action: drops (id and supporting
commit/id), questions (id and text), and lane candidates §4 left ambiguous (id, the
unsettled question, and the same counts; flagged without setting `--lane` or changing
priority). Full shelf conditions, wake targets, rule UUIDs,
and origin provenance stay in the task records.

When later research completes, its completion must add a finding note with `--no-reviewed` to every waiting
idea named by `Ideas it wakes`, before this result's branch merges, so default selection
can reconsider them. On an explicit rerun, update the existing handoff, goal, and research tasks; do not
replace sources or create duplicates merely because an existing goal was outside the
selected batch. If unchanged evidence warrants no artifact edit, report that plainly.
