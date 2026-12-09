---
name: tasks
description: Use when working in a project tracked by tasks, including detached or linked code checkouts with no task records in-tree.
---

# tasks

`tasks` is the repository's task tracker: one markdown file per task under `tasks/`,
managed only through the CLI. Output is JSON unless `--pretty` is given (`check` prints
nothing when it has nothing to report); agents read JSON and use `--pretty` to show the
user a table.
Task objects omit unset optional fields and empty collections; treat missing optional
keys as unset and missing task arrays as empty. `false`, `0`, and empty strings remain.
Response containers (`tasks`, `warnings`, etc.) remain present; `next: null` still means
nothing is eligible. `tasks doc <id> --plan|--spec|<handle>` is the exception: exact UTF-8
body bytes on stdout in every format, with warnings on stderr and no JSON wrapper.
Summary and parked rows expose `step` only when set. `check` distinguishes
`doc_unreachable` (an unavailable reference) from `doc_unchecked` (one summary of
external checks unfinished at the shared budget); warning-only exit 0 does not
mean those documents were verified.

## Read-only action explanations

`tasks show <id>` on a build with action explanations supplies an `actions`
array with each actor, availability, blocking reasons and signals, and a
`decisions` array (when present) carrying logical open, resolved and overtaken
named human decisions. Use it to explain an action over the current record and
this host's observations. On mixed host versions, pass `--actions` to list or
search only when the installed command's help advertises it. Ordinary listings
remain available on all hosts and omit the projection. Continue selecting work
with ready and next, and use the ordinary write commands to act.

## Pending human decisions

Named human decisions live durably on format-2 task records (`format: 2`,
`open_decisions`, `## Entries` JSON lines) so every host and queue sees the same
pending requests and answers. Readers skip intact future-format records (`> 2`)
with `unsupported_record_version` warnings rather than failing unrelated reads.

- **Open:** `tasks decision open <id> [--id <uuid>] --kind drop|suggestion|question|approval --origin <origin> --text "<text>"`
  - Pass a caller-generated lowercase UUIDv4 via `--id <uuid>` and reuse it on retry
    for idempotent replay (`replayed: true`).
  - `drop` and `suggestion` bind to task scope; `approval` requires an exact revision
    pin (`--artifact-repo <repo> --artifact-path <relpath> --artifact-commit <hex>`
    or `--artifact-path <relpath> --artifact-sha256 <hex64>`); `question` accepts
    either scope or an artifact pin.
  - `--scope-verdict "<line>"` records a stamped scope verdict note (and idea
    `reviewed` metadata) in the same atomic save.
  - `--replace-awaiting-user` (only with `--kind question` on a format-1
    `awaiting_user: true` idea) atomically converts the legacy flag into a named
    question. Format-2 records never write `awaiting_user` to disk; read views
    derive `awaiting_user: true` while any open decision exists.
- **Answer / Withdraw:**
  - `tasks decision answer <id> <uuid> --accept "<text>" [--seen-scope <token>]` (accepting a `drop` requires `--seen-scope` from `show` or `list --pending` and atomically drops the task under ordinary claim/descendant guards), `--decline "<text>"` (for `drop`/`suggestion`/`approval`), or `--reply "<text>"` (for `question`).
  - `tasks decision withdraw <id> <uuid> --reason "<text>"` withdraws an open decision.
  - Answering or withdrawing a decision linked to a host-local user park automatically hands that park off to `--waiting-on agent` with the same `next_step` (and other hosts repair their local store on read).
- **Queue & holds:** `tasks list --pending [--all-projects|--project <p>|--group <g>]`
  and `tasks search "<phrase>" --pending` return the canonical oldest-first human
  decision queue (`items[]` of `decision` and legacy `legacy_wait` items, plus
  `coverage`). Open `drop` decisions hold execution (`start`/`ready`/`next`),
  `assess` (`--needs-review`), and `curate` (`sample`); open `question` decisions
  hold `assess` and `curate`; open `suggestion` and `approval` decisions hold
  `curate`. Incidental notes and attachments never clear named decisions.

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

   In `--pretty` (or `TASKS_FORMAT=pretty`), `prime` and `tree` show a compact `work`
   column for goals of every origin (`done/total` local descendants and declared pieces,
   `-` when committed work is zero, `+N` ideas, and `?N` unresolved declared pieces;
   leaves are blank), a
   conditional wrapping legend when goals are shown, local-only tree connectors (`├─ `,
   `└─ `, `│  `), and bold goal IDs. Pretty task tables mark goals `◆` (lanes `≡`,
   recurring records `p`) in their type column. `tree` puts these marks in an unlabeled
   column at the far left. JSON shapes and `prime --summary` are unchanged.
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
   `tasks list` is the wider view: open tasks by priority, or `--sort updated` /
   `--sort created` for the most recently touched or added first (`--reverse` flips it).
   `-n/--limit <N>` keeps only the first N rows, after every filter and the chosen
   order, in every list mode and in `search`.
   `--by-project` (pretty only) groups `list` and `search` rows into A–Z project
   sections after that order and limit, so it never changes which rows appear; JSON
   refuses it with `requires_pretty`.
   `list` and `ready` also take `-p/--priority`, `--size`, `--complexity`, and `--process`,
   each repeatable: repeats of one of these widen (any of them), and different flags
   narrow (all of them). `--size`, `--complexity`, and `--process` accept `none` for an
   unset field; `--priority` does not, since every task has one. `--tag` stays all-of: a
   task must carry every tag given. `--owner`, `--source`, and `--parent` take one value,
   and `--parallel` is a switch. `--need` is all-of, like `--tag`. `--complexity` is a selection over the effective rating,
   not the session cutoff: a session under a cutoff still picks only through `ready` and
   `next`.
   On builds whose help lists it, use `--exclude-tag TAG` on `list`, `search`,
   `ready` and ordinary `tree`. Repeat it to hide tasks carrying any named tag.
   For example, `tasks list --exclude-tag feedback` hides feedback tasks.
   On builds whose help lists them, combine `--min-priority N` (P0 through N)
   with `--since` and `--until` on `list`, `search`, `ready` and ordinary `tree`.
   For example, `tasks search parser --since 2h --min-priority 2` selects recent
   matches at P0–P2. Active bounds use the task's `updated` stamp by default.
   `--date-field` changes the field being tested. `unbounded` disables a bound.
   Filtered tree keeps only matched rows and hoists a match whose direct parent
   is absent. A rooted tree limits candidates to the root and its descendants.
   `--needs-review` keeps the scope queue (`needs_review: true`), each row carrying a
   `review_reason` that `/scope` with no ids draws from:
   `unreviewed` ideas, `woken` and `stranded` reviewed ideas (no recorded wait: open
   dependency, pending proposal, `awaiting_user`, or future deferral), and `unassessed`
   leaf todo or blocked tasks with no process, plus `woken` shelves (closed target/due
   checkpoint) and `stranded` shelves (missing checkpoint/unresolved target). Scope
   selects unreviewed/woken first, stranded ideas second, unassessed rows third, then
   stranded shelves. In `--pretty` tables for a person, those rows carry a leading `*`.
   `note --reviewed --awaiting-user` records that a reviewed idea waits on the user;
   a re-review with `--reviewed` clears `awaiting_user` unless `--awaiting-user` is given
   again, and `--no-reviewed` readmits it with the answer.
   `tasks search "<phrase>"` is `list` narrowed to tasks whose title, long title, tldr or body contains the
   phrase (a literal, case-insensitive substring by default). Add `--word` to require
   a word boundary at both ends of the phrase. Notes are not searched. Search takes
   every `list` option, so `tasks search "<phrase>" --all-projects` (all open work, including shelves) is the
   duplicate check before filing. To search a specific set, give comma-separated registered
   prefixes with `--projects`, as in `tasks search uncertainty --projects beliefs,sci`.
   Never pick a task with children; those are goals. `ready` already omits them.
   A parent must be in the same project, so a goal whose pieces live in other projects
   declares them with `tasks edit <goal> --piece <id>`: each piece is also a dependency,
   and declaring one makes the record a goal, so it leaves `ready` and reaches `prime`'s
   closeout when its effective members and direct dependencies close. A cross-project hub that only holds
   foreign work as `depends`, without declared pieces, is still a leaf: `ready` offers it
   once those close, for the closeout; rate it as that closeout (usually `--process
   direct`), which also takes it out of the `needs_review` queue.
   A lane (`lane: true`) is a goal too, even before it has children, and every row names
   its lane in `in_lane` (the nearest lane at or above it). A session committed to one
   lane picks with `tasks next --under <lane>`; `--under` also narrows `list` and `ready`
   to descendants at any depth, while `--parent` stays direct children. Without `--under`,
   `next` keeps its priority order. `tasks lanes` answers what can run in parallel: each
   lane is `ready` with its pick, `held` on an exclusive need, `waiting` with its causes,
   `paused`, or `empty`.
   With nothing in hand, `tasks next` prints the most recently parked task waiting on the
   agent, else the first ready task, in full; `tasks next --all-projects` does the same
   across every registered project, and `tasks next
   --project <prefix>` reads one of them.
   `tasks quiet` lists work parked waiting for the run conditions it declared (an idle
   host, a TTY, exclusive records, closed or quiescent sessions) across every registered
   project, priority first, as resume briefs with the checkout to open; `-n 1` is the
   top of the queue, and `--project <prefix>`
   or `--group <name>` narrows it. It is the person's bedtime
   view, not a picker: resume an entry by opening a session in the checkout it names
   and running `tasks start <id>` there. Each entry shows its `requires` badges and, when
   it pins refs, a `[STALE]` (invalidated) or `[?]` (unknown) flag from its `validity`.
   Filters all apply together: `--overnight` keeps runs an unattended session can carry
   out here tonight (no person present, no desktop session, not every harness session
   closed, this host covered, no invalidated pin); `--require <cond>` (repeatable, in
   `park --require`'s grammar) keeps runs declaring every condition; `--host <name>`
   keeps runs that cover that host; `--stale` keeps only invalidated entries and
   `--valid-only` drops them. `--stale` conflicts with `--valid-only` and `--overnight`.
   `tasks goals` is the person's goals report, not a picker: user or mixed-origin
   goals across registered projects (`--project <prefix>` or `--group <name>` narrows
   it; `--all-projects` is the default), grouped by canonical project prefix A–Z and
   then newest subtree activity. `--sort activity` gives global newest activity;
   `--sort priority` gives P0 first, then newest activity. `--reverse` reverses all
   keys within each section; open goals stay before closed ones. Progress counts
   descendants and declared pieces: `work` is done/total, `+N` counts ideas, `deps` is
   satisfied/total prerequisites outside the goal's members (descendants and declared pieces), and `?N` counts unresolved targets (never
   satisfied). Fully satisfied dependency sets remain visible as N/N. These pretty
   fractions do not change JSON's open/total/unresolved fields; only array order
   follows the selected sort. Pretty output is the table alone (no tldr rows, sort
   line or key); `tasks goals --help` explains the sort orders, the columns and
   counters, the attention flags, and that park and claim evidence behind `stalled`
   and `you` is this host's. Titles clip with `…` at available width, capped at 80 display cells;
   JSON and `show` retain full titles. Headers remain optional. `--closed` adds goals
   closed in the last 14 days in a final section, ordered by closure date within the
   selected mode, with the closure date in the `active` column. When filing a goal the
   user described, set `--origin user` (or `mixed`) so it appears there.
   `tasks blockers` ranks root blockers, the open prerequisites waiting on no other
   ranked row, by the committed work (todo, doing, blocked) that depends on them,
   directly or transitively, then by what each alone clears (`-n` defaults to 20;
   `--project`, `--group` or `--all-projects` widen the dependents counted). A blocker
   waiting on a ranked row counts through it: JSON lists it after the roots with
   `counted_through`. It is a report, not a picker, and `ready`/`next` keep their order.
   Read `coverage.complete` first: a partial scan (unfollowed out-of-scope paths,
   unresolved references, unreachable projects) gives lower-bound counts and observed
   ranks. `dependencies_cleared_direct_count` and `committed_cleared_count` are never
   readiness or permission. Goals are structural only (lanes, records with children,
   and records that declare pieces); a childless cross-project hub without declared
   pieces counts as work. Park and claim evidence is this host's. `attention: user` needs a
   recorded wait, so record an approval gate with `park --waiting-on user --reason
   approval` (or `note --reviewed --awaiting-user` on a reviewed idea) rather than only
   in prose; a declared need is a resource, not an approval. How long a blocker has
   blocked is not measured yet.
3. Run `tasks show <id>` and read the inventory's `required` rows in order before
   starting; use **Task references** below to retrieve them. `show` lists every related row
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
   A supervised writer using `--claim-fence-v1` follows the descriptor, source
   binding and publication contract in the project's `docs/ownership.md`.
   `tasks start --force <id>` deliberately takes over another session's claim and records it;
   do not treat it as an ordinary retry. When a harness continues your own conversation under
   a new native session id (a Claude Code `/background` hand-off or `--resume` copy, or Codex
   `/new`, `/resume` or `/fork` in one process), your earlier live claim reads as foreign (`park`
   and `done` refuse with `claimed`); once you confirm the claim's session is the one your own
   conversation continued from, recover it explicitly with
   `tasks start --force <id> --reason "continued from session <old>"`, then park or continue.
   Treat `unverifiable` claims as held; use `tasks release <id> "<why>"` only when you know the
   holder is gone.
   Follow `stale_copy` and `task_not_found` recovery guidance for the recorded checkout;
   when neither a claim nor a park names a missing task, `show` and `doc` may name
   record files observed in other records worktrees and offer canonical `show`
   inspection. The failed command still returns `task_not_found`; it does not
   read that sibling record's history/documents or publish dependency authority.
   Ambiguous/incomplete searches do not select a copy; explicit retries revalidate.
   Linked projects search overlays; detached projects share one records home and
   do not search historical code-tree copies.
   Missing-record write discovery offers a write retry only for a complete unique
   match with the same known shorthand project and known occupancy. An occupied
   discovered home may offer an explicit `note` append; other occupied writes
   and unknown occupancy offer inspection only. Linked code claims occupy the
   registered overlay they map to, not every overlay branch. Main-checkout
   handoffs lead with integration. These hints change neither write routing nor
   the older strict claim/park missing-record remedy.
   `stale_copy` has no override. Leave records held by another live session to that session,
   except when `tasks note` offers its explicit `tasks -C <wt> note ...` remedy to append a
   note to the newer copy in place. A parked checkout with no live or unverifiable foreign
   claim is not occupied and offers the `-C` retry.
   Equal stamps with different bytes can follow same-second writes or Git conflict
   resolution. Coordinate with active owners to resolve divergent histories through Git,
   preserving notes, artifacts and authoritative frontmatter. Integrate identical resolved
   record bytes into every equal-stamp sibling before retrying in the intended checkout;
   a one-sided union still refuses. Keep the authoritative `updated` stamp: the successful
   CLI retry advances it. Never edit a timestamp or take over a live claim to bypass this.
   An open task tagged `halt` in the registered checkout stops new lower-priority starts
   in that project, including from older worktrees. `prime`, `ready`, and `next` name
   the halt and show eligible work; an already doing task may resume. To override a
   halt, use `tasks start <id> --force --reason "<one-line explanation>"`. The reason
   is recorded on both the halt and the started task. Start's reason is free text;
   park's `--reason` below is a fixed choice from its own vocabulary.
   Session integrations can call `tasks hook claim-guard` on Stop and
   `tasks hook halt-notice` on SessionStart. They consume relay schema-2 subscriber
   envelopes, not native payloads. The read-only guard returns allow/deny with
   recovery guidance; it never parks, releases or overrides a claim. The notice
   reads the registered halt authority. See the [hook protocol](../../docs/hooks.md)
   for replies, failures, exemptions and route qualification limits. A configured
   hook or a deny message grants no activation or override authority.
   A need declared `exclusive` names a host resource (an idle host, a device) and serves
   one session at a time across every project on the host that uses the name. `start`
   records the task's exclusive needs as holds on its claim. `ready`, `next` and `prime`
   hide other sessions' steps that need a held resource, with a warning naming the holder.
   Starting such a step (or `edit --status doing`) fails with `need_held`. Override it
   deliberately with `tasks start <id> --force --reason "<why>"`, which notes the task and
   a same-project holder. Your own session may start more steps that need what it already
   holds. A park or a dead session releases the hold. A long run that keeps the resource
   should heartbeat with `tasks note`, or a pid-less claim lapses with its TTL. Change the
   needs of a claimed task only under your own claim (`start --force` takes it over first).
   Adding an exclusive need that another session holds takes `tasks edit <id> --need <n>
   --force --reason "<why>"`.
   Set `TASKS_SESSION` (and `TASKS_SESSION_PID`, when a long-lived process id is available)
   when concrete native identity is unavailable and several agents share one terminal or
   harness process. Distinct Codex threads already supply separate native identities;
   unnecessary explicit overrides bypass native root association.
   For relay identity setup and recovery, see [Relay identity](../../docs/ownership.md#identity-and-liveness).
4. `tasks note <id> "<one line>"` whenever scope or understanding changes.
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
   `--stamp` stamps each note; review and awaiting-user flags apply once to the write.
   Use [Artifact placement and retention](#artifact-placement-and-retention) for
   bulky evidence and retention checkpoints; keep required audit and review notes.
5. `tasks park <id> "<next step>" [--waiting-on user] [--reason <why>]` before ending a
   turn that waits on the user, or whenever you set work down. When parking with
   `--waiting-on user --reason review|decision|approval`, link an existing open
   decision (`--decision <uuid>`) or open one inline (`--decision-kind <kind>
   --decision-origin <origin> --decision-text "<text>"`, adding the artifact pin flags
   for `approval` or pinned `review`); unlinked user `review`/`decision`/`approval`
   parks are refused. Non-request handoffs (`environment`, `dependency`, `session`,
   `capability`, `quiet`) need no linked decision. First complete the
   applicable [retention accounting](#artifact-placement-and-retention). It records the next step
   and this session in the shared store, releases your claim, and leaves status alone;
   `start` resumes it. A host pointer a live test repointed into the task's worktree (a
   launcher symlink, a service unit, a config include) is restored before the park, or
   the park text names it: the record is where the next session learns of it. Add
   `--reason` when one of these fits, and leave it off otherwise:
   `review` (the user must inspect and judge an artifact), `decision` (only the user can
   decide), `approval` (you hold a recommendation and want it confirmed), `environment`
   (the checkout or machine cannot run the work), `dependency` (another task or project
   must land first, or an open decision on another task must settle first), `session`
   (the session is ending before the work is), `capability`
   (the work needs more reasoning than this session can supply), `quiet` (the work is prepared and waits for declared execution-environment conditions: an idle host, a TTY or an active Wayland session, exclusive records access, quiescent or exited agent sessions, stopped background services, or a person present).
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
   If any park fails after its note landed (the note is there, but the task was not
   parked), rerun the same command; the rerun adds a second note.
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
   `prime` lists parked work first with where it was left; a park this host kept after
   the record closed elsewhere is a warning naming the command that clears it (`tasks done
   <id>`, or `tasks drop <id> "<why>"`), not a row. `ready` omits work waiting on
   the user; `list --parked` is the picker's feed. `list --parked --waiting-on user
   --all-projects` is the person's queue: everything parked on them, with each next step.
   For `--pretty` tables shown to the user, `--headers` labels the columns and
   `--no-headers` explicitly hides them. Valid `TASKS_HEADERS=true|false` overrides
   `output.headers` in the existing user `tasks/config.toml`; explicit flags win and
   missing values default false. Invalid supplied config/env still fails. Upgrade
   readers before adding new host keys; changing host preferences remains separately
   authorized.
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
   Complete [retention accounting](#artifact-placement-and-retention) before closing (`done` or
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
   For creation and completion stamps, see the [stamp contract](../../docs/task-model.md#origin-and-provenance)
   and `tasks add --help` / `tasks edit --help`. When `TASKS_AGENT` is unset, pass
   `--agent` on `add` only with the harness/model you know (`<harness>/<model>`, or
   the harness alone); when unsure, pass nothing — never guess. `feedback` has no
   flag: supply `TASKS_AGENT=<harness>/<model>` on that invocation when known.
   Under Codex (`CODEX_THREAD_ID` set), inline `TASKS_AGENT`/`TASKS_MODEL` are
   ignored in favour of `relay model --harness codex` (unless `source.nearest`
   names another harness matching `TASKS_AGENT`'s prefix); `--agent` still overrides.
   Under Claude Code the model half is the enclosing session's model.
   Recurring sweeps use `--every 30d` (positive whole days or weeks, up to 36500 days;
   goals cannot recur). `done` closes normally, anchors the next cycle, and writes an
   occurrence note. A due recurrence appears in `ready` still marked `done`; use `start`
   before closing its next occurrence. Early runs are allowed. `list --periodic` shows
   what is coming up; `edit --no-every` stops recurrence and clears its anchor.
7. `tasks check` before committing. A failing check means a task and its plan/spec drifted apart; fix both.
   A records repository's pre-commit hook runs `tasks check --staged`, which judges what the
   commit publishes (the index), not the working tree; see [staged checks](../../docs/project-operations.md#staged-checks).
   A clean check prints nothing and exits 0; findings print as JSON, and errors exit 1.
8. When a goal appears under `closeout`, confirm it is met and `tasks done <id> "<verdict>"`,
   or add the children still missing.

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

A step that uses a shared resource records it with `--need <name>` (repeatable), drawn
from the project's `[needs]` vocabulary in `tasks/.config.toml`:
`[needs.quiet]` with `meaning = "<one line>"` and, for a resource only one session can use
at a time, `exclusive = true`. Name an exclusive need after the host resource it stands
for: exclusive names are one namespace across every project on the host. Prefer a need to
an ad hoc `needs-*` tag. `add`/`edit` refuse an undeclared name (`unknown_need`), and
`check` errors on a record naming one; add the vocabulary entry first. `edit --need`
appends, `--rm-need` removes, and `--no-needs` clears. Change status and needs in
separate operations: `edit --status` refuses the needs flags, and an editor save may not
change both.

Project identity colors are assigned by an optional top-level `color = "#RRGGBB"` in
`tasks/.config.toml`, before any table headers. Use exactly six hex digits (either case);
invalid values fail with a typed config error. Change the value to recolor or remove the
key to restore existing styling. Init/reinitialization and prefix rename preserve it.
Pretty output paints a project's name in that RGB: prefixes in
`projects`, `groups` and `where`; task ids and titles in table views (including `goals`), and in `show`/`next`
(the overview line included) by the project each id belongs to. IDs use a fixed shade
mixed 30% toward white from the project color (with bold added on goal IDs in `prime`
and `tree` pretty views, or bold alone without a project color; tree guide segments step
in OKLab by column depth 1–6 toward `fg` with a 3:1 contrast floor against `bg`, or dim
chrome without a resolved palette). Activity-aware titles use an independent
lightness range and may be lighter than IDs; higher activity increases contrast toward
the more readable of black/white against the theme background, with a 3.5:1 floor.
Project hue is preserved with chroma reduced to fit sRGB. `claims` stays
uncolored. Unassigned or unreachable projects keep existing styling; other columns keep
their roles. Existing `--color`, `TASKS_COLOR`, `NO_COLOR`, and auto
controls apply; stored IDs are unchanged. JSON carries the color as lowercase
`color: "#rrggbb"` on `projects` rows, `where`'s `project`, resolved `resolve` rows, and
`goals` rows (omitted when unset or unreachable, and by `resolve` with a warning when a config cannot
be read): read it there, never from config files.

`--source <ref>` records where a task came from (a URL, a message id, a note); tasks never interprets it.
`tasks list --source <ref>` finds everything filed from one reference, matched exactly.
A sourced `add` is idempotent: when the project already holds a task with that same source
*and* title (its title or `long_title` equal to the given title or `--long-title`), in any status, the existing id comes back as `action: "reused"` and nothing is
written, so refiling a batch from one origin never duplicates. The other flags on a reused
call are ignored, not merged — `tasks edit` that id if the record should change.

Id-taking commands route by prefix, retaining the current checkout for a matching prefix;
see [Project routing](../../docs/user-guide.md#route-across-projects).

ID-valued read filters route the same way: list/search/ready `--parent` and
`--under`, and next `--under`, select the named project inside or outside another
project. Matching prefixes keep the local checkout/worktree. With both filters,
their canonical prefixes must agree unless explicit scope is set. `--project`,
`--group`, `--all-projects` and search's `--projects` take precedence; filters narrow that scope and a
target absent from it is `task_not_found`. Cross-project parent/ancestor predicates
cannot match even in a wide scope. Bare suffixes still mean the original cwd's
project (or `-C`), never the routed destination.

`--source` stays literal and supplies no scope. Outside every project use
`tasks list --all-projects --source ops-2fe949 --status todo` to find everything
filed from that exact reference, including other projects. With no ID filter or
explicit scope, filtered reads report `no_project` with scope guidance. A foreign
ID does not bypass malformed local config or broken Git metadata.

Completion for these read filters and `tree <id>` follows a typed foreign prefix,
keeps local/worktree IDs for a matching prefix, and honors explicit scopes. With
an empty fragment it offers local IDs only; outside a project it offers neither
registry-wide enumeration nor bare suffixes. Completion errors remain silent.

## Project locations

`tasks identity refresh [<prefix>...]` writes each entry's snapshot from its
registered root's committed `identity.toml`, including when run from a worktree.
No prefix selects the current project; rename aliases are accepted. `--all` takes
every registered prefix and reports absent roots as `unreachable`. Linked projects
use the overlay's committed identity. `--from <file>` seeds one project only, and
refuses `identity_committed` if the root already has a committed identity. A malformed
source, prefix mismatch or detached root HEAD gives an error without replacing the
snapshot. An unchanged identity keeps its timestamp. Writes preserve unrelated config
text and use one lock/commit per records repository, committing only configs whose
`[git] commit` is enabled. Rows report branch/commit after HEAD was read (except
`seeded`); every requested project is attempted, and any `error` row exits 1.

`tasks resolve --all` lists registered and discovered records-entry prefixes in
prefix order; discovered-only entries keep status `unregistered`. Enumeration keeps
literal keys while explicit inputs still follow rename aliases. A readable
`entry` adds config/records/checkout paths, layout, snapshot identity and optional
private fields without changing existing row fields. Unreadable entries produce
`entry_error` and a warning. `--all` conflicts with inputs and `--stdin`;
`--freshness` adds `entry.freshness` (`current`, `behind`, `unknown`) against the
root's committed identity (the overlay for linked projects). Path rows inside a
known records store add `records_store`, including the store root, missing suffixes
and symlinked ancestors. Resolve reads no task records and never writes or locks;
git runs only for requested freshness or the existing
unregistered-path fallback.

`tasks notices` prints what this host must run to take up its records stores: one
row per unregistered entry whose checkout is here (`kind: unregistered`, with the exact
`tasks init`) and per rename another host made (`kind: unadopted_rename`, with the
exact `rename <old> <new> --adopt`); it prints nothing when there is nothing.
`tasks register [PREFIX...] [--explain]` runs those inits; see
[taking up synced records](../../docs/project-operations.md#taking-up-synced-records).
`check` errors `stage_missing`, `stage_invalid` or `stage_conflict` (registered projects
sharing a Git repository with different stages) and warns `word_collision` when another
entry claims one of the project's words.

Use `tasks where [PATH]` to find the project a path opens, including from a code
worktree with no `tasks/.config.toml`. Its `project` object names three locations:

| field | in-tree | detached | linked |
| --- | --- | --- | --- |
| `root` (what `tasks root <id>` prints for the registered project) | code checkout | code checkout | overlay project directory |
| `checkout` (code) | = root | = root | foreign code checkout |
| `records` (task records and working documents) | = root | `<records-root>/<prefix>` | = root |

`where` reports `kind: "in-tree" | "detached" | "linked"`; `linked` is true only
for `kind: "linked"`. An in-tree worktree reports its own locations. `holds_records`
says whether the repository keeps records; a detached code checkout normally reports
false, but true while HEAD still tracks the old config. `projects` rows always carry
`records`; an unreachable row omits `checkout` and `kind`. Two projects declaring one
checkout is `checkout_conflict`.

To create or pair a detached project, run in its main code checkout:

    tasks init --prefix <p> --records <records-root>

The records root must already exist. Init creates or adopts `<records-root>/<p>`,
with `tasks/.config.toml`, `[checkout] path` and `kind = "detached"`, and
`[git] commit = true`. The host registry keeps `[projects]` pointing at the code
checkout and a separate `[records]` table mapping the prefix to its records directory.
Nothing is written in the code checkout. Repeat the command on each host after sync;
`--records` excludes `--checkout`. Upgrade each host's binary before pairing: older
binaries cannot parse the detached config and drop `[records]` on their next save.

- `records_in_tree`: the checkout's working tree or index still has
  `tasks/.config.toml`. Preserve the records in the records repository first, then
  stage their removal with `git rm -r tasks` and rerun `init --records`; HEAD may
  still track the config while the index deletes it.
- `records_moved`: an old code branch still holds a config whose prefix is paired
  elsewhere. Rebase or merge the main branch; its old `tasks/` is read-only history.
  Plain `init` in a paired checkout also refuses this way: use the named
  `init --prefix <p> --records <records-root> --force` to pair it again.
- `records_unpaired`: a registered code root has neither config nor a `[records]`
  pairing. Run `init --prefix <p> --records <records-root>` there on this host;
  plain `init` is for a root that keeps no records elsewhere.

A linked project is created instead by running
`tasks init --prefix <p> --checkout <path>` in its overlay project directory. Its
config carries `[checkout] path`; its records and working documents stay in the
overlay. Commands in either kind's code checkout or worktrees open its records;
claims and parks name the code worktree, so resume there. `check` warns
`checkout_missing` when the code checkout is absent on this host.

For detached and linked projects, commit records in the records repository (under
`[git] commit` the CLI makes those commits), including before `git worktree add`.
Record completion after the code commit. Create worktrees only in the code checkout;
the shared records stay on the records repository's branch. For linked projects,
task ids never appear in the foreign code repository: its commits, branches, pull
requests and docs cite its own issue key when there is one, recorded with `--source`.

For read scopes, consult the command's `--help`: `--project <prefix>` reads the registered
root (including from a worktree), `--group <name>` a group, and `--all-projects` every
reachable project. On `tree <id>`, an explicit `--project` wins over the id's prefix.

A project group is a named set of registered projects, declared in this host's registry
and not synced. Each host declares its own groups.

- **Managing groups.** `tasks group set <name> <prefix>...` creates or replaces a group,
  and a retired prefix resolves to its live name. `tasks group rm <name>` deletes a group.
  `tasks groups` lists each group with whether each member is reachable.
- **Names.** Names use the tag grammar (lowercase letters, digits, `-`). A name cannot be
  a live or retired prefix, or a prefix an unfinished rename reserves. Registering a
  prefix (`init`, and `init --force` re-pointing one) and `rename` refuse a prefix that
  names a group. Groups may overlap.
- **Membership changes.** `rename` carries membership to the new prefix. `unregister`
  drops the prefix from every group, and deletes, with a warning, any group it leaves
  empty.
- **Reading a group.** Under `--group`, `prime` adds `group` and its `prefix` is null.
  Warnings about unreachable projects or unknown halt state name members only. A group
  whose members are all unreachable gives those warnings and empty results.
- **Errors and limits.** A misspelled name is `unknown_group`. `tasks claims` always reads
  every store.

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

`add --process` and `edit --process` accept `direct` or `planned`;
`edit --no-process` clears the choice. `check` warns `process_missing` only on
doing records, including goals and plan steps. An unassessed todo is not a finding;
there is no bulk backfill requirement. Parked `phase` is a link-derived resume hint:
`process: planned` with `phase: implementing` on a link-less todo still requires
the document reviews.

Codex claim `root_session`, when present, is `codex:<root>` grouping metadata,
never an immediate parent or ownership authority. Same-owner refresh without root
data retains it; conflicting known roots refuse until the owner restores exports
or releases with `park` before intentional reassociation. Takeovers record the
new owner's root. Older claim writers can discard it. Relay worker acquisition
uses the worker's own row, selected only by its `CODEX_THREAD_ID`, and refuses a
worker relay has not registered; Codex proof-only continuation needs
a matching concrete thread even when process ancestry agrees. A legitimate owner
missing that thread can recover with the exact held `TASKS_SESSION` from `show`;
never fabricate a thread or use the command PID as a liveness handle.

### Record-commit recovery routes

A record-only commit still runs content checks, and those read the working tree and
the host's tasks registry, not the commit, so it can be refused for content it does
not contain. Never bypass the hook or carry the record by patch; name the check and
paths and ask the user, parking `--waiting-on user --reason decision` until they answer:
- Failure committed in HEAD: on an explicit work-in-place instruction, repair it in
  place, commit the repair by pathspec (`git commit -m "…" -- <paths>`) so the staged
  record stays out, then commit the record and create the worktree.
- Unrelated uncommitted edits (someone's draft): with their consent, `git stash push --
  <paths>`, commit the record, `git stash pop`; confirm the commit holds only the record,
  since a hook may regenerate and stage a guide the stash left clean. Never edit or
  commit their draft.
- A cross-project reference whose project is unregistered or unreachable on this host:
  register or sync that project, then commit.

## Worker handoff

A worker releases its claims before ending its assignment: `done` if responsible
for closing completed work, otherwise `park --waiting-on agent` naming the
controller's next action and authoritative worktree. Verify release before
reporting completion. The controller runs `start` before review edits or closure.
An agent-waiting park is visible to every agent and is not reserved for the
controller; its next-step text is a convention, not an ownership restriction.
If a worker exited without release, the controller may use explicit `start
--force --reason` recovery only after its own wait/completion result for that
specific worker establishes the assignment has stopped, with no pending tool,
check or background process. A timeout, silence, the root session's state, and
the shared harness PID are not that evidence. If completion reports work still
running or the state is uncertain, reconcile it with the worker and keep waiting;
do not take over. Inspect the worker's result and claim before takeover. The
worker may be resumable later; do not resume it on the task after taking over
without a new ownership handoff. No worker closes a controller's live claim,
and no controller closes a worker's live claim merely by being its parent.

## Recording work

### Artifact placement and retention

Keep intent, scope, acceptance and named references in the task body. Notes hold
short decisions, changed facts, required audit/review entries and next actions.
Put long reports, transcripts, inventories and repeated tables in artifacts:

- Small immutable evidence: use `tasks attach` and a `files:<name>` reference.
  Preserve changed versions under new names; verify the ledger and exact bytes.
- Evolving reports, ledgers and receipts: use the authorized records/overlay
  document home under `docs/notes/`, or persistent task storage when that home is
  not authorized for the content. Specs and plans keep their profile destination.
- Large, mutable or layout-refused raw evidence: use persistent task storage with
  its location, hash and ownership discoverable from the task.

For a small final execution report authorized for the task's records, use the
same task and name in both commands:

    tasks edit <id> --ref 'report (output, kind=report): files:execution-report.md'
    tasks attach <id> <report-path> --name execution-report.md

For an authorized evolving report, declare a records-relative output such as
`report (output, kind=report): docs/notes/execution-report.md`.

For a host-only report covered by a parent workspace manifest, cite the owning
parent and the manifest member path in the child task. For example, record that
the parent owns `runs/execution-report.md` in its retained workspace on the
recorded host. Follow the parent's custody history with
`tasks retained state <parent-id> --host <owning-host>`, including from another
host. Before relying on the raw report, retrieve and verify the pinned manifest,
then hash the member on the named host and compare its SHA-256 with the manifest
entry. Custody history records
dated observations. Check with the owner when the recorded copy is uncertain.

Declare an authorized portable summary with its own output handle. Fresh
completion checks the local document's presence or the ordinary attachment's
live ledger entry and safe file presence, according to the declared target.
Verify exact report versions and host-only bytes through their own evidence.
See [Execution report placement](../../docs/documents.md#execution-report-placement).

Design-document permission does not authorize operational data in a code
repository. Work/external projects need an authorized private records destination
or persistent storage and a permitted pointer; resolve missing publication
permission before publishing. Attachments and refs confer no permission or cap
exemption. Many rows call for an artifact; an independently actionable outcome,
owner, dependency, approval or retention lifetime calls for a separate task.

For projects adopting lore's retained-item guidance, read the installed
[retained-item contract](~/.agents/skills/references/retained-item-records.md)
before creating, refreshing, recovering or releasing retention records, and before
park/done accounting. It owns placement details, changed-item records, container
coverage, exact host checkpoints, publication/recovery order and cleanup ownership;
do not duplicate its fields here or infer a tasks parser API. If the installed
contract is unavailable, resolve that missing input before asserting a checkpoint.
Follow its fresh inspection and immutable-basis procedure even when every item is
unchanged. A recorded observation is not proof of current filesystem state.

### Retained-state queries

Use `tasks retained state <id> [--at <revision>] [--host <host>] [--all-projects]` to inspect
Git-pinned logical retention history (`--all-projects` conflicts with `--at`). JSON reports the
immutable basis, effective items and their source ordinals, checkpoint coverage, operation phases,
scoped diagnostics, and `incoming` (`scope`, `complete`, `items`, `diagnostics`) covering external
`next_owner: "task:<id>"` custody across same-project (`"project"`) or all registered and retired
projects (`"all_projects"`, `"none"` under `--at`). `complete: false`, `incoming.complete: false`,
or a null item record means unresolved uncertainty; never substitute its predecessor. Default reads
bind incoming candidate discovery to each project's pinned `B_P` tree (verifying required `.notes`
archives via `history::load_logical`), refuse dirty task/archive working or index inputs, and run a
joint stabilizing `(symbolic-ref, HEAD)` freshness recheck across `<id>`, move-chain hops,
candidate holders, newly observed commit edges, staged `:0:` index entries, and working-tree
task/archive files before return. Unrelated committed records changes can succeed while
preserving the original basis and ordinals; intervening participant-tree edits,
including a revert, refuse on `<id>` and isolate to `incoming.diagnostics` (`incoming.complete:
false`) on external holders. Ordinary attachment/payload bytes stay historical query
inputs. Explicit `--at` historical reads use only pinned task/archive blobs and skip incoming
discovery (`incoming.scope == "none"`, `incoming.complete: null`). Missing or
conflicting evidence fails explicitly. This query does not verify current retained payload bytes.
Whenever clearing a task closure (`done` or `drop`), require `tasks retained state <id>
--all-projects` to exit 0 with `complete: true`, `incoming.scope == "all_projects"`,
`incoming.complete: true`, no unsettled `kept` items in `items` (an effective `kept` item already
naming an open follow-up task other than `<id>`, an agreed `"user"` handoff, or — for `done` only
— `session:<stamped-identity>` within `done`'s immediate same-turn integration window for items
this session will merge and dispose of before its turn ends, released or re-homed before `park`
or the final report, permits ordinary closure, while a `kept` item still naming `<id>`, a closed
task, or an expired/other session, or using `session:...` on `drop`, blocks closure), empty
`incoming.items`, and no unfinished `operations`; bare `tasks retained state <id>`
(`incoming.scope == "project"`) is for local inspection and basis lookup only and never clears
cross-project custody for closure. If `tasks retained state <id> --all-projects` refuses (including
an unrecognized `--all-projects` option on a secondary host that synced `tasks` `main` before
rebuilding), custody remains unresolved until `just install` is run in the `tasks` main checkout
and the retry succeeds.
For an existing `[retention_recovery]` declaration, preserve its source repository,
retaining branch, frozen endpoints and exact historical notes. The declaration
selects independent source read contexts for old in-tree Bases; new operations
still use current detached inputs. `state` retains full immutable proofs, while
routine `check` validates boundary/tree identities and exact logical prefixes
without phase-proof walks. A successful read never verifies current payloads.
Explicit manifest bindings authorize only their exact source note/attachment;
external manual paths stay literal. Missing evidence and mixed-epoch operations
refuse. `--at` resolves in destination records, not the source. See
[configuration](../../docs/configuration.md#project-settings) and
[migrated history](../../docs/retention.md#migrated-in-tree-history).
Prepare complete config bytes and preimages, rehearse those same bytes in a
throwaway records clone with real sources read-only, then obtain separate explicit
authority before live activation or installation. A changed preimage requires
reconciliation and another rehearsal. Older readers ignore the table and remain
blocked; use the updated writer for config edits. Rename refuses with recovery.

New native checkpoint/transfer admission requires detached or linked records for
every participant; any in-tree participant refuses before intent/artifact publication.
Existing durable in-tree operations retain retry/reconcile routes; a staged phase
alone grants no exception. Existing retained history needs supported recovery before
records migration. The manual route cannot bypass a pending operation or failed
publication. Lifecycle mutations require one coordinated writer host for every
participating task. Prevent other-host writes until completion or reconciliation has committed
and records have synchronized; claims and locks are host-local.
`tasks retained checkpoint <id> --request <path>` performs fresh whole-host
accounting after an owned start, with Git-backed auto-commit records and a
participant-fresh input basis. An ancestor basis is usable only if branch,
pairing and protected task/archive/attachment paths stayed unchanged through every
intervening commit, including merge parents. Request terms keep the original basis;
phase checks use the last successfully committed/read-back phase. Permitted pending
ordinary notes and park/start remain resumable without rewriting that phase basis;
reserved evidence edits still refuse. It includes every known local kept identity even when omitted from declarations.
Keep request/manifest metadata outside the inventoried container.
On fresh `checkpoint` (participant project) and fresh `transfer` (receiver project),
directory containers run a metadata-only precheck before `publish::intent` writes
any reservation or hashes file contents: manifests within `[attachments] max_bytes`
(default 2 MiB) attach as single-file `retained-manifest-<sha256>.json`; oversized
manifests publish and verify natively as multipart `.part-NNNN` and `.catalog.json`
members when `[attachments] multipart_validators` is declared (`[]` or validator
entries) and manifest bytes, part count, and `.catalog.json` fit `multipart_max_bytes`
(default 16 MiB, ceiling 256 MiB), `multipart_max_parts` (default 16, ceiling 256),
and `max_bytes`, keeping `RetentionRecord.manifest` at
`<records>/tasks/files/<id>/retained-manifest-<sha256>.json` and reusing unchanged
live multipart manifests without duplicate notes. When `multipart_validators` is
undeclared (`multipart_validators_undeclared`) or limits are exceeded
(`attachment_too_large`), fresh `checkpoint`/`transfer` refuses before `intent` with
zero notes or files written and payloads untouched: declare `multipart_validators`
(or raise `multipart_max_bytes`/`multipart_max_parts` within 256 MiB / 256 parts)
and rerun, or retain an off-container `Manifest 1` file under
`$WORK_ROOT/<project>/<task-id>/` via the manual checkpoint route.
Retry the same operation id with the same parsed request; preserve prior changed
payloads through explicit immutable locators. Artifact batches validate all targets
before writing and roll back newly created files on pre-save failure while preserving
pre-existing/reused evidence (`; cleanup needs attention: could not remove <path>: ...`
means rollback unlink/rmdir failed and preimage restoration was skipped); an
unexpected unledgered file in `tasks/files/<id>/` fails `working_preimage` naming
`tasks/files/<id>/<name>` so you can preserve/verify a copy outside `tasks/files/<id>`
if needed and remove the unledgered file before retry or reconcile.
`accounted_unknown` is successful accounting, not verification. A completed retry
returns historical publication references and explicitly leaves current bytes
unchecked. Errors keep the durable reservation; they do not park or close the task.
See [retained lifecycle](../../docs/retention.md) for request and resolution contracts.

`tasks retained transfer <from> <to> --request <path>` moves selected custody after
both owned starts and participant-fresh input bases. Its strict request lists the
sender identities and common receiving purpose/trigger. It leaves physical bytes
and unselected independent identities in place. Receiver kept records commit
before sender release, with full verification again at the release boundary.
Receiver collisions refuse even with equal hashes. Retry the original immutable
request after interruption; committed release needs only missing final receipts.
A completed retry returns dated historical results, not current verification.
`tasks retained reconcile <coordinator> --request <path>` explicitly ends an
irrecoverable pending operation using a stable directive and fresh participant
bases. It keeps custody, records unknown observations (including degrading an
over-cap generated directory manifest during `reconcile_ready` to `kept`/`unknown`
rather than failing with `attachment_too_large`), verifies all ready commits,
and only then ends reservations through the coordinator terminal. It never releases
bytes or completes the requested transfer/checkpoint; committed sender release
requires finishing the original operation. Malformed history remains blocked and
needs explicit repair. Keep original named retained refs available.

To repair historical malformed `retained:` item notes without rewriting history or
running whole-host enumeration, append a source-bound resolution via `tasks note`:
`retention resolution: {"version":1,"bad":<Source>,"successors":[...],"reason":"..."}`
(targeting `retained:` item notes only, never `retention operation:` or machine
`retention checkpoint:` envelopes, with `bad.basis` verified against pinned Git
history). This works directly on closed (`done` or `dropped`) tasks without reopening
implementation (`edit --status todo`) or `tasks start` (preserving existing
attached manifests at `<records>/tasks/files/<id>/<name>` when appending valid
`version: 1` `retained:` successor notes), on `released` items, on other-host items
(replayed unfiltered before `--host`), on historical spaceless `retained:` notes
(`retained:{...}` without a space after `retained:`, keeping unresolved spaceless notes
out of `state::replay` so `checkpoint`/`transfer` admission is preserved while clearing
`incoming`'s source-bound `malformed_record` diagnostic and replaying any spaced
`version: 1` `retained: ` successor normally; `CheckpointRequest.resolutions` targets
spaced `retained: ` notes only), and on 0-item accidental `retained:` prose
(`"successors": []`, or `CheckpointRequest.resolutions` with `"declarations": []`).
`verify::preflight` strictly requires integer `version: 1` on existing manifests
and refuses pre-`Manifest 1` historical formats (`unsupported historical manifest
format; preserve and migrate it explicitly`). Before `checkpoint` or `transfer` on
a pre-`Manifest 1` item: (1) leave the historical manifest untouched, build a
canonical `Manifest 1` file (`{"version":1,"entries":[...]}`) outside the container,
compute its SHA-256 `<sha>`, and `tasks attach <id> <tmp> --name
retained-manifest-<sha>.json` (adding `--multipart` when over `max_bytes` with
`multipart_validators` configured, or placing it under `$WORK_ROOT/<project>/<task-id>/`
for manual-route projects); (2) append a valid `version: 1` `retained:` successor
citing `<records>/tasks/files/<id>/retained-manifest-<sha>.json` (or `$WORK_ROOT/...`)
plus `retention resolution:` if the prior note had a diagnostic, and confirm
`tasks retained state <id>` reports `complete: true`; (3) run `checkpoint` or
`transfer` from that refreshed `basis`.

Pending retained operations reserve task/evidence mutation while permitting reads,
unrelated appended notes, start/claim refresh and park (`retention resolution:`,
`multipart:`, and `blob:` are reserved and cannot commute with a pending operation). Complete or
reconcile them before closure or archival. Terminal archival keeps logical note
ordinals; ID-changing move/migrate refuse tasks carrying `retention operation:`,
`retention resolution:`, or JSON `retention checkpoint:` envelopes or protected
retention artifacts (including `multipart:` declarations and members). Rename may
preserve them through verified Git-anchored retention lineage after
complete/reconciled terminal proof. Never detach protected retained request,
manifest (logical `retained-manifest-*.json`, `.catalog.json`, or `.part-NNNN`) or
checkpoint artifacts, or forge machine operation/checkpoint notes through
`tasks note`.

### Record commits

Prefix and records commit-lock waits print stderr notices after 2 seconds and
then at most every 30 seconds, identifying the scope, known records location and
lock path. Linux holder PIDs are advisory `/proc/locks` snapshots, followed by the
holder's command (`cmd=`), the deepest single-chain descendant it is running
(`running=`, the phase, such as a pre-commit check) and the count of blocked
writers including this one (`waiters=`; not a queue position, since flock is not
FIFO). Unavailable observations grant no permission to steal a lock or kill its holder. One acquired
line follows a displayed wait notice. Diagnostic failure never enters JSON
warnings or blocks publication. Prefix locks still span the operation, including
payload inspection, so same-prefix writers remain serialized.

Set `[git] commit = true` in `tasks/.config.toml` to opt in; absent or false keeps manual commits.
Each write commits the records and attachments it wrote, plus whatever the repository's own pre-commit hook stages, once per git working tree. Staging another git process makes while the commit runs can land in it.
Configuration changes (`init`, `retire`, `unretire`) are not committed automatically; commit `tasks/.config.toml` with `tasks commit tasks/.config.toml -m "chore(tasks): update config"`. `init --records` warns when it left such a config uncommitted.
`commit_unavailable:` means git is missing or the root is outside git.
`commit_deferred:` means staged changes, detached HEAD, an in-progress git operation, or a newly linked records document absent from the git index prevented the commit; clear the cause first (for an uncommitted linked document, run the named combined `tasks commit <id> <doc-path> -m "<msg>"`, or commit the document first and then `tasks commit <id>`).
`commit_failed:` means a git operation or hook failed; resolve the cause, using [Record-commit recovery routes](#record-commit-recovery-routes) above for a refusing hook.
A successful write still exits 0 when its commit is skipped or fails; read its warnings.
`cleanup needs attention:` means cleanup failed or the index could not be checked; inspect the named paths and index before retrying.
`tasks commit [--project <p>] [<id|path>...] [-m <msg>]` commits under the repository's `.commit-<common_hex>.lock` regardless of `[git] commit` and exits 1 when it cannot commit:
- `tasks commit <id>...` commits only the named tasks (`tasks/<id>.md` and `tasks/files/<id>/`) with default message `chore(tasks): commit <ids>` (or `-m <msg>`); use it after a `commit_deferred:` or `commit_failed:` warning so unrelated uncommitted tasks in the same project are not swept in.
- `tasks commit <path>... -m "<msg>"` (or combined `tasks commit <id>... <path>... -m "<msg>"`) commits records-relative working documents (such as `docs/specs/<name>.md`, `docs/plans/<name>.md`, or `docs/notes/<name>.md`, or an absolute path under `records`) under the same repository lock; `-m <msg>` is required whenever any path target is given. Commit a new records document before linking it with `--spec`, `--plan`, or an `input`/`context` `--ref`, or commit both together with `tasks commit <id>... <path>... -m "<msg>"` (automatic record commits defer rather than committing a record whose newly linked document is absent from the index). Prefer `tasks commit <path>... -m "<msg>"` over raw `git -C <records> add`/`commit` in shared records repositories so document commits serialize cleanly with concurrent `tasks` writes.
- `tasks commit` with no targets sweeps every uncommitted file under `tasks/` into one commit.
- After a rename, use `tasks commit --project <new>` with no targets: its completed receipt verifies and commits only the owned source/target paths, including detached directory deletions. A failed verification or commit retains the receipt for retry. A retired project's completed rename permits this receipt commit; ordinary task writes remain blocked. A handoff commits the predecessor config too when it shares the records Git repository; for separate repositories follow the warning's explicit predecessor config commit command.

### Blob attachment tier

Projects configured with `[attachments] store = "<store-id>"` route regular files and
named stdin above `[attachments] max_bytes` into a host-bound `[blob_stores.<id>]`
content-addressed blob store (`cache_dir`, `remote`, `quota_remote`, positive
`reserve_bytes` for uploads). On publication failure after local staging, retry from
the reported cache path (`tasks attach <id> <cache-path> --name <name>`) to verify in
place with zero additional staging or rclone temp-dir spooling. `show`, `next`, `list`,
and `check` stay local and metadata-only (`blobs[].cached`); `export` and `doc` fetch
and verify on demand (`doc --no-fetch` fails on a cold cache). Maintenance commands:
`tasks blob check <id> <name>` (explicit remote probe; exits 1 on `missing`/`unknown`/`corrupt`),
`tasks blob repair <id> <name>` (preserves suspect bytes in quarantine),
`tasks blob prune <store> <sha256> [--abandon]`, `tasks blob gc <store>` (read-only
candidate report; remote is append-only through `tasks`), and
`tasks blob migrate <id> <name> --at <commit>`. Promoting retained evidence is opt-in:
verify the retained source, attach, confirm committed pointer and independent export,
then seek separate authorization before releasing retained custody.

### Lifecycle provenance

Lifecycle notes carry native harness provenance; see the [lifecycle contract](../../docs/task-model.md#references-and-notes)
for fields, source selection, and marker limits. Every host reading stamped records
needs a current `tasks`. Do not set `TASKS_SESSION` merely for obs.
Use `tasks note <id> "<text>" --stamp` for gate notes.

### Task operations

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

- Titles: file a concise title of 2-5 words, at most 48 display cells, naming the outcome,
  and a one-line `--tldr "<what it is about>"` (at most 160 cells). When a longer sentence
  is the natural title (a paste line, a report), make it `--long-title` and shorten the
  title. When shortening an existing title with `edit --title`, pass the old sentence as
  `--long-title` so sourced add and feedback recurrence still match it. Lanes and
  top-level goals show their title as a heading in pretty views; that is output, not a
  contract to write for.
- An unscoped thought: `tasks add "<title>" --status idea -b "<why>"`. Ideas never appear in `ready`.
- A thought to revisit later: `tasks add "<title>" --status idea --defer 60d` (or a date,
  `--defer 2026-11-10`); every status change clears the date, so scope it with
  `edit --status todo` first and defer it in a second command when both are wanted.
- Deliberate idea review: `/scope [<id>... | --tag <tag>] [--project <prefix>]`. The same
  skill re-scopes a `todo` or `blocked` task named by id: re-check its premises, then narrow it.
- Not now, but kept: `tasks shelve <id> "<what would bring it back>" --defer 30d [--wake-on <id>]...`.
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
  `sample` and `prime`'s roadmap/ready sections exclude them. Parks remain visible for cleanup.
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
- A growing task record: `tasks check --growth` reports active bytes and complete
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
- Attach screenshots or files with `tasks attach <id> <path>...`. Use `--caption`
  for text shared by all file ledger entries and repeat `--note "<text>"` for
  notes to append in the same write. Caller notes follow the ledger entries
  and any multipart declaration in the order given. They follow `note --stdin`
  single-line rules. Add `--stamp` to stamp just the caller notes. An invalid
  note or a name the ledger already records as attached refuses the whole batch.
  `--name`, stdin `-` and `--clipboard` require one source. JSON returns
  `files: [{name, path, bytes}, ...]`. Read each file at the path in
  `tasks show <id>`. Remove a file with `tasks detach <id> <name> "<why>"`.
  Keep file writes under `tasks attach` so `tasks check` can verify the ledger.
  Feedback takes no attachments.
  After a process interruption, run `tasks show <id>` on the same host. If the
  batch is absent, retry it. If the batch landed, retrying refuses the recorded
  name with `attachment_exists`. Verify the exact committed record and payload
  bytes when publication matters. For a batch present only in the working tree,
  resolve the publication failure and use `tasks commit <id>`.
  An unrecorded file from an older writer can still be adopted by attaching the
  same name with identical bytes. Resolve differing bytes or unsafe storage
  explicitly before retrying.
- Oversized text evidence: `tasks attach <id> <path> --multipart`, or pipe the
  whole document into `tasks attach <id> - --name <name> --multipart`. This accepts
  one UTF-8 source, preserves exact bytes and validates `.json` syntax; clipboard,
  binary content and compression are excluded. The logical name is at most 115
  bytes. Parts `<name>.part-0001` … and `<name>.catalog.json` each obey the ordinary
  per-file cap. Defaults admit one logical artifact up to 16 MiB and 16 parts;
  `[attachments] multipart_max_bytes = 0` stops admissions. Limits bound one
  artifact, not cumulative history. Absent `multipart_validators` refuses
  admission; `[]` explicitly declares no extra whole-document gates. Domain/schema
  validation requires configured `{ match = "<glob>", command = [...] }` gates.
  They receive the whole document on stdin at the records Git top level (records
  directory outside Git), substitute only `{name}`, and run with a temporary
  HOME and only PATH, HOME, LANG and TASKS_ATTACHMENT_NAME, a 120-second timeout
  and bounded captured output. Validator containment covers owned descendants,
  not service-manager or IPC launches outside that tree. Uncertain cleanup stops
  subsequent validators as unavailable. Executable selection is fixed before
  launch: a broken earlier PATH entry requires fixing/removing it or configuring
  an explicit valid path, never falling through to a later executable.
  Read `publication.state`: `published` binds successful reconstruction and current
  validation to `publication.commit`; `local` carries `cause` and `next` even on
  exit 0. Resolve that cause, commit as needed, and verify the exact resulting
  commit before relying on portable evidence. `show`/`next` expose logical
  `multipart` entries and member files marked `member_of`. Use `files:<name>` to
  reference the whole artifact and export it to read it; a member is not a valid
  task document reference and no whole-file storage path exists.
  `tasks export <id> <name> --at <commit> -o <dest>` recovers exact bytes from one
  commit, including archived ledger notes; omit `--at` for the working tree or use
  `-o -` for byte-exact stdout. Recovery ignores current validators and admission
  limits but enforces integrity and fixed ceilings of 256 MiB / 256 parts.
  `--verify` writes no file and reports `current_runtime` validation with config
  and program identity, not historical schema validation; inspect the verdict.
  Detach the logical name to remove the whole set; individual members refuse.
  After interruption, retry that logical detach and follow `publication.next`.
  Names stay reserved until committed removal and local cleanup succeed.
  `published` with `reuse: "blocked"` proves the removal commit but still requires
  local recovery, for example when a hook recreated old-owned members. Later
  legitimate ordinary ownership is preserved. Rollout order: upgrade every reader
  binary, commit reviewed multipart config keys, then attach; older parsers reject
  the keys. Install the merged CLI before activating its shared skill/config.
- A checker needing an exact local attachment verdict uses
  `tasks -C <project> attachments tasks/files/<id>/<name>...` (1–128 unique paths).
  The query finishes any interrupted local attach for a requested owner before
  taking the snapshot. Otherwise it only reads the explicit project's local
  configuration, requested owners and entries, without registry or provider lookup.
  JSON version 1 binds eligible rows to configuration/record/file SHA-256; negative
  rows carry audit problems and no record/file digests. Exit 0 includes negative
  verdicts; invalid input, unreadable/malformed state and observed read instability
  fail with a typed error and no usable response. It returns no payload or task text.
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
- Curating the corpus: the `curate` skill, shipped beside this one, as a sampled pass
  (`/curate`: random open tasks, one bounded maintenance pass each) or a whole-project
  sweep (`/curate --all`). Either may close stale and duplicate tasks. Never part of
  the session protocol.

## Prefix renames and recovery

`tasks rename <old> <new>` renames a prefix; retired names resolve while registered.
Read [rename and recovery](../../docs/project-operations.md#prefix-rename-and-adoption) and `tasks rename --help`
before using it. Never rewrite a dependency's prefix with `--on` then `--rm`:
the names identify the same task, so that removes the dependency.

Tools map ids and paths through renames and moves with
`tasks resolve <id|prefix|path>...` (or `--stdin`), never by parsing `projects.toml`
by hand. Before moving a checkout, run `tasks init --prefix <p> --force` there
on every host while the old root and storage still exist, so storage is recorded.
For a detached project, use `tasks init --prefix <p> --records <records-root> --force`
instead, preserving its records pairing. After the move, run that same command in the
new checkout on each host: the first rewrites the synced `[checkout] path`, the others
re-point their registries.

Adopt a rename already synced from another host with `tasks rename <old> <new> --adopt`
before starting work there. For a detached project, rename moves
`<records-root>/<old>` to `<records-root>/<new>` and updates the registry pairing;
commit it with `tasks commit --project <new>` using the completed receipt.
On the second host, `--adopt` pairs the directory already renamed by sync.
With retained history, upgrade every participating reader before creating lineage
config and keep one coordinated writer through rename/commit/adoption. Source
config, task histories and protected evidence (including multipart manifest
declarations and members) must be committed/verified; pending or uncertain
retention operations, malformed operation/checkpoint/`retention resolution:`
envelopes and unsupported item versions still block rename, while malformed plain
`retained:` item notes carry over unchanged. Rerun an interrupted rename
using its frozen inventory; never rewrite old requests/checkpoints, detach protected
artifacts or recreate an edge from today's HEAD. Hook-time check validates the
source at its pinned commit and destination from the live configuration. Current
operations use current IDs; unchanged old completed requests replay only dated
results through verified lineage. Generated single-file and multipart
task-attachment manifests resolve at the moved attachment path; payload paths and
external manual manifests stay literal.
Rehearsals must isolate both `XDG_CONFIG_HOME` and
`XDG_STATE_HOME` so no live registry or park is touched. `git checkout .` alone is
not an undo; follow the [manual rollback procedure](../../docs/project-operations.md#prefix-rollback).

To reclaim a retired predecessor's prefix, first rename the retired project
`<pred> -> <pred1>` and commit its receipt, then rename its live successor
`<succ> -> <pred>` and commit that receipt. Use `--explain` before Step 2. The
predecessor must be reachable, settled and committed, with disjoint task suffixes;
keep retired provenance and task records intact. If its retired successor names
an older alias of a successor renamed again before handoff, the operation refuses:
only the immediate former successor prefix is shared with fresh hosts. Existing
hosts adopt Step 1 before Step 2, including when both changes arrive in one sync. Fresh hosts register the
two final projects in either order: init imports required `[predecessor]` fields
`prefix`, `successor_alias` and `suffixes`, installing the former successor alias.
A conflicting alias, live key, group or predecessor owner refuses without mutation.
Missing host aliases are diagnosed by `check` and repaired with `init --force`
(include `--records <records-root>` for detached storage); conflicting ownership
is never stolen. Literal `<pred>-<old-suffix>` routes to `<pred1>`, while alias
`<succ>-<old-suffix>` and bare old suffixes remain not found in the new project.
Further renames of either handoff participant refuse under the single-handoff
limit. A retired rename also requires its declared successor registered and
reachable so shared configuration can establish whether the bound applies.
`unretire` enforces the same bound for retired projects, preserving the shared
successor evidence. Ordinary pre-handoff unretire remains available. See the [two-step handoff](../../docs/project-operations.md#reclaiming-a-retired-predecessors-prefix).

## Retiring a project

A project that is over declares it. With a successor, migrate the open work in one list:
`tasks migrate --to <succ> --draft <file>` writes an entry per open task. Fill every
decision yourself: `carry`, `drop` or `close` with a `reason`, plus the keys a refusal
asks for (`parent`, `rm_depends`, `release`, `links = "drop"`, `body`). Run
`tasks migrate <file> --explain --pretty` until it has no refusals and show it to the
user, who checks it. Commit the list in the source records (recommended
`docs/notes/<date>-<prefix>-succession.toml`), run `tasks migrate <file>`, then
`tasks retire --successor <succ> --reason "<one line>"`. Rerun the same `tasks migrate <file>`
after any interruption: while pending, both projects are frozen except the exact repair
commands a refusal names, and the run is forward-only (no rollback). The freeze holds only
on the host running it, so keep other hosts from writing to either project until the run
completes and its records have synced. If the journal is lost mid-run, the refusal names
what is unfinished; follow [journal-less successor recovery](../../docs/project-operations.md#journal-less-successor-recovery).
A journal lost right after attachments were copied, before any record was written, reruns
as fresh; `tasks check` then reports the first run's copies as `attachment_orphan`: detach
or remove them. Without a successor, settle each task (close or drop it, or move one with
`tasks move <id> --to <prefix>`; re-file with `--source <old id>` when it should change), then
`tasks retire --reason "<one line>"`
in its registered checkout. Ordinary task writes are refused afterwards with
`retired_project` from every checkout; lifecycle rename/adoption, verified completed
rename-receipt commits and explicit config commits remain available. `unretire`
removes ordinary retirement subject to the handoff bound above.
Its ids keep resolving, `--all-projects` and `--group` reads leave it out, and `--project` reads warn. The project lifecycle
runbook in ops has the whole procedure.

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

### Record gates as prerequisites

A gate is a wait on an event (a readout, a landing, a release) or on an approval. The
tree, `blockers` and the frontier can only show it if it is recorded as a dependency
on a record. Prose in a note or body, or a date chosen to fall after the event, does
not count:

- **Defer only for calendar waits.** Use `--defer` when the date itself is the
  condition. A step that waits on an event or an approval depends on a record that
  stands for it: a gate task that closes when the event happens, a reassessment task,
  or a gate task carrying a revision-pinned `approval` decision. A date chosen to
  follow an event stays put when the event moves or a ruling releases the wait, and
  nothing re-examines it. A shelf is the exception for an outside event that no record
  stands for and none is worth filing: its prose condition holds the wait, and its
  required date is a review checkpoint, not a forecast of the event.
- **A reassessment is a prerequisite of what it gates.** A task that decides whether
  a gate still holds is a dependency of each step it gates (`tasks dep <step> --on
  <reassessment>`), not a sibling. Then `blockers` and the frontier show the
  reassessment as the root instead of the steps it holds, and closing it releases them.
- **Approvals hold through a gate task.** An open approval decision holds only
  `curate` on its own task: pickup stays available and no other record is held. Until
  the tracker ships named execution holds, put the approval on a gate task, keep that
  task open, make each affected step depend on it, and park it on the user:

      tasks add "Approve <artifact> revision" --process direct -b "<what the approval releases>"
      tasks dep <step> --on <gate>
      tasks start <gate>
      tasks park <gate> "On answer: reassess the gate; close it if the approval stands" --waiting-on user --reason approval --decision-kind approval --decision-origin workflow --decision-text "<what is asked>" --artifact-path <relpath> --artifact-sha256 <hex64>

  Each step's pickup is held by `dependency_open` on the gate until the gate closes.
  The gate leaves `ready` on every host because `start` made it `doing`. The decision,
  not the status, says why it waits. On the parking host, the park also shows it in
  `blockers` as a root with attention `user`. Never re-park the gate with the inline
  decision flags, which opens a second approval; link the open one with `--decision
  <uuid>`. Answering or withdrawing the decision hands the park to the agent. The answer does not close the gate. It is the evidence for
  reassessing it: close the gate when the approval stands, or, for a decline or a
  replacement revision, decide what each step now waits on and record that.
- **Moving a gate updates every record it holds.** A ruling or event change that
  moves, releases or narrows a gate updates every record it holds in the same session,
  or files the task that will and makes the held records depend on it. With gate
  records this is one edit to the gate; `tasks show <gate> --all-projects` lists what
  depends on it. A date left over from an event, found with `tasks search "<event>"
  --all-projects`, is re-evaluated one record at a time. Replace it with a dependency
  on the gate, or clear it when the ruling released the wait. Shifting every such date
  by the same offset is not a re-evaluation. Name the ruling in a note on each record
  changed.

## Task references

When filing or scoping, put documents the work cites in repeatable `--ref` entries
on `tasks add` or `tasks edit`. Cite their handles in the body as `[ref:<handle>]`,
saying why each matters; the handle keeps prose valid when the document moves.
When quoting citation syntax rather than citing a document, put it in backticks.

An entry has this form (no leading `- ` in the flag argument):

    <handle> (<relation>[, required][, kind=<kind>]): <reference>[ — <description>]

Handles use lowercase letters, digits and hyphens, start with a letter, and are at
most 32 characters. Relations are `context` (background), `input` (consumed by the
work), or `output` (produced by it). Mark `required` only what must be read first,
and place those entries in reading order. Declare the outputs the task will produce;
an output need not exist when filed. `required` is a reading obligation, not what
makes an output subject to the completion gate.

For example, add these flags to the task-filing command and cite `[ref:brief]` in
the body when explaining which question the report must answer:

    --ref 'brief (input, required, kind=brief): docs/notes/topic-brief.md — question and constraints'
    --ref 'report (output, kind=report): docs/notes/topic-report.md — findings and recommendation'

Use one required output handle for a document the task reads and revises in place:

    --ref 'guide (output, required, kind=runbook): docs/runbooks/recovery.md — read the current procedure and revise the recovery steps'

On pickup, read the existing version in the required inventory order, then
revise that same target. A required output can legitimately be pending when new.
Use `output` alone for a new document unless its current version should be read
whenever present. If a known document unexpectedly shows as pending, check the
reference spelling and location before starting. The completion gate checks
presence. Reading and revising the current version are task obligations.

References accept normalized records-relative file or directory paths (no trailing
slash), `files:<name>` for an attachment, or an external `<scheme>:<rest>`.
Quote the reference inside the entry when it contains whitespace, a double quote
or a backslash; inside those double quotes only `\"` and `\\` are escapes.
Cross-project `@` references are not supported. Local `context` and `input` targets
must exist when added or changed.

For execution reports, follow [Artifact placement and retention](#artifact-placement-and-retention)
when choosing a target.

A named reference navigates to current content; it does not pin historical bytes.
For a review or checkpoint, separately pin the records repository, commit, path
and byte hash, or the attachment's task, exact name and byte hash. Preserve those
versions; a missing or mismatched historical artifact is a recovery failure, not
permission to substitute today's file. See [Artifact placement and retention](#artifact-placement-and-retention).

Kind is a descriptive free label; it changes no behavior. `manifest` and `receipt`
need no CLI change and grant no validation or publication exemption. Suggested vocabulary:
`brief`, `spec`, `plan`, `report` (findings, probes, spikes, diagnoses, audits, runs),
`review`, `ledger`, `handoff`, `retro`, `runbook`, `guide`, `decision`, and artifacts
`dataset`, `image`, `log`, `trace`, `transcript`.

On pickup, `tasks show <id>` presents the document inventory, including required
rows in reading order. `tasks doc <id> <handle>` reads a text reference; directories
and binary files refuse as `ref_not_text` and name the path to inspect instead.
External reads use the configured document provider; `--no-fetch` prevents fetching.
Before moving a document, run `tasks list --ref <stored reference>` to find its tasks
by exact reference, then update each entry with `tasks edit <id> --ref '<entry>'`.
An existing handle is replaced in place; a new handle is appended. `search` searches
the body, not the entries.

A fresh completion refuses with `ref_output_missing` if any local or attachment
output is absent, whether or not it is `required`; `--force` does not bypass it.
Produce the output or explicitly withdraw it with `tasks edit <id> --rm-ref <handle>`.
If the body cites that handle, replace the body in the same edit to remove or rewrite
its citations. `--no-refs` clears all entries with the same citation safeguard.
External outputs are not checked.

## Document links and reads

`--spec` and `--plan` accept local paths/bare names or a host-configured external
reference `<scheme>:<opaque remainder>`. Successful changed-link writes store the
provider's canonical reference. Unrelated edits preserve existing external links
without fetching; changing the plan or step requires step verification.
Keep local links such as `--spec docs/specs/<name>.md`,
`--plan docs/plans/<name>.md`, and `--ref` paths relative to the project's `records`
directory; it already includes the prefix. Write new specs, plans, briefs and handoffs
in the destination the project's profile and instructions name. Under the records
root that is `<records-root>/<prefix>/docs/`, committed in the records repository
before linking with `--spec`, `--plan`, or an `input`/`context` `--ref` (or
committed together with the linking record via `tasks commit <id> <doc-path> -m "<msg>"`;
automatic record commits defer with `commit_deferred:` while a newly linked
records document is absent from the git index).
For detached projects, local document reads try `records`, then the invoking code
worktree, then the code main checkout, so retained reference documents still resolve.
Use `tasks doc <id> --plan` or `--spec` to read the selected body through the same
resolver, including linked projects and worktree/main-checkout fallback.
Use `tasks list --plan <stored reference> --status done` to find completed steps
across parents; list/search compare the stored value exactly and never fetch.
`tasks docs [--kind spec|plan|brief|handoff|note]... [--search "<phrase>"]` lists the
project's working documents (its spec and plan directories and `docs/notes`, under
`records`) with every task that links each one; `--all-projects` widens it. Use it to
find a moved spec or brief before filing a new one.

`show` and `next` warn and omit `step_found` for an unavailable open external
plan; absence means unknown, not a missing heading. No step means no external
fetch. A read that must never run a provider command passes `--no-fetch` to
`show`, `next` or `doc`: `step_found` is then omitted for any external plan, and
`doc` fails an external link as `doc_not_found`; local documents still read. `check` prioritizes stepped open plans within a shared five-second budget
and reports unfinished references once as `doc_unchecked`. Local missing files
and steps remain errors; malformed host configuration remains fatal. See the
[external document contract](../../docs/documents.md#external-providers) for
fetch configuration, limits and binary-before-config rollout order.

## With superpowers

- **brainstorming**, when selected by planned process, runs against an existing task
  and attaches with `tasks edit <id> --spec <topic>`; deliverables become children with
  `--parent <id> --spec <topic>`. When a scope brief files a design task,
  brainstorming attaches there and finishes its draft design.
- **writing-plans** attaches with `tasks edit <id> --plan <topic>` and adds one child
  per `### Task N:` heading:

      tasks add "<title>" --parent <id> --plan <topic> --step "Task N: <title>" --complexity <level> --process <value>

  Choose both fields explicitly on every step child. Use `--process direct` when
  the reviewed plan settles the work; a child that still needs design is planned.
  A plan is evidence for a lower complexity rating, not a guarantee; `check` warns
  on an open step without a rating and a doing record without process.
  `tasks check` warns on any heading left without a task; a moved tombstone neither
  draws that warning for its plan nor covers a heading.
- **executing-plans / subagent-driven-development**: `tasks start` a step before implementing, `tasks done` when its commit lands.
- Plan headings are the drift contract: renaming or removing a heading under an open task fails `tasks check`. Update the task in the same change.

## Feedback

A report about a project's tooling goes to the project that owns it, from any checkout or
from outside every project, in one command:

    tasks feedback --project <owner> "<one line about the tool>" --category <friction|gap|idea|positive> [-b "<command, error kind, what you expected>"]

File it at the moment it happens: the tool got in the way (`friction`), could not do
something you needed (`gap`), gave you an idea (`idea`), or worked notably well
(`positive`). `--project` is required and names any registered, reachable, unretired
project (every such project accepts feedback by default). Your agent instructions may
say when to report and list the shared-tooling owners and their scopes. The report lands as an
`idea` in the owner's registered checkout (committed there when the owner sets
`[git] commit`), tagged `feedback`, the category,
and `from:<your prefix>` (`from:unregistered` outside every project; a linked checkout
reports its project's prefix). Describe the tool, not the project: no repository names, file
paths, people, or project content. Pass `--origin` and `--origin-session` as for `add`
(**Task operations**): a report that relays only the user's words is `user` even when
you filed it unprompted, and `mixed` only when you also added an ask of your own. Do not
manually commit in the owner's repository and do not triage your own report. If `ambiguous` comes
back, rerun with `--recur <id>` to join the listed entry or `--new` to insist. `--body`
detail is kept verbatim on a new entry; recurrence appends it as a single-line note, so
on recurrence it must be one line. Keep the
returned id in a note if the outcome matters to your task; `tasks show <id>` works from
any registered project.

### In a project that accepts feedback

Every registered, reachable, unretired project accepts feedback by default. An optional
`[feedback]` table with a one-line `scope` in `tasks/.config.toml` declares the shared
tooling the project owns for routing:

    [feedback]
    scope = "<what this project owns, for someone deciding where a report goes>"

Ideas tagged `feedback` with no triage note are unreviewed reports: read each, and redact
anything that describes a project rather than the tool with `tasks edit` (history keeps
the original). Ideas tagged `feedback` are the triage queue; scope, drop, or promote them like any other idea and
record the outcome in a note. Drop a misfiled report with a note naming the owner it
belongs to. `check` holds `feedback`, the categories, and any `from:<prefix>` or
`from:unregistered` as defined
on feedback records in every project, whatever the tag dictionary says.
