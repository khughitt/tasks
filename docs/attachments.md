# Attachments and artifact integrity

Type: protocol, data model; document types 1.
The ordinary ledger/protocol is currently unversioned; accepted multipart catalogs,
note-archive descriptors and eligibility responses are version 1. This defines
artifact storage, publication and recovery alongside the [task model](task-model.md)
and [retained custody](retention.md).

## Participants and ordinary storage

The task owns evidence through its logical note ledger; the CLI validates storage
and publishes records/files together; the operator checks publication before
relying on portability. Storage is `tasks/files/<id>/<name>` under project records.
The parent and per-task directories must be real directories, never symlinks.
Names are 1–128 ASCII bytes of letters, digits, dot, underscore or hyphen, with no
leading dot. Ordinary files default to a 2 MiB cap; [configuration](configuration.md)
defines overrides and multipart admission limits.

`tasks attach <id> <path>... [--note <text>]... [--stamp]` stores each file
separately with a ledger note `attached: <name> (<n> bytes)`. `--caption`
adds the same caption to every ledger entry. After the ledger entries and any
multipart declaration, the task records each `--note` in argument order.
Each value follows the single-line validation and normalization of `note --stdin`.
`--stamp` applies session provenance to the caller's notes only.

The batch checks names, per-file sizes, duplicate basenames, collisions and
storage safety. An invalid note or a name already recorded as attached refuses
the whole batch. A recorded name remains occupied even if its file is missing.
`--name`, stdin `-` and `--clipboard` require a single source.
JSON returns `files: [{name,path,bytes}, ...]`. Pretty output lists paths in input order.

After a process interruption, the next task command on the same host sees all
of the new files and notes or none. Inspect `tasks show <id>` before retrying.
If the batch is absent, retry it. If it landed, a retry returns
`attachment_exists` and adds no notes. When Git publication is required, verify
the files and record at the intended commit. If the batch landed only in the
working tree, resolve the publication failure and run `tasks commit <id>`.

`detach <id> <name> "<why>"` records `detached: <name>: <why>` and removes the file.
The latest matching task ledger event establishes ownership. An unrecorded file
left by an older writer can still be adopted by attaching the same name and bytes
or removed explicitly with `detach`. Retry interrupted ordinary detach to finish it.

## Eligibility and audit

`tasks -C <project> attachments <path>...` inspects 1–128 unique
literal paths `tasks/files/<id>/<name>`. Before taking its snapshot, it finishes
any interrupted same-host attach for a requested owner. Otherwise the query is
read-only. It checks the local config, requested owner records and files
without a registry search, another checkout or a provider.
Closed tasks and retired projects can own eligible evidence. No claims are written.

Version-1 JSON reports canonical records directory, prefix, configuration SHA256
and ordered rows `{path,eligible,problems}`. Eligible rows also have record_sha256
and file_sha256 with empty problems. Ineligible rows omit both hashes and report
audit kinds/severities. Attached ledger, valid name, safe regular storage and cap
are required; below the project directory symlinks are not followed. Exit 0 means
a complete answer including negative rows. Malformed/unreadable config/records,
I/O failures or changes during reading fail with no usable eligibility result.
Payload bytes and task text are never included.

Check errors are attachment_unsafe, attachment_orphan, attachment_unnoted and
attachment_missing; attachment_invalid and attachment_too_large are warnings.
A negative audit does not authorize deleting the only evidence copy.

## Multipart text and catalog version 1

`attach <id> <path> --multipart` accepts one UTF-8 document; stdin requires --name.
Clipboard and batches are refused. JSON logical names require valid JSON, with
domain checks supplied by configured validators. No binary/compression route is
provided. Cuts prefer newlines, otherwise UTF-8 boundaries, preserving exact bytes.
Logical names use ordinary grammar with a 115-byte limit.

Each part `<name>.part-0001`, etc., and `<name>.catalog.json` obeys the per-file
cap. The deterministic catalog has exactly `version: 1`, `name`, `bytes`, `sha256`
and ordered `parts`; each part is `{name,bytes,sha256}` with consecutive generated
names. Digests are 64 lowercase SHA256 hex characters. Parsing rejects unknown
fields, unsupported version, invalid names/hashes and invalid part count; rebuild
also validates sizes, ordering, member and whole hashes. A catalog alone cannot
recover absent parts.

The record owns every member through attached notes and declares the whole:

```text
multipart: <name> (<bytes> bytes, <n> parts, sha256 <whole-hex>, catalog sha256 <catalog-hex>)[: <caption>]
```

Show/next expose files with member_of plus logical multipart entries. `files:<name>`
references the whole, which has no whole-file storage path. Individual members
cannot be detached or used as document refs. Check adds multipart_broken and
multipart_leftover errors, and multipart_removal_unpublished warning.

Default admission limits are 16 MiB and 16 parts. Zero multipart_max_bytes disables
new admissions. Absent multipart_validators refuses admission; [] explicitly
declares no extra gates. Fixed recovery ceilings are 256 MiB and 256 parts;
configuration above them fails. Lower admission limits do not destroy recoverability.

## Publication, reservations and removal

Multipart attach returns multipart, validation and publication. Published with
commit means exact committed declaration/catalog/parts rebuilt and passed current
validation. Local with cause/next means bytes landed but portability is unproven.
Both exit 0. Causes include commit_disabled, commit_deferred, commit_failed,
commit_unavailable, verify_failed, validation_failed and validation_unavailable.
Resolve the cause, tasks commit if needed, then verify the named commit explicitly.

Detach by logical name removes the set, recording member detach notes before the
logical one. Retry the same command after interruption. Names remain reserved
until removal is committed and local old-owned members are gone. A verified
published removal may still say reuse blocked when a hook recreated local members;
follow publication.next for cleanup. Later legitimate ordinary files using released
names are preserved, not treated as old leftovers automatically.

## Export and current validation

```sh
tasks export <id> <name> -o <destination>
tasks export <id> <name> --at <commit> -o -
tasks export <id> <name> --at <commit> --verify
```

Ordinary and multipart export read working files by default, or one resolved Git
commit for record, archives, catalog and parts. Integrity checks finish before
writing. File output is atomic; stdout is exact bytes despite format/color flags.
No reconstructed whole file is retained. Recovery requires byte integrity, not
current admission limits/validators. A clean clone can recover committed bytes
without original scratch.

Verify writes no file and reports integrity plus current validation. Validation
has basis current_runtime, passed, config_sha256 and validator runs. Each run has
match, command, optional program_sha256 (inside records Git top level) or
program external, exit (possibly null), outcome, cleaned/survivors PIDs and stderr.
Inspect passed and outcomes: exit 0 alone is not a validation verdict and current
checks do not establish historical schema validity.

## Multipart validators

Each config entry has match (fnmatch-style glob) and nonempty command argv.
Matching validators receive whole bytes on stdin; {name} is the only argument
substitution. They run at the records Git top level (else records directory),
with PATH, temporary HOME, LANG and TASKS_ATTACHMENT_NAME only, a 120-second
timeout and bounded captured output (64 KiB). The selected executable is resolved,
identified and executed by the same path. A broken earlier PATH candidate makes
validation unavailable; it does not fall through to a different executable.

Validators must be self-contained. Processes launched through service managers,
D-Bus or other daemons lie outside containment. Uncertain cleanup makes validation
unavailable and stops subsequent validators. Upgrade every reader before committing
multipart config and attaching; install the merged CLI before activating matching
shared skills/settings. Ordinary evidence publication does not grant host actions.

## Note archives

`archive-notes <id>` previews source_sha256, archive_name/bytes, note_count,
record_bytes_before/after, eligible and reasons without writing. Empty suffix,
no saving, unsafe/conflicting storage or over-cap segment is ineligible; corrupt
history fails. The shared-reader rollout is complete. Shared apply still requires
upgraded readers/consumers and one coordinated writer across hosts; local claims
alone do not establish cross-host exclusivity.

The record's owner—the session holding or closing it—may authorize an apply to
its own shared record when it is the sole writer and no other live claim exists.
Any other shared record requires the user's approval of its exact source hash.
Before previewing, write a stamped `tasks note <id> "Archive writer: <host>" --stamp`
on the target naming the applying host. Then preview, obtain any required approval,
and apply with `--expect <source_sha256>`. Nothing may write to the target between
preview and apply: `start`, `park`, and further notes also change the source hash.
Inspect apply's built-in `verified` result below, synchronize the records, and run
`tasks check` on the other host. A preview alone grants no apply authority.

Technical apply is `archive-notes <id> --expect <source_sha256>` from the exact
preview. No force bypass exists. Foreign held claims refuse; closed/shelved status
is preserved. The source recheck is local, not distributed compare-and-swap.
The exact Notes-heading-through-EOF bytes, including CRLF/whitespace/provenance,
become notes-<sha>.notes with ordered v1 descriptors described in
[task model](task-model.md#references-and-notes). Apply adds attached and
`archived-notes: v1 source=<hash> segment=<hash> count=<n>` receipts.

Same-source retry returns already_archived without duplicate receipts, even after
later notes/archives. Apply reports actual sizes/hash/name/action/warnings. Before
record switch, original is authoritative; only a byte-identical orphan is reusable.
Uncertain save preserves bytes. After switch commit warnings leave landed state;
retry can finish publication. Ordinary saves/editors use the compact record while
logical show still exposes all notes.

Apply proves its own result and reports it as `verified`: `invariants` names each
check that held, in order, and `written` gives the absolute record and segment
paths. A failed check refuses with `archive_unverified`. The checks are:

- `notes_appended`: the new logical notes are the old notes, unchanged and in
  order, plus exactly the `attached:` note and the `archived-notes:` receipt by
  one author (so the attachment ledger gains only the segment).
- `fields_unchanged`: every other field is equal except `updated` and the one
  added descriptor.
- `files_unchanged`: just before the switch, the task's attachment directory
  holds the same entries as before (regular files by content hash, symlinks by
  target, other entries by type) plus the segment. Apply holds the project
  mutation lock throughout, so this catches writers that bypass it.
- `record_reloaded`: after the switch, the record read back through the normal
  loader equals the prepared record and binds its receipt.

The first two run before anything is written. A `files_unchanged` failure keeps
the published segment for an exact-bytes retry, and the record is not switched.
`written` names the segment even when a retry reused a byte-identical one. A
`record_reloaded` failure leaves the record switched and uncommitted; a retry would
report `already_archived`, so inspect the record against the source preview first. `already_archived` reports
`receipt_bound` (the receipt sits at its descriptor's exact boundary after its
attach note) and `segments_verified` (each segment matched its hash and note count
on load), and `written` is empty.

## Failure and recovery limits

Missing/unsafe/hash-mismatched archives fail reads/saves: restore descriptor-exact
bytes from verified copy or pinned Git revision. Never skip, sanitize or regenerate
history. Historical bases require their segments, not today's. Downgrade requires
a verified pre-archive record with later history preserved separately; no automatic
undo exists. Moves retain segment copies at both ids, rename preserves bytes, and
required archives/protected retained-operation artifacts cannot be detached.

Archival does not reduce total evidence/full-show cost. Per-file cap/layout checks
still apply, with no multipart/compression/off-tree bypass for note segments.
Body-dominant records may still warn; preserve exact body bytes before editing.
Multipart published/local and removal reuse verdicts must be read independently.
Local atomic writes and rollback do not establish cross-host transactions.

### Guarding a publication with the task revision

`tasks show TASK --json` includes `task_revision`, the SHA-256 digest of the
physical task record read for that view. A caller can pass it to
`tasks attach` or `tasks note` with `--expect-task-revision SHA256`.
The command compares the digest under the existing project mutation lock
before reading its input or changing the task. On mismatch it returns
`task_revision_mismatch` and the guarded write has no effect. Read a fresh
view and reevaluate the decision before retrying. The revision refers to the
task file, including its attachment ledger and note archive references. It
does not fence edits that bypass the Tasks mutation lock.

When the decision also uses direct children, pass
`--expect-task-children-revision SHA256` together with `--expect-task-revision`.
Hash the sorted ASCII lines `<canonical-child-id> <task-revision>\n` for the
direct children from the same project. Each revision comes from that child's
`tasks show --json` view. Hash zero bytes for a task with no children.
The command checks membership and revisions under the same mutation lock.
It returns `task_children_revision_mismatch` before writing if either changed.

A guarded `tasks note` can also take `--expect-task-parent-revision SHA256`.
Use the direct parent's `task_revision` from `tasks show --json` and the child's
own `--expect-task-revision`. Both comparisons run under the same project
mutation lock. An absent, foreign, or changed parent refuses the write with
`task_parent_revision_mismatch`. The ordinary record guards also apply to the
parent. The direct-child guard can be used in the same invocation.

## Blob attachment tier

Projects with `[attachments] store = "<store-id>"` in `tasks/.config.toml` route regular files and named stdin above `[attachments] max_bytes` into a content-addressed blob store while keeping files at or below `max_bytes` in Git. Clipboard images, explicit `--multipart` text attachments, and machine-generated retained manifests remain on their existing Git paths.

Each blob is recorded as a single strict versioned ledger note (`blob: {"version":1,"name":"...","bytes":...,"sha256":"...","store":"..."[, "caption":"..."]}`). The `blob:` prefix is reserved for validated command writes; forged or malformed `blob:` notes and conflicting live ownership fail `tasks check` and write guards. Live blob names occupy the shared logical name space until released by `tasks detach <id> <name> "<why>"`.

### Staging, upload admission, and cache retries

New over-cap inputs stream in 64 KiB chunks into private staging under `<cache_dir>/staging/`, hash with SHA-256, and install atomically without overwrite at `<cache_dir>/sha256/<shard>/<sha256>`. Staging a new regular file requires free cache disk space for a full copy beyond the source.

The store's remote directory is provisioned once, outside `tasks`: after configuring the crypt remote, run `rclone mkdir <remote>` with the binding's exact `remote`. `tasks` never creates it. While it is missing, an operation that lists the store fails with `remote store directory not found`, names the remote and prints that command; `blob check` reports the same text in `remote_detail`. Check the configured name first, since a mistyped remote path reads the same way.

Before every physical upload (`rclone rcat <remote>/<sha256>.<uuid> --size <bytes> --retries 1`), `tasks` verifies that the crypt remote's underlying target matches `quota_remote`, queries `rclone about <quota_remote>: --json` for fresh integer `free` bytes, and admits the transfer only when `free >= encrypted_size(N) + reserve_bytes` where `encrypted_size(N) = N + 32 + 16 * ceil(N / 65536)`. Quota readings are snapshots; size `reserve_bytes` for concurrent account usage. Verified remote candidates are reused without quota or upload calls, though both upload verification and candidate reuse read back the full decrypted stream. Remote I/O runs outside the records commit lock; after remote verification, `tasks` re-acquires the mutation lock, rechecks the task revision, store, and names, and publishes atomically through the existing attach transaction.

If publication fails after local staging completes (for example, quota refusal or offline remote), `tasks attach` reports the stage reached, working-record state, and each staged blob's absolute cache path. Retrying with `tasks attach <id> <cache-path> --name <original-name>` verifies the open cache handle in place and applies the current inclusive Git threshold. An above-threshold retry creates zero additional staging files and passes the rewound descriptor directly to `rclone rcat` with `--size` when an upload is needed.

### Reading, maintenance, promotion, and migration

- `show`, `next`, `list`, reference inventory, and ordinary `check` stay local and metadata-only, reporting cheap cache presence (`blobs[].cached`) with zero network calls.
- `export` and `doc` (for `files:<name>`) verify local cache hits or fetch on demand, streaming verified bytes without whole-object memory buffering and emitting zero stdout on integrity or UTF-8 failure. `doc --no-fetch` fails explicitly on a cold cache.
- `tasks blob check <id> <name>` performs an explicit remote probe and reports `present_local`, `remote_present`, `missing`, `unknown`, or `corrupt` (exiting 1 on `missing`, `unknown`, or `corrupt`).
- `tasks blob repair <id> <name>` fetches and verifies a remote replacement in private staging. It then preserves any suspect local bytes under `<cache_dir>/quarantine/` and atomically installs the replacement under the digest lock. If the remote is unavailable or no replacement verifies, the existing cache path and bytes are preserved.
- `tasks blob prune <store> <sha256>` removes a local cache object only after proving an independent verified remote copy; `--abandon` discards an unreferenced last local copy only after a complete reachability scan with zero active locks or pending attach journals.
- `tasks blob gc <store>` is a read-only report of referenced digests and candidate remote orphans with scan bases and gaps disclosed. The remote is append-only through `tasks`; deleting a mistaken upload requires separate authorization and out-of-band `rclone` deletion of every physical candidate for that digest.
- `tasks blob migrate <id> <name> --at <commit>` converts one eligible ordinary Git attachment at a pinned commit into a verified blob declaration and removes the working Git file in one commit while preserving pinned historical exports. Protected retained manifests, note archives, and multipart members are refused.
- Promoting retained evidence into the blob tier is opt-in per item: verify the retained source against its recorded digest, attach the regular file, verify the committed pointer and an independent cold/warm export, and record that evidence before any separately authorized custody release.
