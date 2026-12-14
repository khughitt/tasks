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

For example, add these flags to the task-filing command and cite `[ref:brief]` in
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

Kind is a descriptive free label; it changes no behavior. `manifest` and `receipt`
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
Use `tasks list --plan <stored reference> --status done` to find completed steps
across parents; list/search compare the stored value exactly and never fetch.
`tasks docs [--kind spec|plan|brief|handoff|note]... [--search "<phrase>"]` lists the
project's working documents (its spec and plan directories and `docs/notes`, under
`records`) with every task that links each one; `--all-projects` widens it. Use it to
find a moved spec or brief before filing a new one.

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
