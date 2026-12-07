# Publish and back up committed records

Type: guide; document types 1.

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
capacity_bytes = 4294967296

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
The read-back of each object verifies decrypted bytes. Keep the secrets,
salt, remote names, and recovery configuration accessible from a separate
host before enabling the timer.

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

Retention targets seven verified captures and allows one incoming capture.
The capacity ceiling counts encrypted live objects, the incoming objects,
and previously deleted objects still charged to Drive trash. Set
`prune_capture = "<capture identifier>"` outside the `[refs]` table only for
a specific older verified capture named by an active grant. Before pruning,
the runner verifies the current capture and checks that the named pair falls
outside the seven newest. Deletion moves only that manifest and bundle to
trash. An interrupted deletion blocks further writes. Reconcile the recorded
deletion with both visible objects and Drive trash before changing custody
state. Keep conservatively charged bytes in that record until the provider
confirms their release. If no grant or capacity is available, retain the
verified copies and stop new uploads at the ceiling. To pause the job,
disable and stop the timer and stop any running backup unit.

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
