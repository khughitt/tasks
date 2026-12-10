# tasks: task worktrees

Part of the [tasks skill](SKILL.md). Read this file when you create, hydrate or resume a task worktree, or run its code for a live test.

## Task worktree

Both code paths use an isolated task worktree: commit the task record before creating
one with `git worktree add` (automatic under `[git] commit`: `add` and `start` commit it)
under `.worktrees/`, or reuse it on resume. Immediately after creation, hydrate from
the first declared source: `just setup` when the justfile defines it; else the setup
command the root guide names, or one its README or CONTRIBUTING names that writes only
inside the worktree; else the frozen install of a lockfile that names its package
manager and installs inside the worktree (`package-lock.json`: `npm ci`; `uv.lock`:
`uv sync --frozen`). A command the root guide, README or CONTRIBUTING names may have
its default build or install destinations pointed inside the worktree by its own
documented settings or flags (`cargo install --locked --path .` with `--root` and
`CARGO_TARGET_DIR` under the worktree), and must have them when it would otherwise
replace a tool on the host's `PATH`; a shared download cache is not an environment and
may stay where it is. That confinement is not guessing an installer and needs no
approval, as long as the confined run neither swaps the package manager nor writes a
shared environment. A README or CONTRIBUTING command that no documented setting
confines, or any named command that would still replace a tool on the host's `PATH`,
is reported as a missing setup route before the first commit. A bare manifest
(`pyproject.toml`, `package.json` or `requirements.txt` without a lockfile), or a
lockfile whose install can leave the worktree (Poetry's default cache environment),
declares no usable installer: never guess one, and report the missing setup route
before the first commit; the report informs, asks no approval, and the work continues.
Hydrate before that commit. A checkout that declares no dependencies needs no setup,
and a worktree checked out only to be read (a historical snapshot under review, in
which nothing is committed, tested or run) needs none until something is to run or be
committed in it, when hydration comes first.
After creating a worktree for a task you have started, run
`tasks start <id>` there before any other `tasks` command for it: the claim moves there,
and a later write from the main checkout refuses instead of forking the record.
Planned work creates the worktree before drafting the spec.
Run the worktree's code for a live test by explicit path or an environment override,
never by repointing a shared launcher or symlink on the host; a pointer that must be
repointed is noted when it happens (what, from, to, how to restore) and restored before
`park` or `done`, and a worktree is not removed while a host pointer resolves into it.
Read-only investigation and task-record maintenance alone need no new worktree. Explicit
user instructions to work in place win. This field does not override higher-priority
instructions; other projects must adopt the policy in their agent instructions before
relying on direct to waive mandatory brainstorming. The CLI never launches skills or
creates worktrees, and does not gate selection or `start` on process.
