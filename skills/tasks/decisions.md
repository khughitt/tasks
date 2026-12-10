# tasks: human decisions and gates

Part of the [tasks skill](SKILL.md). Read this file when you open, answer, withdraw or list a named human decision (including inline with `park --decision-kind`), read `show`'s `actions` array, or record a wait on an event or approval instead of a `--defer` date.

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
