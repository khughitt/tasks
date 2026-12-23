---
name: tasks
description: Use when working in a project tracked by tasks, including detached or linked code checkouts with no task records in-tree.
---

# tasks

Manage the tracker’s Markdown records under `tasks/` only through the CLI.
Read JSON by default. Use `--pretty` for human tables. A clean `check` prints
nothing. `tasks doc <id> <name>` always writes exact UTF-8 body bytes to stdout
and warnings to stderr.

Task objects omit unset optional keys and empty collections. Treat missing task
arrays as empty. Preserve false, zero and empty strings. Response containers
such as `tasks` and `warnings` stay present. `next: null` means nothing eligible.
Summary and parked rows omit unset `step`. A warning-only `check` exits 0 even
for `doc_unreachable` (unavailable reference) or `doc_unchecked` (external
checks unfinished at the shared budget). These remain unverified.

## Read on trigger

Read each linked file completely before acting on its trigger. Installed skills are
symlinks: resolve this directory (`readlink -f`) before opening a `../../docs/` link.

| File | Read it when |
| --- | --- |
| [selection.md](selection.md) | you file a task (duplicate check), go beyond `ready`, `next` or `show`, use list filters (`--tag`, `--since`, `--until`, `--date-field`, `--parent none`, `--under`, `--needs-review`, `-n`), retrospective queries, `search`, a lane or cross-project goal, the pretty `work` column, `--headers`, or the `quiet`, `goals`, `blockers` or `lanes` reports |
| [claims.md](claims.md) | `start`, `note`, `park` or `done` refuses with `stale_copy`, `task_not_found`, `need_held` or a halt; a hook denies; you set `TASKS_SESSION`, declare a `--need`, use `--claim-fence-v1`, or hand work between a worker and its controller |
| [parking.md](parking.md) | `start` refuses with `park_invalidated`, or you park with `--reason dependency`, `capability` or `quiet`, pass `--pin`, `--require` or `--declaration`, run `quiet-check`, write a `run:` note, or take a user through several items or questions |
| [decisions.md](decisions.md) | you open, answer, withdraw or list a named human decision (`tasks decision`, `list --pending`, `park --decision-kind`), read `show`'s `actions`, or record a wait on an event or approval instead of a `--defer` date (**Record gates as prerequisites**) |
| [workspace.md](workspace.md) | you create, hydrate or resume a task worktree, or run its code live |
| [commits.md](commits.md) | a write warns `commit_deferred:`, `commit_failed:`, `commit_unavailable:` or `cleanup needs attention:`, a hook refuses a record commit, a lock wait prints, or you run `tasks commit` |
| [retention.md](retention.md) | you place reports or bulky evidence (**Artifact placement and retention**), account for retained items at park or done, or run any `tasks retained` command (**Retained-state queries**) |
| [operations.md](operations.md) | you file anything but a plain scoped task (idea, shelf, goal, lane, cross-project piece, recurrence), pass `--source`, `--agent`, `--follows` or a stamp, edit fields, needs or tags, append notes with `--stdin`, move or archive a record, change hierarchy or dependencies, resolve an id collision, run `tasks decay` or `revive`, or a refusal or `check` finding names a decayed task |
| [Intent guide](../../docs/intent.md) | you use `tasks intent record`, `behind`, `affected` or `inspect` |
| [attachments.md](attachments.md) | you run `tasks attach`, `detach`, `export`, `attachments` or `blob`, or attach with `--multipart` |
| [locations.md](locations.md) | a command reaches another project or path (`--project`, `--group`, `-C`, a foreign id), or you run `where`, `resolve`, `identity`, `notices`, `register`, `init` or `group`, or set a project color |
| [renames.md](renames.md) | you run `rename`, `--adopt`, `migrate`, `retire` or `unretire`, move a checkout, or reclaim a prefix |
| [references.md](references.md) | you add or edit `--ref`, `--spec` or `--plan` links, read a document with `tasks doc` or `tasks docs`, or run brainstorming or writing-plans (they attach `--spec`/`--plan` and file one child per plan heading) |
| [feedback.md](feedback.md) | you file or triage `tasks feedback` |

## Session protocol

1. Start with `tasks --json prime --summary`. Read all warnings and halts. The first
   read samples lanes, roadmap, closeout, ready work, active work and parks. Check
   `summary.sections` for omissions. Use `tasks ready` or `tasks next` for eligible
   work, `tasks show <id>` for a known task, or `tasks tree <id>` for one goal's subtree.
   Keep the original effective `-C` directory and environment for focused reads and
   pass the original scope arguments where the command accepts them.
   If doing or park rows were omitted, read those complete sections before scheduling
   parallel work or concluding there is nothing to resume. Recover omitted closeout
   invitations from full prime.

   To recover complete sections, run `summary.full` as an argument array in the same
   environment and capture stdout to a persistent file. Parse the file locally and
   read the needed sections in bounded pieces. This fetches current data.

   On `summary_too_large`, report the failure and replay the original invocation
   without `--summary`, keeping its executable, directory, scope and environment.
   Capture stdout to a persistent file, name its path, and read all warnings, halts
   and needed sections in bounded pieces. If full capture fails, report the error and
   keep the operation failed. Report other summary errors directly.

   For pretty `prime` and `tree` columns, see [selection.md](selection.md#pretty-views).

2. When asked what to tackle next, or when recent project context matters, read
   `tasks recent` alongside `tasks ready` or `tasks next`. The log shows what
   happened in the last 14 days; the pickers determine what can be taken now.
   Pick from `tasks ready` (sorted by priority, then size). Never pick an `idea`; scope it first.
   Use the `scope` skill for a deliberate idea review.
   Read picker warnings for omitted work; see `tasks ready --help` and the
   [selection contract](../../docs/user-guide.md#select-work-without-losing-context) for hiding and filter rules.
   A session under a cutoff (`TASKS_MAX_COMPLEXITY=<low|mid|high>` set by its harness, or
   `--max-complexity <level>` on `ready`/`next`) picks only through `ready` and `next`.
   Do not take work from `prime`'s parked or roadmap sections or from `list --parked`,
   and close goals only when `prime`'s closeout offers them.
   A session that cannot meet a shared resource says so: `TASKS_WITHOUT=quiet` (comma-
   separated) in a host's ordinary session environment, or `--without <need>` on
   `ready`/`next`/`prime`/`lanes`.
   A TTY session handed the idle host runs without the variable.
   The one exception: an idea `next` hands you because it is parked waiting on the agent,
   which means resume its scoping, never implement it.

   For list filters, `search`, the scope queue and the reports, see [selection.md](selection.md).

   Never pick a task with children; those are goals. `ready` already omits them.

   For goals with foreign pieces and lanes, see [selection.md](selection.md#goals-and-lanes).

   With nothing in hand, `tasks next` prints the most recently parked task waiting on the
   agent, else the first ready task, in full; `--all-projects` reads every registered
   project and `--project <prefix>` one of them.

3. Run `tasks show <id>` and read the inventory's `required` rows in order before
   starting; use [Task references](references.md#task-references) to retrieve them. `show` lists every related row
   (parent, dependencies, wake targets, related tasks, task-id source, dependents, children)
   with live status. Dependents (tasks whose `depends` names this one) come from the task's
   own project; `tasks show <id> --all-projects` also finds them, and followers, in every
   reachable registered project. Pretty show places a linked task beneath its direct
   parent when both appear and keeps the relationship labels next to each ID.
   Read the task's `process` and follow **Process and workspace** below before
   implementation; state the chosen path and workspace. `tasks start <id>` before
   changing code records you as owner.
   Before asking the user about a task's intent, read its origin by the reading rule: a
   set `origin` field is the record's origin, superseding every occurrence label; an
   absent one is unknown, though an occurrence note labelled `user` or `mixed` means the
   record carries some of the user's words. `user` means the user holds the intent. For
   `agent`, `mixed` or unknown, first follow the record to its originating ask with the
   scope skill's procedure (§2, "Find the originating ask"), record the stage outcomes
   (and any origin correction evidence) in a stamped note on the task
   (`tasks note <id> "origin: <stage outcomes>[; <evidence>]" --stamp`), and ask only
   what that evidence leaves to the user.
   `ready` and `next` omit live claims; see the [claim and checkout contract](../../docs/ownership.md#acquire-refresh-and-release)
   and `tasks start --help` / `tasks release --help` for ownership and recovery.

   For `--claim-fence-v1`, see [claims.md](claims.md#claims-and-refusals).

   `tasks start --force <id>` deliberately takes over another session's claim and records it;
   do not treat it as an ordinary retry. When a harness continues your own conversation under
   a new native session id (a Claude Code `/background` hand-off or `--resume` copy, or Codex
   `/new`, `/resume` or `/fork` in one process), your earlier live claim reads as foreign (`park`
   and `done` refuse with `claimed`); once you confirm the claim's session is the one your own
   conversation continued from, recover it explicitly with
   `tasks start --force <id> --reason "continued from session <old>"`, then park or continue.
   Treat `unverifiable` claims as held; use `tasks release <id> "<why>"` only when you know the
   holder is gone.

   On `stale_copy`, `task_not_found`, a halt, a hook deny, `need_held` or a shared
   terminal, read [claims.md](claims.md#claims-and-refusals) before retrying.

4. `tasks note <id> "<one line>"` whenever scope or understanding changes.

   For `--stdin` batches and the reserved `retained:` prefix, see
   [operations.md](operations.md#batch-notes-and-reserved-prefixes).

   `--stamp` stamps each note; review and awaiting-user flags apply once to the write.
   Use [Artifact placement and retention](retention.md#artifact-placement-and-retention) for
   bulky evidence and retention checkpoints; keep required audit and review notes.
5. `tasks park <id> "<next step>" [--waiting-on user] [--reason <why>]` before ending a
   turn that waits on the user, or whenever you set work down. When parking with
   `--waiting-on user --reason review|decision|approval`, link an existing open
   decision (`--decision <uuid>`) or open one inline (`--decision-kind <kind>
   --decision-origin <origin> --decision-text "<text>"`, adding the artifact pin flags
   for `approval` or pinned `review`); unlinked user `review`/`decision`/`approval`
   parks are refused. Non-request handoffs (`environment`, `dependency`, `session`,
   `capability`, `quiet`) need no linked decision. First complete the
   applicable [retention accounting](retention.md#artifact-placement-and-retention). It records the next step
   and this session in the shared store, releases your claim, and leaves status alone;
   `start` resumes execution. A user's reply alone does not: discuss and append evidence
   while parked, and `start` in the same turn an answer makes the next action yours
   ([Parked discussion](parking.md#parked-discussion)). A host pointer a live test
   repointed into the task's worktree (a launcher symlink, a service unit, a config
   include) is restored before the park, or the park text names it: the record is where
   the next session learns of it. Add `--reason` when one of these fits, and leave it
   off otherwise:
   `review` (the user must inspect and judge an artifact), `decision` (only the user can
   decide), `approval` (you hold a recommendation and want it confirmed), `environment`
   (the checkout or machine cannot run the work), `dependency` (another task or project
   must land first, or an open decision on another task must settle first), `session`
   (the session is ending before the work is), `capability`
   (the work needs more reasoning than this session can supply), `quiet` (the work is prepared and waits for declared execution-environment conditions: an idle host, a TTY or an active Wayland session, exclusive records access, quiescent or exited agent sessions, stopped background services, or a person present).

   For `dependency`, `capability` and `quiet` parks, pins and run notes, read
   [parking.md](parking.md) before parking.

   If any park fails after its note landed (the note is there, but the task was not
   parked), rerun the same command; the rerun adds a second note.

   For where parks appear afterwards, see [parking.md](parking.md#parked-work-in-views).

6. `tasks done <id> "<what landed>"` on the task's branch before it merges (under `[git] commit`
   the CLI commits the record itself; otherwise commit it with the code). The completion message
   is one line; attach multi-line evidence such as verifier or test output (`tasks attach <id> -
   --name <file> --caption "<what it shows>"`) and name the attachment in the message. If
   dependencies are still open, do not `--force` unless the dependency is genuinely irrelevant;
   say why in the message.
   When closing work changes what an open task should do next, update that record in the same
   session. Check the closing task's parent and open dependents in `tasks show <id> --all-projects`,
   and open records whose body or park names the work as pending. State what landed with its
   revision or version, what remains, and who acts next or what blocks them. Write the update
   after integration when it happens in the same session. If integration is still pending at
   handoff, give the branch revision and say what still needs to land. Update the body if it
   already states the status or describes the delivered work as pending. Replace the stale status
   text and preserve acceptance and decision history. Otherwise, append a short note with `tasks note`.
   Complete [retention accounting](retention.md#artifact-placement-and-retention) before closing (`done` or
   `drop`): run `tasks retained state <id> --all-projects` and require exit 0, `complete: true`,
   `incoming.scope == "all_projects"`, `incoming.complete: true`, no unsettled `kept` items in
   `items` (any surviving `kept` item needs an open follow-up task owner other than `<id>`, an
   agreed `"user"` handoff, or — for `done` only — `session:<stamped-identity>` within `done`'s
   immediate same-turn integration window for items this session will merge and dispose of before
   its turn ends, released or re-homed before `park` or the final report; a `kept` item still
   naming `<id>`, a closed task, or an expired/other session, or using `session:...` on `drop`,
   blocks closure), empty `incoming.items` (transfer or re-home incoming custody first),
   and no unfinished `operations`. Bare `tasks retained state <id>` (`incoming.scope == "project"`)
   is for local inspection and basis lookup only and never clears cross-project custody for
   closure; if `tasks retained state <id> --all-projects` refuses (including an unrecognized
   `--all-projects` option on a secondary host that synced `tasks` `main` before rebuilding),
   treat custody as unresolved and rebuild the host's binary with `just install` in the `tasks`
   main checkout before retrying.
   To reopen a done or dropped task (a correction handed back after close), run
   `tasks edit <id> --status todo`, then `tasks start <id>`; `start` alone refuses and names
   that edit.
   A closeout offer and a fresh goal completion both follow children and foreign pieces
   through Done subgoals and stop at Dropped ones. The writer rechecks. Restore missing
   evidence or say why a forced completion is justified. Force reports the obligations
   waived on this write. Cycles, read failures, claims and required outputs still bind.
   `drop` refuses while any local
   descendant is open and has no override — drop or reparent the subtree first
   (`tasks drop <child> "<why>"` / `tasks edit <child> --no-parent`).

   For stamps, `--agent` and recurrence, see [operations.md](operations.md#stamps-and-recurrence).

7. `tasks check` before committing. A failing check means a task and its plan/spec drifted apart; fix both.
   A records repository's pre-commit hook runs `tasks check --staged`, which judges what the
   commit publishes (the index), not the working tree; see [staged checks](../../docs/project-operations.md#staged-checks).
   Findings print as JSON; errors exit 1. `--project`, `--all-projects` and `--group` widen non-staged checks (including `--growth`); wide findings and growth rows carry `project` (see [operations.md](operations.md#growing-records-and-wide-checks)).
8. When a goal appears under `closeout`, confirm it is met and `tasks done <id> "<verdict>"`,
   or add the children still missing.

Never edit `tasks/*.md` directly. For field flags, editor mode, bodies from stdin,
tags and needs, see [operations.md](operations.md#editing-fields).

## Process and workspace

Follow the affected projects' delivered workflow ahead of generic Superpowers
triggers. When project maturity is active, use `tasks where <path>` at pickup
and use `project.stage` only when `project.registered` is true. Use
`tasks resolve <prefix>` for an explicitly named project. The session and an
independent nested checkout can belong to different projects. Take the trial
lookup first and preserve assigned process and review rules for retained units.
For other work, re-evaluate the recorded `process` even on an already scoped
task. Keep a documented user process choice or an approved in-flight plan.
`origin: user` alone establishes neither. Otherwise use the affected stage's
default, including direct for ordinary experimental or pre-release work. Record
a process choice or change and its source; preserve prior notes and artifacts.

Where the delivered workflow still chooses from the recorded process, use it.
The two process values mean:

- `direct`: the scoped task or reviewed plan settles the outcome, approach, and
  verification. Execute without brainstorming or new design/plan documents.
- `planned`: prepare a written design spec for user review, then an implementation
  plan for user review, before implementation. Reuse existing artifacts after
  verifying their contents and review state; links alone never prove approval.
  Brainstorming's own sizing step takes the written-design size, and skipping its
  questions does not waive the spec. When its conversation shows the work is smaller,
  record the evidence and change the process to `direct` before skipping the design,
  the mirror of the direct-to-planned rule below.
- Missing (JSON key omitted): unassessed. Read the full task and relevant code, choose with
  `tasks edit <id> --process direct|planned`, and note the reason before implementation.
  Do not silently default or infer a choice from size, priority, complexity, parents,
  or document links. Ideas still require scoping.

If direct work exposes an unresolved design decision or grows beyond the scoped
task, record the evidence and apply the stage's planning rules before continuing
implementation.
Bounded choices covered by the task do not require that change. Both paths retain
applicable debugging, testing, verification, and code-review skills.

Both code paths use an isolated task worktree: read [workspace.md](workspace.md)
before creating, hydrating or resuming it, or running its code for a live test.

Read-only investigation and task-record maintenance alone need no new worktree. Explicit
user instructions to work in place win. This field does not override higher-priority
instructions; other projects must adopt the policy in their agent instructions before
relying on direct to waive mandatory brainstorming. The CLI never launches skills or
creates worktrees, and does not gate selection or `start` on process.

`add --process` and `edit --process` accept `direct` or `planned`;
`edit --no-process` clears the choice. `check` warns `process_missing` only on
doing records, including goals and plan steps. An unassessed todo is not a finding;
there is no bulk backfill requirement. Parked `phase` is a link-derived resume hint:
`process: planned` with `phase: implementing` on a link-less todo still requires
the document reviews.

## Recording work

Placement of reports and evidence and retained-item accounting are in
[retention.md](retention.md); record commits in [commits.md](commits.md);
attachments in [attachments.md](attachments.md).

### Task operations

- Titles: file a concise title of 2-5 words, at most 48 display cells (longer is refused
  as `title_too_long`), naming the outcome, and a one-line `--tldr "<what it is about>"` (at most 160 cells). When a longer sentence
  is the natural title (a paste line, a report), make it `--long-title` and shorten the
  title. When shortening an existing title with `edit --title`, pass the old sentence as
  `--long-title` so sourced add and feedback recurrence still match it. Lanes and
  top-level goals show their title as a heading in pretty views; that is output, not a
  contract to write for.

- A scoped task: `tasks add "<title>" [--tldr "<one line>"] [--long-title "<sentence>"] -p <0-4> --size <xs|s|m|l|xl> --complexity <low|mid|high> --process <direct|planned> --tag <group> [--need <name>]... [--defer <date|Nd|Nw>] [--source <ref>] [--agent <harness>/<model>] [--origin <user|agent|mixed>] [--origin-session <key>] [--spec <name>] [--plan <name> --step "<heading>"] [--ref '<entry>']...`.
  Add a body with `--body <text>`, or use `tasks add "<title>" --body - < body.md`
  to read a multi-line body from stdin.
  Pass `--origin` on any `add` or `feedback` when your session shows who asked for the
  work each record describes. Use `user` when every substantive ask came from the user,
  `agent` when all came from agents, and `mixed` when one record carries distinct asks
  from both. A blanket request to file or track a discussion leaves each item's origin
  as it was. For example, if the user says “File the ideas from this discussion,” a task
  for an agent's export proposal is `agent`, and a separate task for a filter the user
  requested is `user`. A decomposition child of a user-requested goal is
  `agent` unless the user asked for that piece. When unsure, omit the flag; the tool
  never infers it. When the ask was made in an earlier session, not this one, add
  `--origin-session <key>` (`claude-code:<id>`, `codex:<id>` or `agy:<id>`) to say where to look; it does not
  claim that the user asked. Correct a record later with `tasks edit <id> --origin
  <value>` (or `--no-origin`) plus `tasks note <id> "<evidence>" --stamp`; see
  [Origin](../../docs/task-model.md#origin-and-provenance).
  `complexity` is the reasoning and judgment the task demands given its current spec,
  plan, and context — `low`: the approach is established, the relevant context is
  identified, and correctness has a clear check; `mid`: bounded investigation or
  implementation choices remain, scope and acceptance criteria are clear; `high`:
  substantial discovery, subtle reasoning about interacting behaviour, or an unresolved
  architectural judgment. Rate it when scoping, next to priority and size; rate ready
  work first. A precisely specified concurrent algorithm can still be `high`; touching
  many files does not make a task `high`. `edit --complexity` or `--no-complexity` is an
  explicit reassessment and clears any escalation.
  Choose process separately using **Process and workspace**: a small risky change
  can need planning; a large mechanical change can be direct. Record it at scoping
  alongside size and complexity, including on each child; it is never inherited.

Before filing, run the duplicate check (`tasks search "<phrase>" --all-projects`;
see [selection.md](selection.md#lists-filters-and-search)).

Every other operation (ideas, shelves, moves, decomposition, lanes, dependencies,
pieces, links, archival) is in [operations.md](operations.md).

## Choose task relations

| Field | Assertion |
| --- | --- |
| `parent` | A constituent of this same-project goal; children are its inverse. |
| `depends` | Completion of that task is required under the dependency contract. |
| `pieces` | A foreign task that is part of this goal; it is also a dependency. |
| `wake_on` | Closure is evidence to review this shelved task again. |
| `follows` | Additional work arising from earlier work: deferred work, extension, requested change or correction. |
| `source` | The single filing/derivation origin: a capture, brief, message, URL or originating task. |
| `related` | An informational citation whose meaning is in its prose. |

For `follows` and how these fields combine, see [operations.md](operations.md#follows).
