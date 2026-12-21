# tasks: artifact placement and retention

Part of the [tasks skill](SKILL.md). Read this file when you place reports, transcripts or bulky evidence, account for retained items at park or done, or run any `tasks retained` command.

### Artifact placement and retention

Keep intent, scope, acceptance and named references in the task body. Notes hold
short decisions, changed facts, required audit/review entries and next actions.
Put long reports, transcripts, inventories and repeated tables in artifacts:

- Small immutable evidence: use `tasks attach` and a `files:<name>` reference.
  Preserve changed versions under new names; verify the ledger and exact bytes.
- For evolving reports, ledgers and receipts, [choose the working document home](references.md#choosing-a-working-document)
  first. Use dated `docs/process/` paths for new standalone documents in v1
  projects. Keep prescribed bundles and existing destinations elsewhere, including
  `docs/notes/`. Use persistent task storage when the records home is unauthorized
  for the content. Specs and plans keep their profile destination.
- Large, mutable or layout-refused raw evidence: use persistent task storage with
  its location, hash and ownership discoverable from the task.

For a small final execution report authorized for the task's records, use the
same task and name in both commands:

    tasks edit <id> --ref 'report (output, kind=report): files:execution-report.md'
    tasks attach <id> <report-path> --name execution-report.md

For an authorized evolving report, declare the owner's exact records-relative
output before writing. Keep the same handle and path on edit. Follow the
[working document check](commits.md#working-document-check) before each affected commit.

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

For projects adopting lore's retained-item guidance, start with the installed
[retained-item card](~/.agents/skills/references/retained-item-card.md) for routine
park/done accounting and for recording or inspecting items, and follow its links into
the full [retained-item contract](~/.agents/skills/references/retained-item-records.md)
for the cases it routes there: creating, refreshing, recovering or releasing
retention records beyond the routine path. The contract
owns placement details, changed-item records, container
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
Receiver collisions refuse even with equal hashes. `TransferRequest` has no
`preserved_previous` field: if a selected item changed and the transfer refuses
before `sender_released` commits, reconcile the pending transfer using the
structured `operation` object (`{"coordinator": "...", "operation_id": "..."}`)
and fresh participant bases, checkpoint the sender with `preserved_previous`
(pointing a `directory` locator at a preserved prior tree — or the same root for
an additive update whose prior manifest members still match in place — plus the
pinned prior manifest), then start a fresh transfer (see
[retained lifecycle](../../docs/retention.md#recovering-a-changed-payload-transfer-refusal)
for validated request examples). Retry the original immutable request after
interruption; once `sender_released` has committed, reconciliation is forbidden
and retrying the original request publishes only the missing final receipts.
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

For a standalone resolution, list the ordinals of valid `version: 1` `retained:`
notes strictly after `bad.ordinal` and before the resolution. Identity scope
requires exactly one successor for the diagnostic's `(host, kind, path)`.
Host scope requires one for every recorded identity on that host and allows
only that host's successors. Task scope requires one for every recorded identity
across all hosts. Include released identities and those whose latest record is
older than `bad.ordinal` or lacks a version. Append a new versioned successor
where needed. A refused `tasks note` names the scope and any missing or
out-of-scope identities when coverage fails.

`verify::preflight` strictly requires valid `Manifest 1` JSON
(`{"version":1,"entries":[...]}`) on existing readable record manifests
(including prior verified requirements for `unknown` records) and refuses
pre-`Manifest 1` historical formats — including plain `sha256sum` / non-JSON
files and invalid `version: 1` JSON — before `publish::intent` (`unsupported
historical manifest format; preserve and migrate it explicitly`, naming the
manifest path, format mismatch, and explicit adoption or manual custody route).
Before `checkpoint` or `transfer` on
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
