---
name: curate
description: Use when asked to curate the task corpus, organize unparented tasks in one project, or run or resume a whole-project curation sweep.
---

# curate

For a requested read-only intent drift review, follow the
[goal-first procedure](../../docs/intent.md#run-a-read-only-drift-sweep).
Include uncited candidates and reassessments. Verify the speaker and surviving
clauses before judging fit. This separate review does not run automatically.

Choose the procedure from the invocation. Each mode uses the root and commit rules below.

- `/curate --organize [--project <prefix>] [--tag <tag>]` follows [organize.md](organize.md).
- `/curate [n] [--project <prefix> | --group <name> | --all-projects]` follows
  [maintenance.md](maintenance.md). The default sample is three tasks from the current project.
- `/curate --all [--project <prefix>]` and `/curate --resume <sweep-task>` follow
  [sweep.md](sweep.md) with the verdicts in [maintenance.md](maintenance.md).

Decayed tasks (dropped and tagged `decayed`) are outside every mode, a sweep included:
they are closed, so no sample or sweep reads them, and a pass neither revives nor
confirms one. `bin/sweep-signals` reads a decayed prerequisite or citation as not
closed, so a decay run raises no drift signal. No pass runs `tasks decay --apply`.

## 2. One root per task

`sample --project`, `--group`, and `--all-projects` read registered roots, but `show`,
`edit`, and `note` prefer the current checkout when the id's prefix matches it. From a
worktree you could sample one copy of a task and rewrite another. So, before touching a
sampled task, fix its root and run **every** later command for it as `tasks -C <root> ...`:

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
