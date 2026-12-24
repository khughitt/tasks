# Project report formats

Type: data model; document types 1.
This defines the JSON printed by `resolve`, `notices`, `register` and
`identity refresh`, currently unversioned, and the host-local record-write timing log,
version 1. [Project operations](project-operations.md) says when to run the commands
and how the log is kept; the [task model](task-model.md#json-and-errors) holds the
general JSON and error rules, and [configuration](configuration.md) the settings
these reports repeat. Optional keys are omitted when unset.

## Resolve rows

`resolve` prints `{"results":[...],"warnings":[...]}`, one row per input in input order,
or one per catalogued prefix with `--all`.

| Key | Value and meaning |
| --- | --- |
| `input` | The input as given. |
| `kind` | `path`, `id`, `prefix`, or `invalid` for an unusable input. |
| `status` | `resolved`, `unregistered`, `ambiguous` or `invalid`. No row fails another; registry errors fail the command. |
| `id`, `prefix`, `alias` | Canonical id and prefix, and the retired prefix the input used. |
| `root`, `records` | Registered root and records directory; set together. |
| `checkout`, `missing`, `routed` | Prefixes given as inputs, not `--all` rows: where the code is, `true` when the registered root does not exist, and `{prefix, records_host}` for records on another host. [Resolving a prefix](project-operations.md#resolving-a-prefix-to-its-checkout) gives the cases. |
| `entry` | The project's [records entry](#records-entry), when readable. |
| `entry_error` | Why the entry is unreadable, malformed or unusable. |
| `records_store` | Path inputs only: root of the known records store that holds the path. |
| `color`, `color_256`, `id_color` | Project colour, its derived xterm-256 index and its task-id shade; present together. |
| `via`, `location` | Resolved paths: what matched (`root`, `storage`, `checkout`, `records`, `former_root`, `former_storage`, `git`) and the matching location. |
| `worktree`, `relpath` | Resolved paths: the linked worktree, if any, and the path relative to the location. |
| `candidates` | Ambiguous paths: `{prefix, via, location}` for each match. |
| `detail` | `invalid` rows only: what is wrong with the input. |

Discovered-only prefixes stay `unregistered` and still carry `entry`. A `resolved` id
does not prove that the task exists.

### Records entry

| Key | Value and meaning |
| --- | --- |
| `config`, `records`, `checkout` | Paths of the config, the records directory and the declared checkout; always present. |
| `kind` | `in-tree`, `detached` or `linked`. |
| `shorthand` | Declared shorthand list; always present, possibly empty. |
| `stage`, `stage_error` | Declared stage, `null` when absent or invalid, and the error for an invalid declaration. |
| `profile` | Declared profile. |
| `color`, `color_256`, `id_color` | As on the row. |
| `retired` | `{date, successor?, reason}`. |
| `feedback` | Declared feedback scope. |
| `name`, `aliases`, `purpose` | Identity from the snapshot; absent without one. |
| `snapshot` | The [identity snapshot](#identity-snapshot)'s source. |
| `freshness` | With `--freshness` only: `current`, `behind` or `unknown`. |

`freshness` is `current` when the committed identity blob matches, or when a seeded
snapshot still has no committed identity; `behind` when the committed identity differs;
and `unknown` without a snapshot or accessible root, when git fails, or when HEAD no
longer has the `identity.toml` the snapshot was read from.

### Identity snapshot

| Key | Value and meaning |
| --- | --- |
| `source` | `head` (read from a commit) or `seeded` (from `--from`). |
| `commit`, `blob` | Git commit and blob ids; present exactly for `head`. |
| `refreshed` | UTC RFC 3339 time of the last change to the snapshot. |

## Notices

`notices` prints `{"notices":[{"kind","prefix","old"?,"command","detail"}]}`, and
nothing at all when there is no notice.

| Key | Value and meaning |
| --- | --- |
| `kind` | `unregistered` or `unadopted_rename`. |
| `prefix` | The entry's prefix; for a rename, the new one. |
| `old` | Renames only: the prefix this host still registers. |
| `command` | The exact command to run. |
| `detail` | One-line explanation. |

## Registration results

`register` prints
`{"explain","results":[{"prefix","kind","records","checkout","command","outcome","detail"?}],"warnings"}`.

| Key | Value and meaning |
| --- | --- |
| `explain` | `true` when `--explain` made this a listing. |
| `prefix`, `kind`, `records`, `checkout` | The entry, with `kind` as in the [records entry](#records-entry). |
| `command` | The `tasks init` the row runs. |
| `outcome` | `would_register` (with `--explain`), `registered` or `error`. |
| `detail` | `error` rows: the init failure. |
| `warnings` | Init warnings, each with its prefix in front. |

Every row is attempted, and any `error` row makes the command exit 1. A named prefix that
cannot be registered refuses the whole call with `validation`, before any row.

## Identity refresh results

`identity refresh` prints `{"results":[...],"warnings":[...]}`, one row per project.

| Key | Value and meaning |
| --- | --- |
| `prefix` | The live prefix. |
| `outcome` | `refreshed`, `unchanged`, `seeded`, `no_identity`, `unreachable` or `error`. |
| `branch`, `commit` | The HEAD that was read. Every row that read HEAD carries them, later failures included; `seeded`, `unreachable` and failures before HEAD omit them. |
| `snapshot` | The [identity snapshot](#identity-snapshot), when applicable. |
| `changed` | Names of the snapshot fields that changed. |
| `detail` | Error detail, when applicable. |

All requested projects are attempted, and any `error` row makes the command exit 1.

## Record-write timing log

`$XDG_STATE_HOME/tasks/timing/record-writes.jsonl` (or
`~/.local/state/tasks/timing/record-writes.jsonl`) holds one JSON object per line.
It holds verbs, IDs, the records repository root, timestamps and durations only:
no note text, titles, commit messages or paths outside the records root. Durations
are whole milliseconds. No command reads the log back, so nothing validates it.

Every line carries:

| Key | Value and meaning |
| --- | --- |
| `v` | Format version, `1`. |
| `kind` | `record_write` or `staged_check`. |
| `at` | UTC RFC 3339 with millisecond precision, `YYYY-MM-DDTHH:MM:SS.mmmZ`. |
| `prefix` | Project prefix, or comma-separated sorted prefixes when one commit covers several projects. |
| `records_repo` | Canonical top-level path of the records repository. |

A `record_write` line adds:

| Key | Value and meaning |
| --- | --- |
| `verb` | Command verb, such as `note`, `add`, `commit`, `identity refresh` or `retained`. |
| `prefix_lock_wait_ms`, `commit_lock_wait_ms` | Waits for the prefix lock and the repository commit lock. |
| `hold_ms` | Total commit-lock hold. |
| `staging_ms` | Staging. |
| `commit_ms` | `git commit`, including hooks and staged checks. |
| `cleanup_ms` | Ledger removal, post-commit verification or failure unstaging. |
| `outcome` | `committed`, `deferred`, `failed` or `nothing_to_commit`. |
| `commit` | Git commit SHA; present when `outcome` is `committed`. |

A `staged_check` line adds:

| Key | Value and meaning |
| --- | --- |
| `route` | `note` or `full`. |
| `reason` | Present when `route` is `full`: `guard_error`, `recovery`, `no_head`, `unvalidated`, `not_one_record`, `not_append`, `structured` or `note_check_failed`. |
| `wall_ms` | Wall time of the check. |
| `tree` | Git object id of the staged records tree. |
| `outcome` | `passed`, `failed` or `error`. |
