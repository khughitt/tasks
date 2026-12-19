# Publish and back up committed records

Type: guide; document types 1.

## Rehearse cutover to a single records checkout

Use disposable repositories and isolated host configuration to exercise the
entire sequence before scheduling a live move. The live operator needs a
separate grant for the exact paths, executables, remote destinations,
writer freeze, service operations, retry allowance, and rollback. Keep the
GitHub publisher and encrypted Drive job independently usable while the
move is pending.

Before asking for the live grant, record the combined peak session count,
then check host headroom and the available build and test budget with
`host-load` and `host-budget`. If the real peak exceeds the rehearsal, repeat
the relevant load trial at that count. Resolve the effective installed
executables, the existing authenticated session route, and each rollback
preimage before the freeze. Bind the same paths to the authorization request.

### Freeze and bind the inventory

1. Record the resolved checkout and installed binary for each host and profile.
   Inventory the actual session start and resume paths, test recipes, Git
   aliases, hooks, maintenance tools, document readers, and attachment routes.
   Check both independent in-tree and linked routes. For an in-scope project,
   the client starts its harness and editor on the authority through the
   existing authenticated session. Record how each entry point is proved or
   disabled. A required route with no controlled path blocks cutover.
2. Freeze record writers and direct editors, registry automation, and index
   sweep and retention on both hosts. Account for grants and every open claim
   and park. Keep a quiesced claim as historical evidence. Re-establish an open
   park only after checking the target host and worktree, quiet predicates,
   revision pin, and linked decision against the new authority. Assign an owner
   and repair action to an unresolved park.
3. Pin both source views. Record the worktree and index, pending drafts and
   conflict copies, active and retired project directories, task IDs, documents,
   attachments, code checkout commits, registries, and host-local state.
   Record every durable ref name, object ID, class, and consumer. Account for
   the legacy index-recovery refs by class and preserve their full inventory,
   saved indexes, and manifests. Recover a representative index in isolation.
4. Inspect both retention journals. An incomplete or unknown batch that
   includes records, including a mixed batch, stops the move. Under the
   applicable retention grant, reconcile it with the recorded scopes and
   verify its outcome before excluding the records repository. Retain the
   original journals and the disposition, and prove ordinary synced
   repositories still receive coverage on both hosts.
5. Bind the version-1 manifest to both host views. Include the old and candidate
   roots, source commit, each preserved ref, registry and state capture hashes,
   every project and route disposition, the paths and hashes of the rollback
   inputs, and the hash, owner and decision for every ambiguous item. Keep the
   frozen image and verified copies on storage outside the active synced path.
   A missing, unreadable, or ambiguous item holds the next phase.

### Establish and verify the candidate

1. Restore the reconciled source on the authority's local storage. Verify Git
   object connectivity, the full task, document and attachment inventories,
   and each pinned ref. Place the old images and index-recovery evidence
   outside the synced root. The former path must stay absent. The index guard
   and sweep should exclude both the archive and the new checkout while
   retaining normal coverage of an unrelated synced repository. Check both
   inventories used by retention, including saved records and repository refs.
2. Re-pair each existing moved detached registration with
   `tasks init --records <new-root> --force` from its code checkout. Preserve
   independent registrations and the disposition of every catalog-only and
   retired project. On the client, unregister each moved project with
   `tasks unregister <prefix>` before enabling the guard. Preserve its checkout,
   common Git directory, and prior aliases in the descriptor. Check the
   inventory after this step, since unregister removes the registration and
   its location history.
3. Verify the client can still resolve a private linked project and start its
   profile with the authority unavailable. Install the [records route
   descriptor and enrollment marker](configuration.md#single-host-records-routing)
   under the freeze and verify the deployed ingress bindings. Refuse old paths,
   old aliases, and an enrolled host with a missing descriptor. Confirm
   catalogue discovery cannot register the archive and `records-migrate`
   cannot fetch or merge into the former store. Run the independent test and
   commit routes using the actual installed launchers.
4. Check the candidate source, main, effective push URL, and reviewed private
   seed paths in the backup configurations. Pin the final candidate after its
   pairing edits land. Verify both backup destinations against it. Restore a
   capture from the new source into a cold checkout. Verify the exact object
   ID and readable bytes of a private pin absent from the GitHub copy. Keep
   the cutover snapshot and approved private refs out of rotation until verified
   equivalent custody exists. Keep separate verification for attachment blob
   recovery and the previously qualified scheduled push and Drive backup.
5. When a handoff depends on client-only code or a file, record the intended
   checkout and full commit or attachment SHA-256. Verify it against the
   authority's input. Transfer missing authorized bytes through the authenticated
   session into private staging and verify again before use.

### Reopen or roll back

Before admitting writers, read both routes against the same authority and
verify the disposition of every park and all backup receipts. If the candidate
fails before any new write, restore the routing preimages and verify the old
authority from both hosts. Reopen it alone.

If a new write or direct draft save has occurred, freeze the new route. Save
the newer committed head, index, and draft bytes, recording and verifying their
hashes. Reconcile them into the chosen rollback authority, then confirm the
newest data from both clients before reopening that authority. If a session
disconnected while writing, inspect the exact operation before retrying.

After a separately approved live cutover, observe 48 hours of normal work
before closure. Correlate each successful write with the next successful read
from each connected client. Require successful reads and writes from both
clients on each day, working backup receipts, and zero stale reads or lost
bytes. Count connected obstruction once per client for overlapping delays
and keep it within 5% of connected client time. Report offline time separately.
Invoke the approved rollback or recovery decision when a gate fails.

## Publish to the private Git origin

Use `tasks records push --config <path>` from the designated publisher. The
scheduled and operator-triggered invocations use the same configuration and
publisher lock. The host-local TOML needs these fields.

```toml
host = "publisher-hostname"
source = "/path/to/records"
state_dir = "/path/to/private/local/publisher-state"
origin = "git@github.com:owner/private-records.git"
```

Set up the state directory outside the synced storage, owned by the publisher
with mode 0700. Bind the exact effective fetch and push URL of the approved
private `origin`. Use non-interactive Git authentication. Keep credentials in
the host credential configuration.

The runner pins committed `main`, imports it into its private bare Git directory,
and verifies connectivity in both source and staging. Git's pre-push policy sees the source checkout
identity while its object and tracking operations use staging. The runner
checks the effective URL in both contexts and freezes transport configuration
for the run. The pre-push guard checks the effective destination and the Git
server’s advertised ref before sending only the pinned commit to
`refs/heads/main` with normal fast-forward protection, and confirms the
destination independently after the push. Drafts, tags, the source index
and source tracking refs stay outside the transfer.

A successful run writes `push.json` atomically in `state_dir` and returns the
same JSON receipt. Version 1 contains `version`, `status` (`published` or
`already-current`), `ref`, `revision`, and the UTC `checked_at` time. After the first receipt, the result
includes `previous_confirmation_age_seconds`. Failed attempts include that
age in the error when a prior receipt exists.
A rejected or unconfirmed push preserves the previous receipt. The failure
names the Git phase and exit status. After a timeout or refused update, inspect
the source and remote tips and the applicable hook or authentication policy
before triggering another run.

During the shared-checkout phase, route manual publication through the same
publisher. Activate the timer only after checking the real source, effective
destination, staged pre-push policy and first outgoing revision on the
designated host. Confirm the timer's journal and verify a scheduled receipt.
To stop publication, disable and stop the timer and stop any still-running
publisher unit.

## Pack the records repository

Record commits turn off Git's automatic maintenance, so a scheduled job packs the
loose objects they leave. On the host that holds the records checkout, an hourly
user timer runs this in the repository root.

```sh
git repack -d -l -q --geometric=2 --write-midx
```

The command needs no records lock. Commits, publication, backup and reads can run
beside it. It packs every loose object, including unreachable ones, and removes
only files whose objects are in a new pack. An interrupted run leaves the existing
objects in place, and the next run picks up the work.

Use this command, not `git maintenance run --task=geometric-repack`. When that task
rolls every pack into one, it deletes unreachable objects older than
`gc.pruneExpire`, two weeks by default. It also exits 0 without packing when an
abandoned `objects/maintenance.lock` exists. A plain `git commit` in the records
repository can start the same task, and packing puts unreachable objects where it
can delete them. Before enabling the timer, and in any checkout restored from a
backup, turn the expiry off.

```sh
git config gc.pruneExpire never
```

A run fails with exit 128 while another Git process holds
`objects/pack/multi-pack-index.lock`. The unit retries, then stays failed. If the
lock persists, confirm that no Git process is using the repository before removing
it. The next hourly run then recovers the unit. To run it sooner, clear the start
limit first.

```sh
systemctl --user reset-failed records-pack.service
systemctl --user start records-pack.service
```

`git count-objects` shows whether packing keeps up. The host's health check reports
more than 6,700 loose objects as overdue, and any `gc.pruneExpire` other than `never`.

## Back up to encrypted Drive

Run `tasks records backup --config <path>` from the designated backup host.
The daily user timer invokes the same command. Create its state directory on
private host-local storage with mode 0700. Provision a dedicated, initially
empty `records-backup` directory in the encrypted rclone remote. Keep the backup
configuration away from the attachment namespace. This example uses
illustrative byte limits.

```toml
host = "publisher-hostname"
source = "/path/to/records"
state_dir = "/path/to/private/local/backup-state"
remote = "records-crypt:records-backup"
quota_remote = "drive"
rclone_config = "/path/to/host-local/rclone.conf"
reserve_bytes = 107374182400
capacity_bytes = 34359738368
rolling_retention = true

[refs]
"refs/tags/historical-document" = "0123456789abcdef0123456789abcdef01234567"
```

Qualify the dedicated crypt binding, Drive account quota, fixed-cost overflow
behavior, configured reserve for concurrent account use, and byte ceiling
using the measured encrypted size. Each object upload checks the current
account free bytes against the reserve and encrypted bytes still to send.
The runner pins the named rclone configuration in a private temporary directory
in memory for the duration of the run. Quota, transfers, verification and retention all use that
copy. Keep the original credentials current and confirm that an expired access token can
refresh in the pinned copy during live qualification. An encrypted rclone configuration
can use the service's non-interactive `RCLONE_CONFIG_PASS` environment.
The read-back of each object verifies decrypted bytes. Bundle uploads and
read-backs, including cold restore, have a 30-minute deadline per transfer.
Quota checks, listings, manifest transfers, and retention operations have a
five-minute deadline per command. Keep the secrets, salt, remote names, and
recovery configuration accessible from a separate host before enabling the timer.

The source supplies committed `refs/heads/main`. The optional `seed_repo`
points to an absolute local Git path holding the reviewed non-main refs when
they are stored separately. Each configured archive head or tag must still
resolve to its approved full object ID. Inventory and approve the durable
refs before the first run and before changing the inventory. Hostkit
`refs/ops/index-health/*` and remote-tracking refs have separate custody.
Drafts, claims, parks, host configuration, and attachment blob bytes need
their own recovery routes.

The runner verifies the objects in private staging, writes a full bundle,
and journals that candidate before sending any bytes. The remote receives
the immutable bundle before the immutable completion manifest. The receipt
identifies the capture and distinguishes `captured_at` from `verified_at`.
An unchanged inventory reads back the last capture and reports
`already-verified`. If an upload result is uncertain, retry with the same
configuration and state directory. The runner reconciles the pending names
and hashes before sending a missing object. Keep the pending directory and
`custody.json` intact. A changed non-main ref inventory blocks pending uploads
until the named candidate is reconciled. If there is an unresolved orphan, duplicate, or changed
object, stop the timer and reconcile the named objects and custody record
before resuming uploads.

Retention keeps the seven newest verified captures. Set `rolling_retention = true`
outside the `[refs]` table to let the runner move older captures to Drive trash,
oldest first. It does this only after it has read back and verified the newest
capture in the same run, so the remote briefly holds one capture more. The
receipt lists the trashed identifiers in `pruned`. The setting is off by default.
Without it, the runner trashes nothing and refuses a new upload once eight
captures exist.

The capacity ceiling counts encrypted live objects, the incoming objects, and
trashed objects that Drive still holds. Each run reads Drive's trash listing and
drops a trashed capture's charge once neither of its objects is there. If the
listing also names a live object, the run prints a warning, keeps every charge and
continues. The runner never empties the trash. Drive deletes trashed files after 30 days, so size the
ceiling for eight live captures plus about 30 daily ones in trash. At the
ceiling, the runner keeps the existing captures and stops new uploads.

Retention orders captures by capture time. If a verified capture is dated after
the one a run is about to send, the run stops before uploading. Check the host
clock. If the stored date is wrong, move that capture's two objects to Drive
trash and remove its identifier from `verified` in `custody.json`.

An interrupted deletion blocks further writes. Reconcile the capture named in
`custody.json` with both the visible objects and Drive trash before changing
custody state. To pause the job, disable and stop the timer and stop any running
backup unit.

## Cold restore

On the recovery host, configure rclone with the separately held credentials
and crypt settings. The restore TOML requires `remote`, `quota_remote`, the absolute `rclone_config` path,
and `capacity_bytes`. Run the following with the identifier from the successful
backup receipt and a new destination under an existing directory.

```sh
tasks records restore --config <restore-config> --capture <capture-id> --destination <new-checkout>
```

Restore verifies the completed pair, decrypted bundle length and SHA-256,
and exact imported refs in an empty checkout. It creates the destination with
`main` checked out after validation. Use isolated tasks registration to inspect
a current record and a pinned historical document. Restore attachment blobs
through their separate export route.


## Backup and restore receipts

Version 1 JSON receipts contain `version`, `status`, `capture`, the UTC
`captured_at` and `verified_at` timestamps, the bundle's plaintext `bytes` and
`sha256`, and the `refs` map of full Git ref names to object IDs. A new or
resumed backup returns `captured`. A successful recheck of an unchanged
snapshot returns `already-verified`. A cold restore returns `restored` with
the new checkout's absolute `destination`.

`uploaded_objects` counts successful uploads in the current invocation,
from zero to two. `verified_objects` counts the verified manifest and bundle
for the returned capture. If this invocation trashed an older named pair,
the backup receipt includes its capture identifier in `pruned`.
