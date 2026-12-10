# tasks: attachments

Part of the [tasks skill](SKILL.md). Read this file when you run `tasks attach`, `detach`, `export`, `attachments` or `blob`, or attach with `--multipart`.

## Attach, detach and export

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
