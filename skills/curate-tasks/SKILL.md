---
name: curate-tasks
description: Use when asked to curate the task corpus, organize unparented tasks in one project or find the themes among them, or run or resume a whole-project curation sweep.
---

# curate-tasks

For a requested read-only intent drift review, follow the
[goal-first procedure](../../docs/intent.md#run-a-read-only-drift-sweep).
Include uncited candidates and reassessments. Verify the speaker and surviving
clauses before judging fit. This separate review does not run automatically.
It is not a curation mode: assign no run ID and publish no run.

Choose the procedure from the invocation. Each mode uses the root and commit rules below.

- `/curate-tasks --organize [--project <prefix>] [--tag <tag>]` follows [organize.md](organize.md).
- `/curate-tasks [n] [--project <prefix> | --group <name> | --all-projects]` follows
  [maintenance.md](maintenance.md). The default sample is three tasks from the current project.
- `/curate-tasks --all [--project <prefix>]` and `/curate-tasks --resume <sweep-task>` follow
  [sweep.md](sweep.md) with the verdicts in [maintenance.md](maintenance.md).

## Run identity

Before selection assign one run ID (`python3 -c 'import uuid; print(uuid.uuid4().hex)'`).
On resume or publication retry recover the original instead. Keep the requested
scope, filters, procedure revision, reviewer and UTC snapshot time
(`date -u +%Y-%m-%dT%H:%M:%SZ`) with it. Capture original code and records
revisions where known, otherwise use null. Exclude source `curation:log` in
all modes, even during creation as a deferred idea. Only the recorder in
[Publication](#publication) may create and close this reusable log. That
separate step applies even where the procedure creates no work.

Decayed tasks (dropped and tagged `decayed`) are outside every mode, a sweep included:
they are closed, so no sample or sweep reads them, and a pass neither revives nor
confirms one. `bin/sweep-signals` reads a decayed prerequisite or citation as not
closed, so a decay run raises no drift signal. No pass runs `tasks decay --apply`.

## 2. One root per task

`sample --project`, `--group`, and `--all-projects` read registered roots, but `show`,
`edit`, and `note` prefer the current checkout when the id's prefix matches it. From a
worktree you could sample one copy of a task and rewrite another. So, before touching a
task, fix its root and run **every** later command for it as `tasks -C <root> ...`:

- `sample` ran unscoped: run `tasks where` to discover the project, even without a
  config in code. For `kind: "in-tree"`, use `.project.root`, including a project
  nested below the git top level. For `detached` or `linked` invoked in its code
  worktree, use that worktree's top level (from `git rev-parse --show-toplevel`);
  otherwise use `.project.root`. Keeping the code worktree as the command context
  preserves detached document fallback there.
- `sample` ran with `--project`, `--group`, or `--all-projects`: the root is the path
  that `tasks --pretty root <id>` prints. The default JSON form is an object; its `root`
  field is the same path. Never pass the JSON to `-C`. Run `tasks -C <root> where`.

Keep `.project.records` and `.project.checkout` from `where` separately. Grep code
and run `git log` in each sampled task's `checkout`. For an unscoped sample invoked
in a detached or linked project's code worktree, use the chosen `<root>` instead.
Working documents live under `records`; read their resolved paths from
`show`, or use `tasks -C <root> doc <id> spec|plan|<name>`. A detached project's
retained reference document may resolve in the code tree instead.

## Closing stale and duplicate tasks

Before any closure, follow [the closure procedure](closure.md).

## 4. Commit per touched project

For each project whose records the pass edited:

- Under `[git] commit = true`, the CLI commits each write as it lands; read every
  `commit_deferred:` or `commit_failed:` warning and resolve it before finishing with
  `tasks -C <root> commit <id>...` for the affected task IDs (avoid bare `tasks commit`
  when unrelated uncommitted tasks exist).
- Otherwise, commit only the task records the pass wrote in that project's records
  repository with `tasks -C <root> commit <id>... -m "chore(tasks): curate pass"`,
  unless that project's profile or own instructions decide commits differently, in which
  case leave them uncommitted and list the uncommitted paths in the summary.
- Never push.

## Publication

The controller resolves one registered ops root via `tasks resolve ops --json`,
checks `<ops>/bin/curation --version` for `curation 1` and follows the producer
contract and example in its `docs/curation-runs.md`, including first-use backup
and host checks. Publish only to authorized registered records matching §2.

1. Freeze one observed v1 result per examined project for target `tasks`, mode
   `sample`, `whole` or `organize`. Use the original run inputs and project
   revisions, and the owning task ID if any. Share ID, scope and filters
   across the invocation. Keep each project's rows and evidence private to it.
   No credit for selector membership, an undrawn project or an unjudged sample.
2. Count eligible tasks after exclusions, selected and actually judged tasks,
   plus excluded (null if unknown) and skipped counts. Explain exclusions,
   skips and unjudged selections in limits. Retain each local ID, native
   verdict, action and reason inline or by exact reference. Cite task revisions,
   notes, decisions or ledger and report in evidence. Preserve existing
   `curate:` evidence. Count actual changes and unchanged judgments separately
   from proposals, human decisions and filed work. A keep with edits counts as
   changed. A guarded closure proposed is still open. Count drawn tasks only: list
   incidental fixes and flags on other tasks in their own project's `coverage.native`,
   with their commits in evidence, or only in the summary when that project publishes
   no result.
3. Record `completed` and the actual finish in UTC whole seconds when the
   procedure finishes, even with coverage limits. A park publishes nothing.
   A terminal incomplete attempt is `partial` with null completion.
4. Keep exact per-project JSON in authorized private storage through confirmation.
   Run `<ops>/bin/curation record <result.json>` for each. Check returned
   results and §4 for the log, then verify the ID and activity with
   `<ops>/bin/curation last --project <prefix> --include-runs`. On failure
   follow the contract's recovery steps. Retry the identical inputs, even
   after partial success. Never redraw or repeat curation writes.
5. Include project, activity, run ID, scope, filters, completion, tasks
   judged / selected / eligible, limits, action counts, evidence, log and
   attachment in the summary. Separate unresolved decisions, projects without
   credit and publication errors.
