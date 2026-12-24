# Work ownership

Type: protocol; document types 1.
The claim/park protocol is currently unversioned; its optional relay input is the
schema-1 result of `relay whoami --json`. This defines ownership across worktrees and links the
[task model](task-model.md) and [project recovery guide](project-operations.md).

## Participants and state

The operator/session chooses work, the CLI validates it under a per-project
mutation lock, and the host-local claim store shares ownership across worktrees.
Relay optionally supplies concrete harness process identity. Git records keep
advisory `owner` and lifecycle notes; claims, parks and complexity escalations
live outside git under `$XDG_STATE_HOME/tasks` or `$HOME/.local/state/tasks`.
These stores are local to one host and are not a distributed lock.

`tasks show <id>`, `tasks claims` and `tasks prime` expose current claims and
continuations. A claim names its session, owner, host, worktree, started/seen
stamps, and any PID/start/boot/PID-view/root evidence. A root association is
descriptive; it grants no authority over a worker's claim.

## Acquire, refresh and release

`tasks start <id>` acquires/resumes a claim, records doing/owner and a started or
resumed note, and clears that host's park. Repeated starts by the owner refresh
the claim. Guarded operations — lifecycle and status transitions (`start`, `done`,
`drop`, `park`, `block`, `unblock`, `shelve`, `unshelve`, `edit --status`), `edit`s
that change `needs` or open `$EDITOR` / `--editor`, `archive-notes --expect`, and
`retained` lifecycle writes (`checkpoint`, `transfer`, `reconcile`) — refuse a
live or unverifiable foreign claim with `claimed`. Append-style and ordinary
metadata writes (`note`, `attach`, `detach`, `dep`, and flag-based `edit`s that do
not touch `status` or `needs`) enforce `stale_copy` and record-write guards
without entering the foreign-claim refusal guard: they prune dead claims and
refresh or follow a live claim only when the caller already owns it, never making
a foreign session the owner. Claim and record writes can fail separately: inspect
the named landed paths before retrying.

A supervised Linux writer can discover the v1 handoff in `tasks start --help`.
It sends `tasks start <id> --claim-fence-v1 '<JSON>'` with the already exclusively
flocked regular file on descriptor 3. The JSON fields are strings: `task` (full
id), `session` (exact `TASKS_SESSION`), `record` (canonical task file path),
`before_sha256` (lowercase SHA-256 of the file bytes), and `dev` and `ino`
(decimal lock device and inode). It cannot override a halt or force a takeover.
Tasks sets close-on-exec before any helper, checks the source under the mutation
lock, and retains its descriptor through synchronous publication or rollback.
Closing the process releases its copy. A Git process already publishing can
outlive a killed Tasks writer.

JSON success adds `claim_fence_v1` with the original `binding` and an `outcome`.
A warning-free, verified commit of this record yields `committed` and its full
`commit` id. A deferred, failed or unidentified commit, or a warning, yields
`unknown`. An absent result is also uncertain. `claim_fence_refused` identifies
a rejected handoff before claim mutation. Manual starts retain their usual JSON.

Live or unverifiable foreign claims block work. `ready`, `next` and `prime` omit
held choices and explain why. Exclusive needs held by a claim also block other
sessions' picks, and a lane whose own record is blocked pauses its subtree. A claim
reserves the exclusive needs declared by that task's project; names share one
namespace across registered projects on the host. An open halt in the registered
checkout blocks lower-priority starts across worktrees. An explicit
`start --force --reason "<why>"` records an override; it does not prove the
displaced process stopped or make an unsafe action safe.

The [session hook subscribers](hooks.md) report held claims at Stop and registered
halts at SessionStart without changing claims or task records. Their replies carry
recovery guidance; native route qualification and activation remain separate.

The owner uses `done`, `drop`, `shelve` or `park` to release. The first three also
clear this host's park and escalation, so none needs a park afterwards; `park`
refuses a shelved task.

Parking does not change task status. Its required next step is an action, with
`--waiting-on user|agent` and optional fixed-list reason: review, decision, approval, environment, dependency,
session, capability or quiet. Parking `--waiting-on user` with `--reason review`,
`decision`, or `approval` requires linking an open named decision (`--decision
<uuid>`) or opening one inline (`--decision-kind`, `--decision-origin`,
`--decision-text`, plus artifact pin flags for `approval` or pinned `review`);
the store records `decision_id` on the park entry. When that linked decision is
answered or withdrawn on an open task, the answering host hands the park off to
`waiting_on: agent` with the identical `next_step` and clears `decision_id`;
other hosts derive and lazily repair the same handoff on read under lock without
overwriting a newer park linked to a different decision. An accepted `drop`
clears local claims and parks. Existing pre-Stage-B unlinked user request parks
continue to appear in `list --pending` and drain normally on `start`/`done`.

Parking with `--reason dependency` validates live wait bindings before any record or
claim-store write: every direct `depends` edge must resolve, at least one direct edge
must be open unless `--waiting-on agent` supplies `--on-decision <task>:<uuid>`
targeting an open named decision on an open foreign task (normalized through aliases
and stored on the park entry as `awaited_decision = { task, decision }`), and open
dependency edges must not form a cycle returning to the parked task. Refusals leave
prior parks, claims, notes, and `related` links untouched. Accepted dependency parks
record open direct prerequisites (`; open deps: ...`) and any watched decision
(`; on decision <task>:<uuid>`) in the stamped stop note; re-parking without
`--on-decision` clears `awaited_decision`. Read commands (`prime`, `list --parked`,
`ready`, `next`, `lanes`, `show`, `list --actions`, `search --actions`, `tree --deps --frontier`)
reconcile dependency waits host-locally and strictly read-only from the parked task's
recorded checkout authority and registered foreign authorities (existing same-task
linked user-park repair stays isolated to `decision_id`). An open or unknown
`awaited_decision` holds agent pickers (`ready`, `next`, `lanes`) and surfaces as
`park_wait` in action `reasons`; non-dependency parks omit `wait` unless open edges
form a cycle returning to the parked task.

A capability park can escalate complexity. A quiet
park requires `--minutes`, or a `--declaration` file that states them (see
[quiet jobs](quiet-jobs.md)), and declares the conditions its queued run needs with
repeatable `--require` (valid only with `--reason quiet`): `idle`, `unattended` or
`user-present`, `tty`, `tty-preferred` or `wayland`, `records-exclusive`,
`sessions-idle[=all|<harness>,...]`, `sessions-exited[=all|<harness>,...]`,
`stop-service=<name>,...` and `host=current|all|<name>`. Without `--require` the run
needs an idle host and no person; with any, each axis not named takes its neutral value
(no `idle`). Conflicting tokens (two displays, two presences, a harness both exited and
idle) are refused. The park's `--waiting-on` and the presence condition are separate:
`user` keeps daytime pickers from taking the work, while `user-present` says a person
must run it. The store keeps the result as `conditions` (parks written with the earlier
`needs idle|headless` are read as `idle` and `idle` plus `tty`, and rewritten that way).
`tasks quiet` reports those resume recipes and filters them with `--overnight`,
`--require`, `--host`, `--stale` and `--valid-only`.

For an exact quiet pin on local main, use
`--pin [PROJECT:]refs/heads/main@COMMIT+hold=TASK-ID`. Use this only if a
snapshot or watched paths cannot meet the job's needs. Agree on the target,
owner, reason and release point. In that registered project with detached
records, create a separate task tagged `merge-hold`, related to the run,
and block it. Record the full tip. Each park and re-park checks that the
task is still blocked, tagged and related before changing any record.
Use an unambiguous direct ref for exact quiet pins. Short `main` and
`refs/heads/main` name the same target. The suffix belongs only on that
exact quiet pin. An old exact quiet main park needs re-parking before use.

The target's `prime` and `prime --summary` warn about open holds. The hold
is cooperative. Before landing on local main, require a complete successful
`tasks list --project PREFIX --tag merge-hold --json` with empty tasks and
warnings. Make a blocked landing depend on each hold. The run stays independent
of its own release. Close the hold after the last dependent read or on
cancellation, before landing the job. Other holds still apply.

Capture the full park and checked tips before starting. A claim clears the
park. Check each hold and live tip again on pickup and before each dependent
read. A valid Git result alone cannot detect release.

Any park may carry `--pin [<project>:]<ref>@<commit>[:<path>,...]` pins, recorded as
`pins` with the commit expanded to a full hash. Park refuses a pin whose checkout, commit
or ref cannot be verified or that is already invalidated. Pins are never written back:
every read that emits a park evaluates them on the host that wrote the park and reports
`validity` as `valid`, `invalidated` or `unknown`, with one `checks` entry per pin
(`reason` is one of `other_host`, `repo_unreachable`, `check_failed`, `ref_missing`,
`ref_moved`, `commit_missing`, `history_diverged` or `paths_changed`, and a path-scoped pin
lists its `changed_paths`). The roll-up is `invalidated` if any pin is, else `unknown` if
any is. `validity` is absent when the park has no pins. An invalidated park is skipped by
`next`, `ready` and lanes, reported by `actions` and `frontier` as `park_invalidated`, and
refused by `start` and by `edit --status doing` with `park_invalidated`. `start <id> --force
--reason "<why>"` is the only override: it appends a `park pin override` note to the task,
takes the claim and clears the park. An `unknown` park starts with a warning. A quiet
attempt records:

```text
run: <actual> min (est <n>, <needs>); <phase> <m>, …; passed|failed|refused|hung|aborted[: <cause>]
```

`<needs>` is `headless` when the park required `tty`, otherwise `idle`. Tools that compare
estimates with actuals parse this form, so other conditions stay out of the note.

Parks can outlive a close on another host. Prime warns and names the repeated
close that clears a closed park; a read never silently deletes it. Agent-waiting
parks are visible to every agent, not an exclusive handoff.

## Identity and liveness

Identity resolves as a pair from one level: explicit nonempty `TASKS_SESSION`
with optional `TASKS_SESSION_PID`; enabled relay; native Claude session with
optional CLAUDE_PID; native Codex thread (otherwise session) without a PID;
native agy conversation (`ANTIGRAVITY_CONVERSATION_ID`, stored as `agy:<id>`)
without a PID, only when no Claude or Codex variable is present; then Unix
session id. A missing PID is never borrowed from another level. Codex
commands can be their own short-lived session leaders, so the native Codex level
uses TTL rather than a command PID. Without usable process evidence a claim's
seen stamp remains live for four hours. Session id 0 is refused; set an explicit
session there. `TASKS_OWNER`, git branch, then USER chooses advisory owner.

With `[identity] relay = true`, `tasks` runs `relay whoami --json` (relay 0.4.0 or
newer on PATH, 10 s deadline) at most once per process and adopts its answer: the
registered agent id becomes the claim's session and the agent's Linux process handle
its proof. `outside` (no harness above the caller) leaves the native levels
unchanged. Every other answer refuses acquisition with relay's message and code: no
single session, a Claude daemon or pty host, unreadable ancestry or registry, and a
relay that is missing, too old, late or unusable, under a plain shell too. A host
without `/proc` refuses before asking. relay owns the harness, ancestry and registry
rules; `tasks` keeps no copy for claims.
The explicit session level bypasses relay for recovery and distinguishing agents.
It supplies no native note provenance; see [task model](task-model.md#origin-and-provenance).

Codex workers can share the controller process. Both native Codex values are
validated; a worker row is selected only by its own CODEX_THREAD_ID, with its
root stored separately. An unregistered worker is refused rather than assigned
the controller's row. Nested harnesses are separate sessions.

Exact resolved session equality authorizes continuation. Relay proof can also
continue an existing claim after the registry disappears, using the recorded
host/boot/start evidence and the session boundary and native ids that `relay whoami`
still reports. Without a usable relay, or at a hidden (PID 1) boundary, there is no
proof. For Codex, proof also
requires a valid concrete CODEX_THREAD_ID matching the claim: sibling, absent,
malformed or session-only hints cannot substitute. At an agy boundary, relay
identity and proof-only continuation require a valid `ANTIGRAVITY_CONVERSATION_ID`.
Rows sharing the agy process are selected by it, and a conversation with no row is
refused rather than assigned another conversation's row. A relay newer than 0.6.0
also recognizes pi, whose boundary needs its `PI_SESSION_ID` in the same way. Parentage never authorizes
a foreign claim. A mismatched explicit TASKS_SESSION disables proof fallback.

Parking releases ownership, so the next start is a new acquisition and needs
current registry evidence or an explicit session. Legitimate owners recovering
from missing hints can inspect `show` and use its exact held session. Set a PID
only for a real long-lived process, never for the current CLI invocation. When a
harness continues one conversation under a new native session id (Claude Code
`/background` hand-off or `--resume` copy, or Codex `/new`, `/resume` or
`/fork` in one process), `tasks` receives no verified predecessor lineage and
guarded non-acquisition writes read the earlier claim as foreign. When that
refusal occurs in the claim's recorded worktree, the `claimed` detail appends a
conditional continuation hint (`tasks start --force <id> --reason "continued from <holder>"`
before retrying, redacting `sid:<pid>` holders as `Unix session`); refused
transitions to `doing` (`start` without `--force` and `edit --status doing`) omit
that continuation text. Confirm the claim's session is this conversation's
predecessor before running the forced takeover.

## PID views and takeover

A PID is judged only in the PID namespace view in which it was established.
An unknown, unreadable, or different view makes the claim `unverifiable`: it remains held and
is neither pruned nor stripped of its resource holds. Exported PIDs establish a
view only in the initial namespace; a number inherited into a container cannot
prove its origin. Relay matches also need hooks and tasks to share the PID view.
A nearest harness at PID 1 with no parent produces a namespace diagnosis.
Use the exact TASKS_SESSION without TASKS_SESSION_PID in that situation, or run
with the approved host PID view. A locally gone/zombie/zero PID is not recorded
as fresh proof; the claim uses TTL instead where supported.

An owner release, reboot evidence, or forced start can clear an unverifiable
claim. When the operator knows a foreign holder has stopped,
`tasks release <id> "<why>"` removes its stale/unverifiable claim and records a
single explanatory note without changing status. It refuses a live claim and
refuses this session's own claim (use park/done). Foreign `unverifiable` `claimed`
refusals (including refused `start` without `--force` and `edit --status doing`)
append a conditional `tasks release <id> "<why>"` hint; `live` and caller-owned
claims never suggest `release`, and unresolved relay identity errors take
precedence over `claimed`. In the stale-copy check,
`release` skips the target's non-live claim and, for non-`sid:<pid>` sessions,
that session's other non-live claims in the same worktree. During prefix
adoption use the refusal's exact `release ... --adopting <old>` command for a
foreign claim in the old store.
Do not release a worker based on silence, timeout or a shared PID; establish
worker-specific completion before forced controller takeover.

## Failure and recovery

In a single-authority records deployment, the client connects to the authority
to start the harness. Claim liveness belongs to that harness process. A lost
connection can leave it alive and a write committed. On reconnect, inspect
the exact task and claim on the authority before retrying the write or taking
over. During cutover preserve old claim files as evidence and recreate each
needed park only after its host, worktree, quiet conditions, pin, and decision
link have been revalidated.

`stale_copy` means another checkout has a newer record or conflicting bytes at
the same stamp. A parked worktree with no live or unverifiable foreign claim
offers the `-C` retry. When another session actively works in the newer
checkout, non-note writes withhold `-C` while `tasks note` (excluding feedback
recurrence and equal-stamp conflicts) still names the occupant and appends an
in-place `tasks -C <wt> note ...` alternative. Follow the remedy: wait or merge
conflicting history, or rerun in the named checkout when offered. Do not
overwrite the newer record or change the claim file to bypass the guard. The
comparison is local across known checkouts, not proof that every host has
synced.

Equal stamps with different bytes can result from same-second writes or Git
conflict resolution that retains one side's stamp. A one-sided union of both
histories still refuses while another sibling has different bytes at that stamp.
Coordinate with active owners before changing their checkouts. Resolve the
divergent record through Git, preserving both note histories, required artifacts
and deliberately chosen authoritative frontmatter. Commit the resolution and
integrate identical resolved record bytes into every equal-stamp sibling, then
retry in the intended checkout. Keep the authoritative `updated` stamp; the CLI
advances it on the successful retry. Do not manufacture a newer timestamp or
take over a live claim to bypass the refusal. Ordinary behind-only copies still
use the merge or retry guidance printed by the CLI.

Missing-record discovery has a separate remedy: with a unique stable file,
complete search and unchanged shorthand context, `note` can offer an explicit
append into a known occupied records home. Other occupied writes and every
unknown occupancy offer inspection only. Linked code claims map to the
registered overlay they write to, not all overlay branches. These hints never
route a write or move a claim; explicit retries run normal guards. The older
claim/park missing-record path retains its strict occupied-write remedy.

`claimed`, `need_held`, halt and identity errors retain the held state. Recheck
the named task/session and supply an evidence-based override only when warranted.
Failure to read identity on a read view owns no holds; it does not free them.
Pending move/rename/migration and retired-project guards are independent of claims;
follow [project recovery](project-operations.md), not forced claim edits.

Upgrade every tasks binary that accesses a host's stores, and relay, before enabling
relay identity and PID-view claims. Older binaries can drop proof fields or prune a claim
from the wrong view. Version output includes a build commit when known, but does
not mark uncommitted source changes. Neither local locks nor this protocol offer
cross-host exclusion or power-loss durability guarantees.
