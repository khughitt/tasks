# tasks: prefix renames and retirement

Part of the [tasks skill](SKILL.md). Read this file when you run `rename`, `--adopt`, `migrate`, `retire` or `unretire`, move a checkout, or reclaim a retired prefix.

## Prefix renames and recovery

`tasks rename <old> <new>` renames a prefix; retired names resolve while registered.
Read [rename and recovery](../../docs/project-operations.md#prefix-rename-and-adoption) and `tasks rename --help`
before using it. Never rewrite a dependency's prefix with `--on` then `--rm`:
the names identify the same task, so that removes the dependency.

Tools map ids and paths through renames and moves with
`tasks resolve <id|prefix|path>...` (or `--stdin`), never by parsing `projects.toml`
by hand. Before moving a checkout, run `tasks init --prefix <p> --force` there
on every host while the old root and storage still exist, so storage is recorded.
For a detached project, use `tasks init --prefix <p> --records <records-root> --force`
instead, preserving its records pairing. After the move, run that same command in the
new checkout on each host: the first rewrites the synced `[checkout] path`, the others
re-point their registries.

Adopt a rename already synced from another host with `tasks rename <old> <new> --adopt`
before starting work there. For a detached project, rename moves
`<records-root>/<old>` to `<records-root>/<new>` and updates the registry pairing;
commit it with `tasks commit --project <new>` using the completed receipt.
On the second host, `--adopt` pairs the directory already renamed by sync.
With retained history, upgrade every participating reader before creating lineage
config and keep one coordinated writer through rename/commit/adoption. Source
config, task histories and protected evidence (including multipart manifest
declarations and members) must be committed/verified; pending or uncertain
retention operations, malformed operation/checkpoint/`retention resolution:`
envelopes and unsupported item versions still block rename, while malformed plain
`retained:` item notes carry over unchanged. Rerun an interrupted rename
using its frozen inventory; never rewrite old requests/checkpoints, detach protected
artifacts or recreate an edge from today's HEAD. Hook-time check validates the
source at its pinned commit and destination from the live configuration. Current
operations use current IDs; unchanged old completed requests replay only dated
results through verified lineage. Generated single-file and multipart
task-attachment manifests resolve at the moved attachment path; payload paths and
external manual manifests stay literal.
Rehearsals must isolate both `XDG_CONFIG_HOME` and
`XDG_STATE_HOME` so no live registry or park is touched. `git checkout .` alone is
not an undo; follow the [manual rollback procedure](../../docs/project-operations.md#prefix-rollback).

To reclaim a retired predecessor's prefix, first rename the retired project
`<pred> -> <pred1>` and commit its receipt, then rename its live successor
`<succ> -> <pred>` and commit that receipt. Use `--explain` before Step 2. The
predecessor must be reachable, settled and committed, with disjoint task suffixes;
keep retired provenance and task records intact. If its retired successor names
an older alias of a successor renamed again before handoff, the operation refuses:
only the immediate former successor prefix is shared with fresh hosts. Existing
hosts adopt Step 1 before Step 2, including when both changes arrive in one sync. Fresh hosts register the
two final projects in either order: init imports required `[predecessor]` fields
`prefix`, `successor_alias` and `suffixes`, installing the former successor alias.
A conflicting alias, live key, group or predecessor owner refuses without mutation.
Missing host aliases are diagnosed by `check` and repaired with `init --force`
(include `--records <records-root>` for detached storage); conflicting ownership
is never stolen. Literal `<pred>-<old-suffix>` routes to `<pred1>`, while alias
`<succ>-<old-suffix>` and bare old suffixes remain not found in the new project.
Further renames of either handoff participant refuse under the single-handoff
limit. A retired rename also requires its declared successor registered and
reachable so shared configuration can establish whether the bound applies.
`unretire` enforces the same bound for retired projects, preserving the shared
successor evidence. Ordinary pre-handoff unretire remains available. See the [two-step handoff](../../docs/project-operations.md#reclaiming-a-retired-predecessors-prefix).

## Retiring a project

A project that is over declares it. With a successor, migrate the open work in one list:
`tasks migrate --to <succ> --draft <file>` writes an entry per open task. Fill every
decision yourself: `carry`, `drop` or `close` with a `reason`, plus the keys a refusal
asks for (`parent`, `rm_depends`, `release`, `links = "drop"`, `body`). Run
`tasks migrate <file> --explain --pretty` until it has no refusals and show it to the
user, who checks it. Commit the list in the source records (recommended
`docs/notes/<date>-<prefix>-succession.toml`) and run `tasks migrate <file>`. When it
completes, inspect the paths `--pretty` lists under `affected paths`, grouped by records
directory. A project without `[git] commit` leaves its paths to you: commit them from it
(`tasks commit <id>...`) while both projects still accept writes. Only then run
`tasks retire --successor <succ> --reason "<one line>"` and commit
`tasks/.config.toml`; a retired project refuses task commits. Rerun the same `tasks migrate <file>`
after any interruption: while pending, both projects are frozen except the exact repair
commands a refusal names, and the run is forward-only (no rollback). The freeze holds only
on the host running it, so keep other hosts from writing to either project until the run
completes and its records have synced. If the journal is lost mid-run, the refusal names
what is unfinished; follow [journal-less successor recovery](../../docs/project-operations.md#journal-less-successor-recovery).
A journal lost right after attachments were copied, before any record was written, reruns
as fresh; `tasks check` then reports the first run's copies as `attachment_orphan`: detach
or remove them. Without a successor, settle each task (close or drop it, or move one with
`tasks move <id> --to <prefix>`; re-file with `--source <old id>` when it should change), then
`tasks retire --reason "<one line>"`
in its registered checkout. Ordinary task writes are refused afterwards with
`retired_project` from every checkout; lifecycle rename/adoption, verified completed
rename-receipt commits and explicit config commits remain available. `unretire`
removes ordinary retirement subject to the handoff bound above.
Its ids keep resolving, `--all-projects` and `--group` reads leave it out, and `--project` reads warn. The project lifecycle
runbook in ops has the whole procedure.
