# Publish committed records from staging

Type: guide; document types 1.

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
