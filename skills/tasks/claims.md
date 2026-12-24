# tasks: claims, halts, needs and handoffs

Part of the [tasks skill](SKILL.md). Read this file when `start`, `note`, `park` or `done` refuses (`claimed`, `stale_copy`, `task_not_found`, `need_held`, a halt), a session hook denies, you set `TASKS_SESSION`, declare a `--need`, use `--claim-fence-v1`, or hand work between a worker and its controller.

## Claims and refusals

A supervised writer using `--claim-fence-v1` follows the descriptor, source
binding and publication contract in the project's `docs/ownership.md`.

`tasks start --force <id>` deliberately takes over another session's claim and records it;
do not treat it as an ordinary retry. When a harness continues your own conversation under
a new native session id (a Claude Code `/background` hand-off or `--resume` copy, or Codex
`/new`, `/resume` or `/fork` in one process), your earlier live claim reads as foreign (`park`
and `done` refuse with `claimed`). Once you confirm the claim's session is the one your own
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
park's `--reason` (step 5 of the session protocol in SKILL.md) is a fixed choice from its own vocabulary.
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

## Needs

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

## Codex root sessions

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
