# Quiet job declarations

Type: protocol, data model; document types 1.
This is `quiet-job.v1`: the file that says what a queued job needs, how tasks binds it to
the task record, and the check rows tasks answers about it. Parks, claims and pins are in
[ownership](ownership.md), attachments in [attachments](attachments.md).

## Participants

The preparer writes the file and parks the task with it. tasks validates and binds it, then
answers what the record, the claim store, Git and the declared files show. It never queries
or changes the host's load and never runs a declared command. An operator's tool reads the
rows, answers the rest, and decides what may run.

## Bind a declaration

```sh
tasks park <id> "<next step>" --reason quiet --waiting-on user --declaration job.toml
tasks quiet-check <id>
```

The park refuses a malformed file with every problem named by field, before it writes
anything. Without `--minutes`, the park takes the sum of the phases' `expected_minutes`.
Agent-written limits, and every input or approval that does not hold now, are warnings:
the park stands so that its preparer can repair it.

The binding is an ordinary attachment, `quiet-job-<first 12 hex of its sha256>.toml`, and one
note:

    quiet-job: <attachment name> sha256:<64 lowercase hex>

The latest such note in ledger order is the binding. It is on the record, so `tasks start`
and a later park without `--declaration` keep it, and every host that syncs the records has
it. A changed file is a new attachment and a new digest; the earlier attachment stays. A
caller's note beginning `quiet-job:` is refused with `reserved_note`.

A quiet park with no declaration is allowed and reads as `undeclared`.

## The file

TOML. An unknown field, a missing required one or a wrong type is refused. Minutes are whole
numbers from 1 to 43200. Names are lowercase letters, digits and `-`, at most 40 characters
(20 for a phase). `run`, `count` and `command` are argument lists; no shell is implied.

| Field | Meaning |
| --- | --- |
| `schema` | `"quiet-job.v1"` |
| `task` | The task being parked |
| `cwd` | Absolute directory the job runs in; relative paths in the file start here |
| `revision` | Optional full commit under review. It is recorded, not checked: add a pin input to catch a changed checkout |
| `phase[]` | At least one; see below |
| `input[]` | What must hold: `name`, `when` (`launch`, `resume`, `both`) and exactly one of `pin`, `file` with `sha256`, or `command` |
| `approval[]` | An accepted approval of another document: `decision`, `subject` (repeated from the decision), `fixed[]`, and `attempts` (`allowed`, `used`, `evidence`) |
| `alternative[]` | `name`, `label`, `replaces` (input names), `input[]`, and `run[]` (`phase`, `run`) |
| `needs[]` | `class` and `why`, for something no window supplies: `root`, `person`, `desktop`, `tty`, `spend`, `external-service`, `push`, `publish`, `activate` or `delete` |
| `ask[]` | `name`, `question`, `choice[]` (`name`, `text`, optional `alternative`; at least two) and `recommend`, a choice's name |

A `pin` is `[<project>:]<ref>@<full commit>[:<path>,...]`, read in the checkout that holds
`cwd`. `HEAD@<commit>` catches a changed worktree: a moved `HEAD`, and uncommitted edits to
tracked files, staged or not (`worktree_changed`). With paths, only those count. Any other
ref is compared by commit alone. Name a submodule by its own path: a path below one reads as
`path_in_submodule` (`unknown`), since the checkout's history does not say what changed there.
A declared pin takes no `+hold`; a job that needs a fixed `main` puts that pin on the park.

Never write an approval of the declaration itself into the file. tasks matches it by digest.

| `phase[]` field | Meaning |
| --- | --- |
| `name`, `kind` | `kind` is `shareable` or `exclusive` |
| `after` | Phases that must finish first |
| `run`, `pilot` | The command, and `pilot = { minutes = <n> }` for the same command run with `HOST_LAUNCH_PILOT=1` |
| `resources` | `kind` (`native` or `container`), `cpus` (`min`, `want`, `max`) and `memory`, one value such as `"24G"` |
| `expected_minutes` | The whole phase |
| `unit_minutes` | The most a stop can lose; at least `expected_minutes` unless resumable |
| `pass_minutes` | The longest single launch before a clean checkpoint |
| `stop` | `signal` (`SIGTERM`, `SIGINT`, `SIGHUP`, `SIGUSR1`, `SIGUSR2`) and `minutes` to checkpoint after it |
| `resumable` | When true, `state`, `count` and `outcomes.checkpoint` are required |
| `state`, `count` | The directory that survives between attempts, and a side-effect-free command that prints units done and total |
| `progress`, `stall_minutes` | A path whose modification shows progress (default: the log), and how long without it means hung |
| `outcomes` | Exit statuses for `done`, `checkpoint`, `refused` and `disturbed`; any other is a failure |
| `refusal_retries` | Default 2 |
| `disturbance` | `events` (`timer-service`, `held-unit`, `unit-restart`) that void an attempt, and `reruns`, default 1. Required when exclusive |
| `fixed[]` | `name`, `what`, `kind` (`human` or `protective`) and `basis` |

A `basis` is `{ words = "...", source = "..." }` for the user's own words,
`{ decision = "<uuid>" }`, or `"agent"`. An agent-written limit is accepted with a warning,
since the operator may not have set it.

Example files are in `tests/fixtures/quiet_job/`.

## The rows

`tasks quiet-check <id>` prints them for one task, parked, claimed or neither; `tasks quiet`
carries the same object as `readiness` on each row it could read. Both exit 0 whatever the
rows say, and both hash every declared file, so a large input takes time. The object holds:

- `declaration`: the bound attachment's `name`, `sha256`, `path`, `bound_at` and
  `warnings`; absent when undeclared.
- `job`: the parsed file with defaults filled in; absent unless its row passes.
- `rows`: each with `check`, `status`, `reason`, `detail` and what was observed.
- `not_answered`: each declared `command` input, which the caller must run.

`status` is `pass`, `fail`, `unknown` or `not_applicable`. Only `pass` and `not_applicable`
let a job through. Anything tasks could not read is `unknown`.

| `check` | `pass` or `not_applicable` | `fail` | `unknown` |
| --- | --- | --- | --- |
| `declaration` | `bound` | `undeclared`, `attachment_missing`, `hash_changed`, `invalid`, `other_task` | `attachment_unreadable` |
| `approval` | `direct`, `carried`, `superseded`, `declined_other`, `withdrawn`, `none` | `uncited`, `subject_mismatch`, `subject_changed`, `cited_not_accepted`, `declined`, `not_found` | `unanswered`, `no_declaration`, `subject_unreadable` |
| `input` | `valid`, `none_declared` | `digest_changed`, `missing`, `not_a_file`, or a pin's reason | `unreadable`, `cwd_unreachable`, `no_declaration`, or a pin's reason |
| `park_pin` | `valid`, `none_declared`, `not_parked` | a pin's reason | a pin's reason |
| `claim` | `free`, `stale` | `held` | `unverifiable` |
| `decision` | `none_open`, `open_suggestion` | `open` | |

Pin reasons are those of a park's [`validity`](ownership.md#acquire-refresh-and-release),
with `worktree_changed` (`fail`) and `path_in_submodule` (`unknown`) on a declared pin.

- `approval`: one row for each approval decision on the task, with its `state`, `subject`,
  `text`, `answer`, and whether it is `direct` or `cited`. `direct` means it pins the bound
  declaration's sha256, so a new declaration loses the match. `carried` means the file cites
  it, repeats its subject, and the subject's bytes are unchanged. A decline of the same bytes
  blocks whichever form, commit, path or label it pins them by. It also blocks a renamed
  copy, cited by digest, that Git would store as the file declined by commit. It is `unknown`
  when the bytes may be the same: the declined file, or one cited by commit, cannot be read
  or its commit is nowhere here, or Git cannot compare a copy whose bytes on disk are those
  of the other side. A declined path that now holds nothing, a directory or a link to nothing
  is not unreadable. An approval that holds, accepted after it for the same document or for
  the declaration itself, settles an unknown one, and a superseded citation leaves none
  unknown. `superseded` means a later accepted approval of the same document, named in
  `superseded_by`, is `direct` or `carried`; the same document is the same path and
  repository label, and all revisions of a bound declaration are one. Later is by acceptance,
  not by when it was asked. tasks cannot tell whether the limits carried from that document
  are complete, nor read a condition in the answer.
- `input`: an input of an `alternative` carries its name in `alternative` and counts only once
  that alternative is chosen. Pretty `quiet` leaves it out of the lines that say what blocks.
- `claim`: `held` carries the `holder`. tasks does not know who is asking, so a caller that
  holds the task compares the holder itself.
- `decision`: every open named decision. An open approval also has an `approval` row.

A cited document is read from the first of these places that has a file at its path, and that
copy alone decides:

1. the checkout that holds `cwd`, then one around it, such as the worktree a submodule is in;
   outside Git, `cwd` and then each directory above it, up to the project's own if it is in
   one, so a stray file of that name above a scratch directory is compared too. In a project
   outside Git a digest is looked for in the project's own directory before these;
2. the project's own checkout;
3. the project's records;
4. for a commit, the repository its `repo` label names: an absolute path, or a registered
   prefix with an optional `:code` or `:records`. Any other label is only a label.

Only an absent file moves on to the next place. A copy that is there and cannot be read, a
missing `cwd` and a document found nowhere are all `subject_unreadable`. The row's `detail`
says where the copy was read from when that is not `cwd`.

A commit path starts at its repository's top. The approved bytes come from any of these places
that has the commit, and only repositories sharing the commit's history count: a clone that
has not fetched it does, another project's file of the same name does not. A digest names no
repository, so any file at its path counts. Its path starts at the project's directory, then at
its repository's top, then at `cwd`. Where the same path exists in both code and records, ask
for the approval by commit from the start: one accepted by digest is judged by the code copy,
and a later approval by commit does not supersede it.

For a commit, a copy also counts as unchanged when Git would store it as the approved file,
so line endings and filters that a checkout applies do not matter. Where the bytes
differ, Git runs the `clean` filter the file's attributes name. One that cannot run here, that has no configuration here
or that configures no `clean` command makes the answer `subject_unreadable`, `required` or
not. An exported tree is compared by the configuration of the repository that has the commit.
A stored symbolic link is followed inside its repository, and one that leads out of it is
`subject_unreadable`. A digest is always of the bytes on disk.

The task's own `status` is beside the rows, and no row judges it: a closed task can pass
every check.

## Failure and recovery

- A refused park wrote nothing. Repair the file and park again.
- If a park fails after its note landed, rerun the same command: the attachment and the
  binding note are not added twice.
- `attachment_missing` or `hash_changed`: park again with the file. If the attachment is
  there with other bytes, the park refuses with `attachment_exists` until `tasks detach`
  removes it.
- `invalid` or `other_task`: the record was edited elsewhere, or a later tasks reads an older
  file more strictly. Park with a corrected file.

Known gaps: no row judges whether carried limits are complete, a new untracked file does not
change a `HEAD` pin, a document missing from the job's checkout is judged by the project's own
copy, and an attachment moved to a blob store reads as `attachment_missing`. Four more concern
cited documents:

- A tree whose history was started again (an export given its own `git init`, an orphan branch)
  shares no commit with the project, so for an approval by commit its own differing copy is
  passed over as another project's. Nothing in Git tells the two apart. The row's `detail` then
  names the other place.
- An export without Git unpacked inside a checkout, such as an ignored `build/` of the project,
  is judged by that checkout: its own differing copy can be passed over, and the `detail` names
  the place read. Unpack it outside any checkout to have its copy compared.
- An approval by digest that a namesake in code blocks stays blocked: an accepted approval
  cannot be withdrawn, and only one of the same path and label supersedes it. Renaming the
  file in code frees the job.
- A decline can miss bytes that Git stores in another form, because of a filter or line endings:
  the declaration itself, once the file declined by commit is gone from its path; a renamed copy
  while the program is missing and another file has the declined path, or when that path was a
  stored link; and a file declined by digest once no copy with those bytes is at the cited
  path. Git does not record which names or checked-out bytes a stored file has had. The other
  way, while the program is missing, a decline by commit of a file no longer here is `unknown`
  for every document cited by digest.

## Compatibility

The binding adds no record key and no format version. A reader from before it shows the
attachment and the note as ordinary ones and writes them back unchanged.
