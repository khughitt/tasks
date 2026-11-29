# Sweep the scope review queue

Start an attended session with `/scope --sweep [--limit <members>]` or
`$scope --sweep [--limit <members>]` on Codex. Use sweep mode by itself. Explicit
ids, `--tag`, and `--project` select ordinary passes in [SKILL.md](SKILL.md).

Before dispatch, require a positive whole-number member limit from the user. If
they omitted it, ask once. The user chooses the harness and its subscription
headroom. Use a subscription with paid overflow disabled, or follow the project's
spending rules for a separately authorized run with an enforced spend bound.
The member limit bounds reviewed tasks. Token use can vary with evidence and retries.

## Select and review clusters

1. Read `tasks list --needs-review --all-projects` in JSON. Fix the eligible pool
   to the ids returned and group them by the project prefix of each canonical id
   (everything before the final hyphen). Report any project the read could not
   cover. If the read fails, report the error and skip dispatch.
2. Visit projects in prefix order, one cluster per project per round. In each
   project select the first eligible tier and a bounded cluster using
   [§1 of SKILL.md](SKILL.md#1-select-and-fix-the-root). Read only enough current
   task information to choose the cluster and exclude claimed or unverifiable
   members. Recheck that selected ids still appear in that project's
   `tasks list --needs-review --project <prefix>` before dispatch. Leave ids
   that have left the queue for a later sweep.
3. At each cluster boundary check the turn's limits using `hq pause status`
   where available. Count distinct members with a written verdict from this
   sweep. Start the next cluster only if every selected member fits within the
   remaining limit. Stop dispatching when that cluster would exceed the limit,
   the pool is exhausted, or a turn limit requires a stop. If the harness has
   no subagent tool, report that requirement and skip dispatch.
4. Dispatch one fresh subagent at a time. Give it the loaded `SKILL.md` path,
   project prefix and exact ids, and ask it to run the ordinary scope pass
   with `--project <prefix> <ids...>`. The worker fixes its root and follows
   §§1–7, including [§6 revalidation](SKILL.md#6-revalidate-write-and-record)
   and the stage, profile and cross-project write rules. Its initial read
   also checks current queue eligibility before it treats an id as an explicit
   member. The worker opens named decisions under `origin: scope` and leaves
   answers to the controller after the user replies.
5. Wait for that worker to finish before dispatching the next. Ask it to return
   its [§7 summary](SKILL.md#7-summarize-and-rerun), the task id and UUID of
   each decision it opened, its session id and observed token use if available.
   Count written verdicts, including those that landed before a partial failure.
   If the report is incomplete, reconcile the selected ids against their stamped
   verdict notes and named decisions before dispatching again. If the count
   remains uncertain, stop dispatching and report the gap. Attempt each pool id
   at most once per sweep. A later invocation reads the queue afresh, so recorded
   verdicts and pending decisions determine what can re-enter it.

## Present and apply one decision batch

After dispatch ends, read `tasks list --pending --all-projects` in JSON. Check
`coverage` and warnings. Report any coverage gaps or read error. If a hard
turn pause forbids a fresh read, report the pause and refresh on resumption.

Summarize members reviewed and what stopped or remains. Carry forward the workers'
handoff links, lane actions and unresolved lane candidates, and failed or
uncommitted writes, including cross-project results. Use the queue for named
decisions.

Present all open named decisions with `decision.data.origin == "scope"`,
including older ones, in the queue's order. Show each task id, decision UUID,
kind and exact `decision.data.text`, marking those opened by this sweep. For each
drop, use one `tasks show <id>` response for the current title and body and the
matching open decision's `seen_scope`. Present that scope in the batch or link to
its exact version, flag any reported change since the proposal, and save the
fingerprint with the displayed row. If you cannot establish that match, leave the
drop pending and say why. When there are decisions, ask for one reply covering the
ones the user wants to answer.

Apply only the explicit answers in that reply, against the UUIDs and task
scopes shown in the batch. An explicit approval of every displayed drop covers
those displayed UUIDs. Omitted or ambiguous answers leave those decisions open.
Use the user's exact words as answer text. Resolve each task's registered root
and run the matching command there:

```sh
tasks -C <root> decision answer <id> <uuid> --accept '<user text>' --seen-scope <displayed token>
tasks -C <root> decision answer <id> <uuid> --decline '<user text>'
tasks -C <root> decision answer <id> <uuid> --reply '<user text>'
```

Use `--accept` and `--decline` for drops and `--reply` for questions. Bind drop
acceptance to the fingerprint from the batch the user saw. If the scope has
changed, show the current scope for a new decision by the user. Inspect each
result and its warnings, and report refusals or uncommitted writes by task and
decision. Successful answers remain effective if another answer fails.

The queue and per-task verdicts and decisions are the resume record. If the
session ends before the user replies, run a fresh sweep when the user next
invokes it and show the still-open decisions in that batch.
