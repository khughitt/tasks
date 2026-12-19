# Trace intent through tasks

Type: protocol, data model; document types 1.

Use an intent citation to connect a formulation, decision or resolution to the
words that shaped it. A passage identifies **one selection in one occurrence**.
Each use can carry several labels and a different interpretation. The tracker
keeps those claims separate, even when several goals lead to the same work.

## Follow an existing citation

| Question | Command | Input |
| --- | --- | --- |
| What shaped this formulation? | `tasks intent behind ID` | Ignores stdin. Also lists entry UUIDs and direct citation counts. |
| What shaped one decision or answer? | `tasks intent behind ID --entry UUID` | Ignores stdin. Each answer has its own UUID. |
| Which work cites this passage or builds on a citation? | `tasks intent affected` | Pipe one selector. Terminal input is refused. |
| What exactly did this assertion say? | `tasks intent inspect HASH` | Use a full statement hash. Empty or terminal stdin uses stored evidence alone. |

Use `--pretty` for a human reading. JSON is the contract. By default a task
ID selects its project and the other reads use the invoking project. Add
`--all-projects` to a read to include reachable registered projects, even
retired ones. Include only stores whose evidence the reader may see.
A local hash link can end at a scope boundary. Try the wider read if permitted.

All requests use a single UTF-8 JSON value. The raw limit is 2 MiB (2,097,152
bytes), including whitespace. Whitespace alone fails. Use a pipe from a trusted
local source reader. Keep complete source text out of arguments, history,
files, debug traces and reports. Never send restricted material. The following
commands use only synthetic identifiers and a shareable selector.

```zsh
tasks --pretty intent behind demo-000006
tasks --pretty intent behind demo-000004 --entry 0a000000-0000-4000-8000-000000000002
printf '%s\n' '{"id":"p-2e128e2c01603599"}' | tasks --pretty intent affected
```

For `affected`, send exactly one of the following forms.

- `{"id":"sha256:…"}` identifies a known passage. A short handle starts with
  `p-` and 16–64 lowercase hex digits, extended until unique across the scan.
  Partial reads omit handles and reject abbreviations. Use the full ID or address.
- Send the `address` object from a passage row directly. It contains only
  `of`, `exact`, `path` and `range`. Editing the range selects a subrange.
- Supply `{"sources":[…],"source":0,"range":[0,38]}` with one complete source
  as defined below. This can find an uncited candidate. A known address or a
  freshly computed address may match zero works. The reader discards supplied
  text and claims after projection.

A range counts Unicode code points from zero and excludes its upper end.
Keep the original decoded field, line endings and normalization. A turn uses
`["turn","codex","demo",0]` or the corresponding `claude-code` occurrence,
with a session ID, zero-based turn position and empty path. Use the complete
finished turn's text projection. A thought uses
`["thought","thought:<32 lowercase hex>",1]` with positive version and path
`body`, the exact decoded body of that version. A different version cannot
verify it. The exact hash covers the entire field, including unselected words.
The passage ID hashes the canonical array `[of,exact,path,range]`. Both use
SHA-256 prefixed with `sha256:`. Matching requires the same occurrence, digest
and field, with strictly overlapping intervals. A split warning means another
digest exists at those coordinates. Investigate it separately.

## Check the evidence

`inspect` accepts `{"sources":[…]}` with one source per supplied occurrence and
field. It compares the complete field hash before the selected quote. A byte
result of `verified`, `mismatch`, `unverified` or `withheld` says nothing about
authorship. The stored `speaker` (person, agent, tool or harness) and
`marks_pastes` (yes, no or unknown) are claims by the reporting session.
`speaker_check` stays `unchecked`. Compare conflicting reports and supplied
claims using `claim_disagreement`. Reserved HMAC references expose a withheld
digest, carry a coverage gap and have no keyed writer or verifier here.

Recover the original ask and later clarifications with the scope and
session-logs procedures. Check the recorder, producer, exact version, marked
foreign regions, timing and reply context. When the medium cannot mark
pastes, state that limitation. Check a thought's actual author independently.
For an approval, recover the question and the exact subject approved. Neither
a pasted directive nor an agent's report establishes a person's instruction.
Record what was observed, the review policy and what remains unknown. A
citation grants no authority.

Each JSON reading returns version 1, a normalized query and UTC `as_of`.
Read the rest in this order.

1. Check `coverage.requested`, `scanned`, `complete`, `gaps` and `warnings`.
   Each project has its own capture time, physical record count and digest.
   A records commit appears only when the scanned inputs match it. Individual
   pins cover selected evidence, requested work and gaps. Scans include closed
   and uncited records. Each digest hashes sorted canonical lines
   `[canonical_id,physical_id,record_sha256,[[filename,sha256],…]]`, each
   ending in LF, with unprefixed byte hashes and sorted file names. Unresolved
   owners use the physical ID. Concurrent changes during a project capture
   cause refusal. Projects are captured separately. A digest cannot recreate bytes.
2. Read `works` and `statements`. Follow `cites` by hash to reconstruct every
   route. A work key is the canonical task and target. Multiple statements can
   describe one key, so `work_count` counts distinct keys. Work states compare
   the pinned formulation or entry with the current owner after verified
   moves. A note alone leaves it `current`. Rewording makes it `changed`.
   Missing history leaves it `unknown`. Unproved owners contribute no route.
   A broken reference, withdrawal, inaccessible project or future record can
   leave a gap. Unsafe or corrupt input fails the read.
3. Read `passages` with every reporter, evidence variant and direct use.
   Context is evidence only. Follow `changes` recursively, retaining earlier
   text and competing interpretations. A reported `supersedes` requires human
   confirmation of speaker, scope and the precise intersection. Mark it
   confirmed, disputed or unknown with both locators. An inferred
   `conflicts_with` changes no obligation. When selecting a replacement,
   `reassess` and `reassess_count` identify earlier work to revisit separately.
   `inspect` stays within its one assertion.
4. Look for uncited work independently. A complete scan cannot find an
   unrecorded assertion. Neither parentage nor a prerequisite conveys intent.

## Record a permitted inline citation

Before real use, verify backup and round trip and ensure all sharing hosts
can read the representation. Check permission to process the source locally
and disclose the selection, coordinates, whole-field hash, speaker and paste
claims, links, reporter and interpretation to everyone with access to this
store, its replicas and backups. A quote already present does not establish
permission for this added disclosure. Skip ineligible evidence. Never add
private text to qualify it. Report skipped attempts only as permitted counts
and reasons, separately from coverage gaps.

Read the physical `task_revision` with `tasks show ID`. Run
`tasks intent record ID --expect-task-revision SHA256` with that lowercase
64-hex revision and one request piped on stdin. A terminal is refused.
The owner record must be committed, the reporter must equal the native session,
and each selected quote must already occur literally within one string of
the title, long title, tldr or body, or within one data string on the selected
entry. This includes context and both ends of every change. A foreign hash
is checked against its own captured owner. All directly cited statements must
be resolvable and current.

The [synthetic request](../tests/fixtures/intent/record.json) uses this shape.

```json
{"statement":{"version":1,"target":"formulation","author":"codex:demo",
 "at":"2026-12-14T00:00:00Z","basis":"claimed",
 "cites":[{"role":"shaped_by","to":{"source":0,"range":[0,38]},
           "kinds":["constraint","goal"]}],"context":[],"changes":[]},
 "sources":[{"of":["turn","codex","demo",0],"path":"",
 "speaker":"person","marks_pastes":"unknown",
 "text":"Keep the export offline and write CSV."}]}
```

- Use a lowercase UUIDv4 instead of `formulation` for an entry. Supply an
  observation time in whole-second UTC. Give at least one citation. Roles are
  `shaped_by` for influence, `serves` for an outcome and `interprets` for a
  reading. A passage use takes a sorted distinct list drawn from `constraint`,
  `goal`, `preference` and `priority`, including the empty list. These are
  optional, non-exclusive labels per use. They have no precedence.
- A hash destination is `{"statement":"sha256:…"}` with empty kinds. Source
  indices address `sources` from zero. Use every supplied source, once per
  occurrence and path in the source list. Only person claims can be used on
  direct citations and change endpoints. Context takes selection objects and
  can include other speakers. A change pairs `earlier` and `later` selections
  with `relation` equal to `supersedes` for a claimed replacement or
  `conflicts_with` for an inference. Cite the later passage directly as well.
  Use `basis` of `claimed` or `inferred`. Every inference needs a nonempty
  `reading` naming the method. Duplicate keys, nulls, duplicate list items,
  unknown fields and keyed writes are refused.
- The writer replaces selections with evidence, adds the pinned subject and
  publishes one ordinary `intent-v1-<64 hex>.json` attachment with a ledger
  note and a session-stamped statement hash. The subject binds the original
  task, target, repo, commit, path and fingerprint. Hash the four formulation
  strings in order, using empty optional titles, or the pair of entry UUID
  and projected entry object with null object fields omitted. Canonical JSON
  uses sorted keys, compact UTF-8, no normalization or trailing LF, depth at
  most 64 and at most 1,048,576 bytes. The ordinary attachment limit also
  applies. No blob promotion. The result includes `statement_hash`, `subject`,
  `file` and `warnings`.
- After interruption or a commit warning, use [attachment recovery](attachments.md).
  Check the live ledger, exact bytes, hash and pin before any retry. An eligible
  identical attachment establishes publication. Commit the remaining records
  through the ordinary recovery route. Blindly refreshing the revision can
  create a different assertion. A withdrawal via `tasks detach` remains
  visible even if a file name is reused.

## Failures and recovery

A runtime refusal exits 1. JSON reports the kind on stderr. Parser usage
errors exit 2. The stdin commands keep the offending request out of errors.

| Kind | What to check |
| --- | --- |
| `intent_input` | Use a single bounded object with named fields and no duplicates. Check stdin and the selected command. |
| `intent_source` | Verify the occurrence, speaker, paste capability, range and permitted quote in the exact target. Omit a claim when its evidence is unavailable. |
| `intent_author` | Check the native session and reporter. A plain terminal without native identity can still read. |
| `intent_subject` | Verify the target and committed record, including historical notes. Preserve unrelated local edits. |
| `intent_reference` | Check the exact entry, hash or known passage, project scope and whether the referenced work is still current. |
| `intent_corrupt` | Stop and audit the file, ledger, archive, ownership and safe storage before relying on the result. |
| `intent_snapshot_changed` | A project changed during capture. Repeat the read against a stable snapshot. |
| `intent_ambiguous`, `intent_incomplete` | Use the full passage ID or address and report any remaining gaps. |

Ordinary task, ledger, revision and storage errors keep their existing
meaning. On a revision mismatch read the new record and reassess the
citation before making a new request. Check for publication first.

## Run a read-only drift sweep

The review unit is one passage against one downstream formulation or entry.
A verdict is a recommendation. Leave tasks, decisions and citations unchanged.

1. **Choose goals before looking for drift.** Record why, the review time,
   scope and revisions. Start with `tasks goals` or name goals explicitly.
   Enumerate children recursively and declared pieces through moves, including
   closed members. Keep all goal paths, deduplicate shared work and list
   exclusions and gaps. Separate unrelated prerequisites.
2. **Build the passage inventory.** Read behind each goal, member and relevant
   decision. Independently recover the original requests and clarifications.
   Mark manually recovered candidates and count uncapturable sources separately
   as unknown coverage. Use all distinct addresses for a small inventory.
   Otherwise publish a draw label and budget *k* before judging. Within each
   goal, sort by SHA-256 of the canonical array `[label,goal_id,address]`,
   break ties by address bytes and take the first *k*. Keep the frame, draw,
   skipped counts and every correction to a selected passage.
3. **Find candidates.** Read affected work and reassessments across the chosen
   scope. Also inspect uncited members and known consumers in other trees.
   Record the reason for each candidate. If necessary use the same agreed
   draw with work keys separately for cited, reassessment and uncited strata.
   Save counts and omissions. Compare project digests between reads. Recheck
   affected comparisons when a digest changes.
4. **Read back.** For each candidate recover all its roots, even outside the
   draw. Check the pinned work, later wording, sources, authority and assigned
   responsibility. Judge what applied then separately from what applies now.
   A citation can coexist with drift. Silence can be appropriate in delegated work.
5. **Report one row per comparison.** Retain all goal paths but count a shared
   comparison once. Use `fits` for positive support, `drift` for a demonstrated
   contradiction or required omission, `outside` for established non-applicability
   and `unknown` for insufficient or conflicting evidence. Track missing links
   independently. Total distinct goals, passages, work keys and comparisons,
   including unknowns, exclusions and coverage. A targeted sample gives no
   corpus-wide rate.

### Worked trace and comparison

Run `just test-one --test intent intent_consumer_trace -- --nocapture` to see
the synthetic trace with actual disposable Git pins and source coordinates.
Letters A, B, C, D, S and T denote demo tasks ending in 1 through 6.
A and B share P, “Keep the export offline and write CSV.” B also cites Q,
“Include stable IDs.” Decision D serves A and B. Task T cites D. Reading
back from T recovers both routes to P and the route to Q. The forward walk
from P returns A, B, D and T. D counts once. The unrelated prerequisite
ending in 7 stays out.

The clarification on S reports R, “Write JSON instead of CSV.”, as replacing
only “write CSV” at P[28,37). Both reads show this report. R directly
reaches only S. It puts A, B, D and T in reassessment. Inspecting A alone
shows just P. C is a child of A without a citation. Check its responsibility
before deciding whether silence about offline use matters.

For a sample with label `export-review` and *k* = 1, A selects its sole P.
For B, Q's hash begins `4c17146b2d0b` and P's begins `f0e14bd4e735`, so
select Q and record one skipped selection for B. Retain both memberships of
P and review its correction. Reading back from T brings in both P and Q
even when starting from just one.

| Goal paths and selection | Target and pin | Route or reason | Other evidence | Verdict then and now | Consequence and next action |
| --- | --- | --- | --- | --- | --- |
| A and B · P, `p-2e128e2c01603599`, turn 0 in codex demo, [0,38) | T formulation, use the full subject in `behind_T.works[3]` | T → D → A and B → P | Q, S's report of R, T says “Upload JSON with stable IDs” | If intent and scope are confirmed, drift on offline use both times. Confirming R changes the format alone. | Upload requires connectivity. Propose an offline JSON export with stable IDs. |
| A · same P | C formulation, use the requested pin in `behind_C.coverage` | Child of A, link missing | “Review deployment”, no assigned transport responsibility established | Unknown for both | Verify scope. Record outside if transport is expressly excluded. |

Use the full IDs and addresses in the trace for durable evidence. After
confirmation, P[16,23) still says “offline”. An agent's inference that the
limit no longer applies would require separate review.
