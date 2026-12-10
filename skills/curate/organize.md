# Organize unparented tasks

Work in one project's task records. Use the existing checkout and CLI. A light pass
groups work by the change that would deliver it. It leaves wording, priority and
scoping to their usual workflows.

1. **Fix the root and pool.** For the current project use the unscoped rule in
   [§2](SKILL.md#2-one-root-per-task). With an explicit prefix, use the registered
   root from the single successful `tasks resolve <prefix> --json` result and
   confirm the prefix with `tasks -C <root> where`. Run every command below with
   `tasks -C <root>`. List open records once (`list --json`): keep summaries of
   existing parents and lanes project-wide, even for a tagged pass. Select unparented
   leaves in idea, todo or blocked status with the requested tag, if any. Exclude
   lanes, parked records, live or unverifiable claims, and human waits (including
   legacy proposals from `list --pending`). Read the JSON warnings and pending
   queue coverage before using these lists. An empty pool finishes the pass.
2. **Find candidates cheaply.** Start with titles, tldrs and tags. Read full
   `show` records only for plausible matches, including the candidate parent's
   Done. Look for the same instruction section, code path or deliverable and a
   shared outcome. Keep separate asks visible. Report a cross-cutting cause as an
   observation. A theme alone leaves the tasks ungrouped.
3. **Check before writing.** Save each target's update stamp at first read.
   Immediately before an operation re-read all participants, including any proposed
   parent. Check stamps, membership, open status, live claim, park and pending
   decisions again. Leave changed, shelved, doing, held or unreadable participants
   alone and report why. If a duplicate guard calls for a proposal on a held record,
   put it in the summary only. Keep existing parents and user-arranged groups intact.
   When grouping would reinterpret a user's ask or rearrange their organization,
   present the choice. Keep writes in the chosen project. Report foreign goal
   pieces for the owner to consider under the declared-piece rule.
4. **Choose the smallest structural edit.**
   - **Standing parent.** Attach a leaf with `edit <child> --parent <parent>`
     when the parent's remit explicitly accepts this work. A finite goal with a
     fixed Done cannot take extra members, even when it edits the same file.
   - **New goal.** Propose a title, one shared Done and the exact child IDs.
     After acceptance, revalidate the whole approved set together. If any member
     fails, leave the entire group untouched and present any revised membership
     for approval. Check for an equivalent goal before creating one. Use `add` with the agreed Done and
     member list in the body. Tell its implementer to read and reconcile every
     child's Done. Attach the accepted leaves with `edit --parent`. After a partial write,
     report actual membership. Resume only outstanding edits that still match the
     approved set and pass revalidation. Return any changed grouping to the user.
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
5. **Report the result.** Confirm actual memberships, notes and closures with
   `show`. Follow [§4](SKILL.md#4-commit-per-touched-project) for the records
   written. List the project and tag, pool size, attachments by parent, goals
   created or proposed with members, duplicate survivors and undo, and cross-noted
   pairs. Give the count left alone and reasons for held or ambiguous candidates.
   Surface decisions separately from completed edits. Leave new lanes, splits and
   moves for a separate decision.
