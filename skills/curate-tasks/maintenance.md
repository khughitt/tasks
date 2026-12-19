# Sampled maintenance

One pass improves the tasks it draws. It creates no tasks and changes no priority. It
refines wording, links and metadata in place, closes a stale or duplicate task itself
under the guards in
[Closing stale and duplicate tasks](closure.md), and proposes
new tasks, priority changes, open questions, missing children and guarded closures to
the human at the end. A sampled pass also corrects errors it comes across on other
tasks, as [Incidental fixes](#incidental-fixes) says.

## 1. Sample

Keep a fresh unsigned 64-bit seed with the run inputs. Split this single JSON draw by project before saving any rows.

    tasks sample --json --seed <seed> --limit <n> [--project <prefix> | --group <name> | --all-projects]

Read `.sample[prefix].eligible` and `.sample[prefix].drawn` as
eligible and selected. Check drawn counts against the returned task IDs.
Never infer counts from warnings or rerun selection to fill a gap. Report
missing counts or inaccessible projects as unavailable.

The pool contains `idea`, `todo`, and `blocked` tasks that have no active deferral,
held claim, or pending decision or proposal. It excludes tasks updated in the last
seven days unless they carry the shared `needs-curation` tag. Eligible flagged tasks
fill the sample first, up to its limit. The ordinary draw fills any remaining slots.
Read the warnings for pool size, claim holders, and `<id> pending: <proposal>` lines.
Relay pending lines in the summary and leave those tasks alone.

## 3. Per task

1. **Read.** `tasks -C <root> show <id>`; keep `task.updated`. Read the spec, plan, and
   parent it links to. `tasks -C <root> tree <id>` when it has children.
2. **Evidence.** Grep the code and docs the task names. Does the described thing already
   exist in the tree? If so, find the commit (`git log -S` or `git log --grep`). Search
   for a probable duplicate with a distinctive phrase from the task:
   `tasks -C <root> search "<phrase>"` matches open titles and bodies.
   For a goal, check that its children cover it.
3. **Verdict**, exactly one:
   - `keep`: clear, current, correctly linked; nothing to change.
   - `refined`: prose or links improved; meaning unchanged.
   - `stale`: *Delivered* (the described thing is in the tree; evidence: the commit) or
     *Premise gone* (what the task assumed is no longer true, such as a removed command or
     a replaced design; evidence: the commit, closed task or document that removed the
     premise). Closed, not proposed, unless a guard in
     [Closing stale and duplicate tasks](closure.md) holds. A
     task delivered only in part is not stale: rewrite it to the remainder, with the
     delivered part and its commit stated, as a `refined` edit. An ask that another task or a design explicitly declined, or placed out of
     scope, is neither delivered nor covered: on that ground the task is not `stale` and
     not a `duplicate`.
   - `duplicate`: another open task in the same project covers every ask of this one.
     Closed after the fold-in, unless a guard in that section holds. Two tasks that
     only overlap are not duplicates: say so in both bodies and keep both (the other
     body only when the pass may write that task; otherwise name the overlap in the
     summary). A design task and the task that implements it are not duplicates.
   - `decision`: not actionable without a choice the human owns. Write the questions into
     the record (step 5); the summary asks.
   - `decompose`: a goal is missing children it needs. Proposal: the children, one line
     each.
4. **Revalidate**, immediately before the first write: `tasks -C <root> show <id>` again.
   Skip the task, writing nothing, and report the reason if any of these hold:
   - `task.status` is not `idea`, `todo`, or `blocked` (became active);
   - `claim` is present with `live: true` (claimed; a stale claim does not count);
   - `task.updated` differs from the stamp taken in step 1 (changed).
   This is a check, not a lock. A session that starts the task in the seconds between
   the recheck and your write gets an edit or a closure on a task it holds. Accepted.
   A duplicate closure revalidates more than the sampled task: immediately before its
   first write it re-reads the closing task, the survivor and each open dependent, and
   if any fails, nothing is written and the closure is skipped with the reason (see
   [Closing stale and duplicate tasks](closure.md)).
5. **Edit**, only through the CLI, only these:
   - `--title`, `--body`: rewrite for clarity and brevity. Keep every fact. A shortened
     title keeps the old sentence: `--title "<concise>" --long-title "<old title>"`
     (2-5 words, at most 48 cells); add or tighten a one-line `--tldr`. State the
     assumptions the text implies. Collect questions you cannot answer under one
     `## Open questions` heading at the end of the body; reuse an existing one. Notes
     are stored apart from the body and survive the rewrite.
   - `--spec`, `--plan <topic> --step "<heading>"`, `--parent`: fix when the linked
     thing exists and the link is missing or wrong. The document may live under
     `records` (see [document resolution](../../docs/documents.md#working-documents-and-resolution));
     keep paths such as `docs/specs/<name>.md` and `docs/plans/<name>.md`
     relative to that directory. A missing dependency is added with
     `--depends`; a wrong one is replaced with `tasks dep <id> --on <right> --rm <wrong>`.
   - `--ref` with `--body`: promote an existing prose path to a reference entry and
     rewrite the prose to cite its handle as `[ref:<handle>]`, preserving why the
     document matters. This is a bounded `refined` edit; use the entry syntax and
     relations in the tasks skill, reusing an existing handle when present.
   - `--size`: set or correct.
   - `--complexity`: set or correct against the rubric in the tasks skill (low: approach
     established, context identified, clear check; mid: bounded choices remain, scope
     clear; high: discovery, interacting behaviour, or an open architectural call).
   - `--process`: fill a missing choice with evidence. Use direct when the task or
     reviewed plan settles outcome, approach, and verification; planned when written
     design and plan reviews are needed. Never infer it from size, complexity,
     parentage, or document presence; a link is not evidence of approval. Record the
     reason in the `curate: refined` process note (step 6). This does not change
     status or expand the sample, and an unassessed todo does not require a backfill
     sweep.
   - `--tag`: add a tag the project already uses (`tasks -C <root> tags`) when it
     clearly applies. Never invent one.
   Never: status, priority, `--parallel`, `--source`, `add`, or `tasks/*.md` by hand.
   `drop` only as [Closing stale and duplicate tasks](closure.md)
   says, and `--origin` only on a duplicate's survivor, as that section says.
6. **Note.** Only what a later reader of the task needs. `<pass>` is the sweep task's id
   in a sweep and the words `sampled pass` otherwise. Run each form as
   `tasks -C <root> ...` ([§2](SKILL.md#2-one-root-per-task)).
   - An unflagged `keep` writes nothing. For a flagged `keep`, clear the tag in step 7.
   - `refined` makes its edit and writes no note. The exception is a filled `--process`,
     whose reason the tasks skill requires on the record:

         tasks note <id> "curate: refined; <pass>; process <direct|planned>: <reason>"

   - A closed `stale` or `duplicate` task's evidence is its drop message; a survivor gets
     one absorb note (see [Closing stale and duplicate tasks](closure.md)).
   - For a guarded closure, use the proposal form and placement in the
     [closure procedure](closure.md). For `decision` or `decompose`, open a suggestion
     and reuse the same `--id <uuid>` on retry:

         tasks -C <root> decision open <id> --kind suggestion --origin curate --text "<verdict>; <pass>; <what changed>; <proposal>"

   No ordinary note or drop message contains a dedicated `proposal:` segment.
7. **Clear a sampled flag.** After recording the verdict and completing its required
   writes, run `tasks -C <root> edit <id> --rm-tag needs-curation` on the sampled
   record. For `keep`, this is the only write. Run it immediately after step 4
   revalidation. For other verdicts, check the record still reflects the pass's own
   writes before removing the tag. Leave the reason note in place. If the review
   was skipped, a guarded closure was proposed only in the summary, or a required
   write failed, leave the tag and report why. Confirm the tag was removed in the
   resulting record before reporting it cleared.

## Incidental fixes

Evidence read for a drawn task often shows that another task is wrong: it still waits on
work that has closed, cites a path that moved, or omits an overlap the drawn task names.
In a sampled pass, fix that task along the way, without asking. Sweeps and organize
passes keep the write scope their own files set.

- **Fix only what the evidence shows.** Read the whole record, then correct that error
  with the `--title`, `--tldr`, `--body`, link and dependency edits of §3 step 5. Keep
  every other fact. Do not look for more to fix, give the task a verdict, or set its
  size, complexity or process.
- **Only tasks the pass may write.** The task is in a project the pass covers. Fix its
  root first ([§2](SKILL.md#2-one-root-per-task)) and keep its `task.updated`.
  Immediately before the write, `show` it again: apply the §3 step 4 recheck, and
  require its `curate` action to be available or held only by `sample_recent`. Any other
  reason (a claim, deferral, open decision or pending proposal) skips it, and so does a
  park or a wait on the user (`awaiting_user`), which that action does not report. Name a
  skipped task, or one in another project, in the summary with the error and the reason.
- **Flag what needs its own review.** A probable closure, a rewrite, an open choice or
  missing children take more evidence than a passing read. Under the same checks,
  record the reason and flag the task, so the next sample draws it first:

      tasks -C <root> note <id> "Check whether <what the evidence suggests>; found in a sampled pass on <drawn-id>."
      tasks -C <root> edit <id> --tag needs-curation

  Add the tag after the note succeeds. When the task already has the tag and a note
  gives that reason, write nothing.

An edit takes the task out of the ordinary draw for the age window. Flag it as well when
it still needs a full review.

## Pending proposals

`sample` never draws a task with an open named decision (format 2) or a format-1 task
whose most recent note is a `curate:` or `scope:` note carrying a dedicated `proposal:`
segment; it reports the task as `pending` with the proposal text instead. `tasks list
--pending` lists the full queue of named decisions and legacy waits. Relay those lines
in the summary and move on. Named decisions survive incidental notes and attachments and
are answered with `tasks decision answer <id> <uuid> --accept|--decline ...` (with
`--seen-scope <token>` for drop acceptance) or withdrawn with `tasks decision withdraw`.
On legacy format-1 records, any later note clears a latest-note proposal (`--no-reviewed`
on an idea so scope looks again). A `refined` edit moves the task out of the pool for
the age window, as any write does once the flag is cleared. An unflagged `keep`
leaves the record unchanged and the task remains eligible.

A curate note does not readmit an idea for scope: only `tasks note <id> --no-reviewed`
does, so write that form only when the note is new evidence that warrants another
scope pass.

## Bounds

- Zero new tasks per pass. Curation improves what exists; adding is a proposal.
- Prefer shorter. A rewrite that grows the body without adding a fact is wrong.
- Write outside the sample in two cases only: an [incidental fix](#incidental-fixes),
  and closing a sampled duplicate, which writes to the survivor and to open dependents as
  [Closing stale and duplicate tasks](closure.md) says. Never close an unsampled task: a
  duplicate found in passing, including one whose survivor is the sampled task, is
  flagged and named in the summary.

Commit the touched records under [§4](SKILL.md#4-commit-per-touched-project).

Finish with [Publication](SKILL.md#publication) for `sample`. Use `filters: []`.
Keep the seed, limit and seven-day age rule with the flagged exception
in `coverage.native`. They describe the draw. Obs treats a nonempty
filter as a further restriction on activity. Count revalidation skips as skipped, excluded
from judged. Preserve each reason. Report projects with no judgment only
in the summary. Retain the local draw and actual outcomes, including flag
removal and note-free keeps, in native coverage and verdicts.

## Summary to the human

One line per sampled task: id, verdict (or `skipped: <reason>`), one phrase of what
changed, including any flag cleared. Then
one `pending: <proposal>` line per pending warning `sample` printed; then each touched
project's commit or why none was made (listing any uncommitted paths left by
the project's profile or instructions). Then what the pass changed on other tasks, what
it closed and the decisions that are the human's, grouped, omitting empty groups:

- **incidental fixes**: id, what changed or why it was flagged or skipped, and the drawn
  task whose evidence showed it;
- **closed**: id, stale or duplicate, the evidence, the survivor of a duplicate, and
  the undo lines (see [Closing stale and duplicate tasks](closure.md));
- **proposed closures**: id, stale or duplicate, the evidence, and the guard that kept
  it open (or `not sampled`);
- **priority changes**: id, from, to, why;
- **children to add**: the goal, then one line per child;
- **questions**: id, then the open questions a `decision` verdict wrote into the record.

Include the run summary. A pass with nothing in those groups says so in one line.

## What a good task reads like

- The title names the outcome, not the activity, in 2-5 words; a one-line tldr says
  what it is about, and a longer original sentence lives in `long_title`.
- The body answers why, what done looks like, and where to look. It repeats nothing the
  linked spec already says.
- Assumptions are sentences, not implications. Unknowns are open questions, not hedges.
- A body is as short as those three answers allow.

## Kinds

Passes so far have met three task shapes. Each adds to the three answers above; a task
that fits none is held to those alone. A shape is not a verdict: stale and duplicate
are findings about a task of any shape.

- **Defect**: something behaves wrongly now. The body says what happens against what
  should, with a reproduction and the date it was last seen true, and where in the code
  it happens. Done names the behaviour change, including any command that succeeds
  today and will fail, and the test that pins it. A feedback report is a defect whose
  premise is unverified: reproduce it on the current tree first, then keep the original
  report verbatim at the end of the body. If a later commit already fixed the premise,
  any remaining gap (such as an error message that does not name the fix) is the task;
  otherwise it is stale.
- **Decision**: the work waits on a choice the human owns. The body names the options
  and what each costs or implies in the code. Alternatives already rejected keep their
  reasons. The questions the human must answer go under `## Open questions`. Once
  decided, the body is rewritten into the shape the outcome takes.
- **Open idea**: a thought not yet framed as options. The body says why it matters and
  who would use it first, what already exists to build on, and what is still unknown, as
  open questions.

Two checks apply to every shape. Facts that drift (counts, sizes, word totals, "still
true") carry the date they were measured; re-measure them and keep the old figure dated
beside the new one. A wait written in prose ("once X lands") belongs in a `depends`
edge too: add it when missing, and when the awaited work has closed, say so in the body
instead of leaving the wait standing.

A research task filed by a scope pass already has its shape: keep the five fields of
[the scope skill's §5](../scope/SKILL.md#5-make-follow-ups-answerable) intact. Goals and
plan steps are left out: no pass has drawn one yet, and plan headings already template a
step.

When recommending a new continuation follow-up for scope, name its explicit follows
target and actual filing source separately, using the tasks skill's relation table.
A citation alone remains related. This adds no maintenance write permission: do not
backfill/retype links, and leave filing or relation changes to the scoped owner.
