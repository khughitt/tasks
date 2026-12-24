# tasks: task references and documents

Part of the [tasks skill](SKILL.md). Read this file when you add or edit `--ref`, `--spec` or `--plan` links, read a document with `tasks doc` or `tasks docs`, or run brainstorming or writing-plans.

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

For example, where flat notes are prescribed, add these flags to the
task-filing command and cite `[ref:brief]` in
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

For execution reports, follow [Artifact placement and retention](retention.md#artifact-placement-and-retention)
when choosing a target.

A named reference navigates to current content; it does not pin historical bytes.
For a review or checkpoint, separately pin the records repository, commit, path
and byte hash, or the attachment's task, exact name and byte hash. Preserve those
versions; a missing or mismatched historical artifact is a recovery failure, not
permission to substitute today's file. See [Artifact placement and retention](retention.md#artifact-placement-and-retention).

The CLI accepts a free kind label. Discovery uses the path. The working document
standard below requires matching kinds for its paths. `manifest` and `receipt`
need no CLI change and grant no validation or publication exemption. Suggested vocabulary:
`brief`, `spec`, `plan`, `report` (findings, probes, spikes, diagnoses, audits, runs),
`review`, `ledger`, `handoff`, `retro`, `runbook`, `guide`, `decision`, and artifacts
`dataset`, `image`, `log`, `trace`, `transcript`.

On pickup, `tasks show <id>` presents the document inventory, including required
rows in reading order; `tasks doc <id>` lists the same inventory alone.
`tasks doc <id> <name>` reads `spec`, `plan`, a reference handle or an attachment by
name. A name that reaches two different documents refuses as `ambiguous`; select one
with `ref:<handle>`, `files:<name>`, `--spec` or `--plan`. Directories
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

## Choosing a working document

Check the profile, project instructions and permission for this content first.
Use only authorized private records for the routes below. If unavailable, follow
[retention](retention.md#artifact-placement-and-retention) where permitted or stop.
Keep specific destinations, historical paths and prescribed bundles. Specs, plans,
runbooks, task notes, decisions in the tracker, attachments and evidence retain
their own contracts. Moving existing documents needs separate authority.

Check for the following line in the project's own guidance outside generated regions.

> Private working documents follow ops working-documents version 1.

Without it keep existing authorized homes, including `docs/notes/` where prescribed.
With it, [resolve ops and verify the project](commits.md#working-document-check)
and read `$OPS_ROOT/docs/working-documents.md` for v1 templates, content and checks.
Verify installed discovery, guidance and checker support before switching paths.
Keep unmatched documents in their authorized home and propose a kind with an example.

1. **Choose the owner first.** Find or file the task in this project. Use its real
   canonical ID. For a new standalone account of work use
   `docs/process/YYYY-MM-DD-<kind>-<task-id>-<slug>.md` with the author's local
   creation date and `brief`, `handoff`, `report`, `review`, `decision`, `receipt`,
   `ledger` or `retro`. Use lowercase ASCII letters and digits with single
   hyphens between words. For a collision or another round pick a distinct slug
   and unused handle. Check files and pending outputs before creating anything.
2. **Declare before writing.** Use the exact records-relative path and matching
   kind on the owner. Replace the example ID, date and topic with the real ones.

       tasks edit demo-123abc --ref 'report (output, kind=report): docs/process/2026-12-14-report-demo-123abc-cache-cost.md'

   Write one H1 and put `Owner demo-123abc` in the first paragraph below it,
   substituting the actual ID. Follow the standard's content requirements.
   On edits keep the original date, path, kind, owner and handle. Never overwrite
   a different record. Other tasks may link an existing file as input.
3. **Check before committing.** Follow the [committer's procedure](commits.md#working-document-check)
   for both new directories. Verify the inventory with `tasks doc <id>`, the
   contents with `tasks doc <id> <handle>` and the kind with `tasks docs --project <prefix>`.

**Reviews.** Typed rounds go only to `review record` attachments. For other
reviews with a required workspace, use its unique report. In adopters only
standalone reviews outside both routes use the dated `review` path ending
in `-report.md`. In every project give dispatched files unique
`<slug>-report.md` names avoiding report, summary, findings and analysis as
prefixes in any case. Without an authorized reviewer destination, the controller
persists the returned report once in the authorized home. Preserve earlier rounds.

**Maintained subjects.** In adopters declare outputs as above and use the ops
templates with exact quoted `kind` and `subject` fields. Use the template headings
and refresh rules. Subject pages have no process owner paragraph.

- Use `gene` for `docs/entities/gene/<symbol>-hgnc-<digits>.md`, key `hgnc:<digits>`.
  Use the lowercase approved symbol and ID from a named SHA-256-pinned HGNC
  release. Link both ways with `docs/entities/gene/index.md` (`guide`, no fields).
- Use `dataset` for `docs/entities/dataset/geo-gse<digits>/index.md` even for one topic
  and for each sibling `<slug>.md`. Give topics and index the same `geo:GSE<digits>` key
  and links both ways. There is no cross-series index.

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
Use `tasks doc <id> plan` or `spec` to read the selected body through the same
resolver, including linked projects and worktree/main-checkout fallback.

**Publish before linking.** The hook on an automatic record commit resolves links in the
staged records, then code main, never in your code worktree. A `--spec`, `--plan`,
`--step` or `input`/`context` `--ref` that resolves for you can therefore still be refused
there as `doc_missing`, `step_missing` or `ref_missing`. Order the work by where the
document lives:

- **Detached, new working document:** write it in records and commit it together with
  every new record the link involves: `tasks commit <id> <parent-id> <doc-path> -m "<msg>"`.
  A new child committed without its new parent fails `dangling_parent`.
- **Detached, document tracked in the code repository:** when a code branch adds or
  changes the document or a plan heading, merge that into code main before linking it.
  If the link is already written, finish its refused commit after the merge with a
  record-only `tasks commit <id>`.
- **In-tree:** write the document and its spec, plan and step records in the task
  worktree, using records-relative paths, and merge them together. Never pass a
  `.worktrees/<name>/…` path from the main checkout: `--spec` and `--plan` refuse it,
  and a `--ref` that takes it fails `check` with `ref_missing` once the worktree is gone.

Use `tasks list --plan <stored reference> --status done` to find completed steps
across parents; list/search compare the stored value exactly and never fetch.
`tasks docs [--kind <kind>]... [--search "<phrase>"]` lists records paths with
linking tasks. `--search` matches title, body or filename stem, so a creation day or slug
finds a dated record. Use `--all-projects` to widen it. See [all kinds and locations](../../docs/documents.md).
For recent work scan the `docs/process/` rows in `tasks docs --pretty` by name.
Newer creation days sort last within those rows. Flat `docs/notes/*-brief.md`
and `*-handoff.md` retain their kinds. Other flat notes, including older reports
and reviews, remain `note`. Filtering by report or review emits one coverage
notice. Include older candidates with `tasks docs --kind report --kind review --kind note`.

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

      tasks add "<short title>" --tldr "<one-line outcome>" --parent <id> --plan <topic> --step "Task N: <full heading>" --complexity <level> --process <value>

  Choose both fields explicitly on every step child. Use `--process direct` when
  the reviewed plan settles the work; a child that still needs design is planned.
  A plan is evidence for a lower complexity rating, not a guarantee; `check` warns
  on an open step without a rating and a doing record without process.
  `tasks check` warns on any heading left without a task; a moved tombstone neither
  draws that warning for its plan nor covers a heading, and a plan whose linking
  tasks are all closed with no step (executed inline) draws none. When a step is
  delivered by a task that cannot link it (one in another project, or one already
  holding another step), add `tasks note <goal> "step owner: <owner-id> Task N: <full heading>"`
  on the plan's linking task; `step owner: none Task N: <full heading>` retracts it
  on that task. An id merely written in a heading never counts as its owner, and
  the plan file is never edited to record one.
- **executing-plans / subagent-driven-development**: `tasks start` a step before implementing, `tasks done` when its commit lands.
- Plan headings are the drift contract: renaming or removing a heading under an open task fails `tasks check`. Update the task in the same change.
