# tasks: record commits

Part of the [tasks skill](SKILL.md). Read this file when a write warns `commit_deferred:`, `commit_failed:`, `commit_unavailable:` or `cleanup needs attention:`, a hook refuses a record commit, a lock wait prints, or you run `tasks commit`.

### Working document check

The committer checks the complete resulting records tree immediately before
adopting [working documents v1](references.md#choosing-a-working-document)
and before **every** `tasks commit` that adds, edits, moves or deletes files
under `docs/process/` or `docs/entities/`. Include combined document and task
commits, deferred commits and retries. This is a manual check.

1. Run `tasks where --json` from the chosen project. Require a registered project,
   set `PREFIX` to its canonical prefix and check its records location. Resolve
   `tasks resolve ops --json` once. Require one resolved result for `ops` and set
   `OPS_ROOT` to its `root`. Verify `tasks resolve "$PREFIX" --json` resolves that
   exact prefix and records root. Stop on errors, missing roots or mismatches.
2. Check `python3 -c 'from markdown_it import MarkdownIt'`. Stop if unavailable.
   Finish the proposed tree on disk including related indexes and owner outputs.
   Ensure the intended commit will contain the changes the check depends on.
   Run the registered checker by explicit path.

       "$OPS_ROOT/bin/check-working-docs" --project "$PREFIX"

3. Record the command and result on the owning task with `tasks note <id> --stamp "<command and result>"`.
   Only silent exit 0 passes. On failure include diagnostics, stop the commit,
   correct and rerun. Rerun and record after any document or reference edit,
   even a typo. Then commit by the paths below. Inspect exit status and warnings.

For a rehearsal add `--records DIR` with a complete proposed copy including
`tasks/.config.toml`. It still reads registered task references. Check the actual
resulting tree at commit time. Check fragments and evidence separately.

### Record commits

Prefix and records commit-lock waits print stderr notices after 2 seconds and
then at most every 30 seconds, identifying the scope, known records location and
lock path. Linux holder PIDs are advisory `/proc/locks` snapshots, followed by the
holder's command (`cmd=`), the deepest single-chain descendant it is running
(`running=`, the phase, such as a pre-commit check) and the count of blocked
writers including this one (`waiters=`; not a queue position, since flock is not
FIFO). Unavailable observations grant no permission to steal a lock or kill its holder. One acquired
line follows a displayed wait notice. Diagnostic failure never enters JSON
warnings or blocks publication. Prefix locks still span the operation, including
payload inspection, so same-prefix writers remain serialized.

Set `[git] commit = true` in `tasks/.config.toml` to opt in; absent or false keeps manual commits.
Each write commits the records and attachments it wrote, plus whatever the repository's own pre-commit hook stages, once per git working tree. Staging another git process makes while the commit runs can land in it.
Configuration changes (`init`, `retire`, `unretire`) are not committed automatically; commit `tasks/.config.toml` with `tasks commit tasks/.config.toml -m "chore(tasks): update config"`. `init --records` warns when it left such a config uncommitted.
`commit_unavailable:` means git is missing or the root is outside git.
`commit_deferred:` means staged changes, detached HEAD, an in-progress git operation, or a newly linked records document absent from the git index prevented the commit; clear the cause first (for an uncommitted linked document, run the named combined `tasks commit <id> <doc-path> -m "<msg>"`, or commit the document first and then `tasks commit <id>`). Name a new parent record in the same command: a child committed alone fails `dangling_parent`.
`commit_failed:` means a git operation or hook failed; resolve the cause, using [Record-commit recovery routes](#record-commit-recovery-routes) below for a refusing hook. For `doc_missing`, `step_missing` or `ref_missing` on a document that exists only on a code branch, follow **Publish before linking** in [references.md](references.md#document-links-and-reads).
A successful write still exits 0 when its commit is skipped or fails; read its warnings.
`cleanup needs attention:` means cleanup failed or the index could not be checked; inspect the named paths and index before retrying.
`tasks commit [--project <p>] [<id|path>...] [-m <msg>]` commits under the repository's `.commit-<common_hex>.lock` regardless of `[git] commit` and exits 1 when it cannot commit:
- `tasks commit <id>...` commits only the named tasks (`tasks/<id>.md` and `tasks/files/<id>/`) with default message `chore(tasks): commit <ids>` (or `-m <msg>`); use it after a `commit_deferred:` or `commit_failed:` warning so unrelated uncommitted tasks in the same project are not swept in.
- `tasks commit <path>... -m "<msg>"` (or combined `tasks commit <id>... <path>... -m "<msg>"`) commits records-relative working documents (such as `docs/specs/<name>.md`, `docs/plans/<name>.md`, or `docs/notes/<name>.md`, or an absolute path under `records`) under the same repository lock; `-m <msg>` is required whenever any path target is given. Commit a new records document before linking it with `--spec`, `--plan`, or an `input`/`context` `--ref`, or commit both together with `tasks commit <id>... <path>... -m "<msg>"` (automatic record commits defer rather than committing a record whose newly linked document is absent from the index). Prefer `tasks commit <path>... -m "<msg>"` over raw `git -C <records> add`/`commit` in shared records repositories so document commits serialize cleanly with concurrent `tasks` writes.
- `tasks commit` with no targets sweeps every uncommitted file under `tasks/` into one commit.
- After a rename, use `tasks commit --project <new>` with no targets: its completed receipt verifies and commits only the owned source/target paths, including detached directory deletions. A failed verification or commit retains the receipt for retry. A retired project's completed rename permits this receipt commit; ordinary task writes remain blocked. A handoff commits the predecessor config too when it shares the records Git repository; for separate repositories follow the warning's explicit predecessor config commit command.

### Record-commit recovery routes

A record-only commit still runs content checks, and those read the working tree and
the host's tasks registry, not the commit, so it can be refused for content it does
not contain. Never bypass the hook or carry the record by patch; name the check and
paths and ask the user, parking `--waiting-on user --reason decision` until they answer:
- Failure committed in HEAD: on an explicit work-in-place instruction, repair it in
  place, commit the repair by pathspec (`git commit -m "…" -- <paths>`) so the staged
  record stays out, then commit the record and create the worktree.
- Unrelated uncommitted edits (someone's draft): with their consent, `git stash push --
  <paths>`, commit the record, `git stash pop`; confirm the commit holds only the record,
  since a hook may regenerate and stage a guide the stash left clean. Never edit or
  commit their draft.
- A cross-project reference whose project is unregistered or unreachable on this host:
  register or sync that project, then commit.
