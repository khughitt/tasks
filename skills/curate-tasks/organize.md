# Organize unparented tasks

Work in one project's task records; the one write outside them is a declared piece
on another project's goal (step 3). Use the existing checkout and CLI. A light pass
groups work by the change that would deliver it, and proposes goals for the themes
that run through the pool, so related work is visible and can be taken as a batch.
It leaves wording, priority and scoping to their usual workflows.

1. **Fix the root and pool.** For the current project use the unscoped rule in
   [§2](SKILL.md#2-one-root-per-task). With an explicit prefix, use the registered
   root from the single successful `tasks resolve <prefix> --json` result and
   confirm the prefix with `tasks -C <root> where`. Run every command below with
   `tasks -C <root>`. With `root` set to that checkout and `tag` set only for a
   tagged pass, project one open list. Keep parent and lane summaries project-wide.

   ```sh
   tasks -C "$root" list --json | jq -ec --arg tag "${tag:-}" '
     def summary:
       {id, title, tldr, tags, status, updated, parent, in_lane, child_count,
        lane, park, awaiting_user} | with_entries(select(.value != null));
     {warnings,
      parents_and_lanes: [.tasks[] | select(.lane or .child_count > 0) | summary],
      pool: [.tasks[]
             | select(.source != "curation:log")
             | select(.status == "idea" or .status == "todo" or .status == "blocked")
             | select(.parent == null and .child_count == 0 and (.lane | not))
             | select(.park == null and (.awaiting_user | not))
             | select($tag == "" or ((.tags // []) | index($tag) != null))
             | summary]}'
   ```

   Cross-check the pool with `tasks -C "$root" claims --json`. Use
   `jq -e --arg prefix "$prefix" '[.claims[] | select(.prefix == $prefix)]'`
   with the confirmed project prefix. Exclude live or unverifiable claims.
   Check `tasks -C "$root" list --pending --json` for human waits, including legacy
   proposals. Check command results, warnings and pending queue coverage before
   using the results.
   An empty pool goes directly to step 5 with zero counts. Above roughly 30–40 eligible
   leaves, limit the body reads rather than the pool: scan every summary for themes
   (step 2), then read bodies one cluster at a time, strongest first, until every
   cluster you will propose is confirmed. Leaves outside those clusters may stay
   summary-only; step 5 counts them apart. Narrowing with
   `--tag` hides themes that cross tags, so use it only when the invocation asks.
2. **Find candidates cheaply.** Start with titles, tldrs and tags. For plausible
   matches, read the body, including the candidate parent's Done. Check
   `.task.pieces` before treating a childless record as a leaf. With `id` set to
   the task being read, use this projection for candidate reads and revalidation.

   ```sh
   tasks -C "$root" show "$id" --json | jq -ec '
     {warnings, claim, park, parent, in_lane, children, decisions, source_task,
      depends_on, dependents, files, blobs, multipart,
      task: (.task | .notes |= ((. // []) | .[-5:]))}
     | with_entries(select(.value != null))'
   ```

   Read the full record when checking for a prior cross-note or when older notes
   or attachment history matter.
   Look for the same instruction section, code path or deliverable and a shared
   outcome. Keep separate asks visible. Report a cross-cutting cause as an
   observation.

   Then look for themes: groups of leaves that no single change would deliver.
   Leaves already paired by a partial overlap or a cross-note still count as
   members. A theme is worth proposing when all of these hold:

   - It has three or more eligible leaves, each confirmed from its body.
   - One sentence says what will be true once they are all settled.
   - Taking them together saves something you can name, and each member's body shows
     it: one subsystem to load, one procedure to repeat, one check or host step to
     share. Leave out a leaf whose body does not.

   A shared tag, source or filing date is a lead, and so is a kind of defect or an
   area as wide as "CLI" or "docs"; none is a theme by itself. Put each leaf in the one theme it fits best,
   and leave the rest ungrouped rather than collecting them in a miscellaneous goal.
   When an open goal already covers the theme, work from that goal (step 4). A theme
   is always a proposal: create nothing for it until the user accepts.
3. **Check before writing.** Save each target's update stamp at first read.
   Immediately before an operation re-read all participants, including any proposed
   parent. Check stamps, membership, open status, live claim, park and pending
   decisions again. Leave changed, shelved, doing, held or unreadable participants
   alone and report why. If a duplicate guard calls for a proposal on a held record,
   put it in the summary only. Keep existing parents and user-arranged groups intact.
   When grouping would reinterpret a user's ask or rearrange their organization,
   present the choice. Keep every other write in the chosen project. For the
   declared-piece check, follow only foreign links in `source_task` or `depends_on`
   with `resolved: true` and status idea, todo, blocked, doing or shelved. Read each
   distinct target once per check for its goal membership and `.task.pieces`, and
   save the foreign goal's update stamp at that read.

   A link alone makes no piece: source supplies no membership, and a piece holds
   the goal open until the leaf closes. A leaf is a piece only when it delivers part
   of the foreign goal's Done, as a standing parent's remit must accept a child in
   step 4. Leave a follow-up, a consumer of the goal's work, a leaf the goal already
   waits on through another task, or a leaf that depends on the goal as a reported
   candidate with its reason.

   Declare each piece that passes on the foreign goal yourself, without asking,
   unless the leaf is already among the goal's `.task.pieces`. Write all of one
   goal's pieces in one `edit`, since each write changes the goal's stamp:

       tasks -C <root> edit <foreign-goal> --piece <local-leaf> [--piece <local-leaf>]...

   Use the same `<root>` as every other command ([§2](SKILL.md#2-one-root-per-task));
   id routing takes the write to the owner's registered records. Never pass `-C` a
   checkout or worktree of the owner project. Change nothing else on the foreign
   record: no status, parent, dependency, reference, tag or body edit. This is wider
   than the scope skill, whose passes only note or file in another project, and only
   for pieces. Immediately before the write, `show` the goal again and skip it,
   reporting why, when its stamp changed, or it is closed, shelved, parked or held,
   has a pending decision, or has a live or unverifiable claim. A flag-based `edit`
   does not enter the foreign-claim guard
   ([ownership](../../docs/ownership.md#acquire-refresh-and-release)), so this check
   is the only guard. Report a refused write (`retired_project`, `stale_copy`,
   `task_not_found`, `validation`, `cycle`) with its error kind and do not retry it.
   Follow a `moved` refusal's new id once, giving the successor the same read and
   checks before writing. The piece also becomes a dependency of the goal. Undo it
   with `edit <foreign-goal> --rm-piece <local-leaf>`, then
   `dep <foreign-goal> --rm <local-leaf>` when the goal did not depend on the leaf
   before.
4. **Choose the smallest structural edit.**
   - **Standing parent.** Attach a leaf with `edit <child> --parent <parent>`
     when the parent's remit explicitly accepts this work. A finite goal with a
     fixed Done cannot take extra members without an accepted widening (below),
     even when it edits the same file.
   - **New goal.** Propose a title, one shared Done and the exact child IDs. The
     Done depends on what holds the group together:
     - *Shared deliverable.* One change or deliverable satisfies the members, and
       the Done describes it.
     - *Theme.* Each member keeps its own Done and can be taken alone, in any order.
       The goal's Done is that every member is delivered or dropped with a reason,
       plus any check they share. Title the outcome, and say in the body what
       batching saves. The member list is fixed unless the accepted proposal gives
       the goal a remit for later leaves. Offer a remit when the theme keeps
       receiving work, and write it into the body so later passes can attach to it
       as a standing parent.

     Present all the themes in one message, numbered, strongest first. Give each its
     title, Done, the saving, and its members by ID and title, marking those that
     cannot start yet, so the user can accept, trim or reject each one separately. When an open finite goal already covers a
     theme, propose widening its Done and member list instead of a second goal.
     `tasks ready --under <goal>` then lists the goal's ready members as a batch.

     After acceptance, revalidate the whole approved set together. If a member of a
     theme fails, leave that member out and report it, as long as three or more
     remain (for a widening, one or more). Otherwise, or if a member of a shared
     deliverable fails, leave the entire group untouched and present any revised
     membership for approval. Check for an equivalent goal before creating one. Use `add` with the agreed Done and
     member list in the body. For a widening, update the existing goal's Done and
     member list with `edit <goal> --body -` instead, keeping the rest of its body.
     For a shared deliverable, tell its implementer to read and reconcile every
     child's Done. Attach the accepted leaves with `edit --parent`. After a partial write,
     report actual membership. Resume only outstanding edits that still match the
     approved set and pass revalidation. Return any other changed grouping to the user.

     Unanswered themes do not hold the pass open: finish and publish it with them
     listed as proposals. Apply a later acceptance under these same checks, commit it
     under [§4](SKILL.md#4-commit-per-touched-project), and leave the published
     result as it is.
   - **Duplicate.** Check each ask against the surviving commitment. For an exact
     duplicate follow [the closure procedure](closure.md), including custody,
     dependencies, provenance, undo and drop-last order. The selected leaves are
     the drawn pool and the pass label is `organize pass`. Apply this mode's held
     and shelved exclusions to every write target too. The only body edit is the
     required survivor fold-in. A guarded closure stays a proposal.
   - **Partial overlap.** When two eligible leaves should be built together but
     have distinct Done criteria, keep both open. Use `note` on each naming the
     other ID, the shared edit and each distinct ask. Check for the existing note
     on each side first, including after an interruption. Association alone creates
     no prerequisite.
   - **Maintenance handoff.** When an eligible task has a concrete maintenance
     suspicion, such as a premise that may have expired, apply the write checks in
     step 3. If the task already carries `needs-curation`, reuse its flag and check
     the notes for the reason. Otherwise record the reason and flag it for sampled
     maintenance:

         tasks -C <root> note <id> "Check whether the filter added in <commit> covers this request."
         tasks -C <root> edit <id> --tag needs-curation

     Add the tag after the reason note succeeds. If the note already gives that
     reason, reuse it. Report an incomplete handoff if either write fails. For a
     task you cannot safely write, give its ID and the reason in the summary.
5. **Report the result.** Confirm actual memberships, notes and closures with
   `show`. Follow [§4](SKILL.md#4-commit-per-touched-project) for the records
   written in each project, including the owners of foreign goals given a piece.
   List the project and tag, pool size, attachments by parent, goals
   created or proposed with members, themes rejected or still unanswered, duplicate
   survivors and undo, and cross-noted pairs. List each foreign piece declared (goal id, leaf id, owner prefix, whether
   the dependency was new) apart from the candidate pieces skipped, each with its
   reason. Count the leaves left alone in two parts, body read and summary only, and
   give reasons for held or ambiguous candidates.
   Surface decisions separately from completed edits. List the tasks flagged for
   sampled maintenance and their reasons. Leave stale closures to sampled
   maintenance. Leave new lanes, splits and moves for a separate decision; name a
   theme that looks like a standalone effort as a lane candidate.
6. **Publish** under [Publication](SKILL.md#publication) as `organize`.
   Use `filters: ["tag:<name>"]` for `--tag <name>`, otherwise `filters: []`.
   Count eligible local leaves after filtering,
   leaves selected for consideration and those actually assessed. A leaf read only
   by its summary is selected, not assessed; give the number in `limits`. Explain
   narrowing and failed revalidation. Record verified membership changes
   apart from proposals and skipped edits, including partial group writes. List
   rejected themes with their members in `coverage.native`, so a later pass can
   check them before proposing the same theme again.
   Count changed leaves once. New parents and foreign goals add no reviewed
   units. Omit foreign item details from this project's result. Preserve
   an empty pass with the snapshot, selector and empty result as evidence.
