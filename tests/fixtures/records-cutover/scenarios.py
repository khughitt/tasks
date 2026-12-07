"""Run the cutover path and reject missing parts of the pinned inventory."""

import argparse
from copy import deepcopy
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory

from host_state import restore_state
from world import World, digest, require, validate_inventory, validate_rollback


def check_rejects(frozen, observed, reason):
    try:
        validate_inventory(frozen, observed)
    except ValueError as error:
        require(reason in str(error), f"wrong refusal: {error}")
    else:
        raise ValueError(f"failed to reject {reason}")


def check_freeze_refuses(world, frozen, reason):
    try:
        world.restore_candidate(frozen)
    except ValueError as error:
        require(reason in str(error), f"wrong freeze refusal: {error}")
    else:
        raise ValueError(f"failed to reject {reason}")
    require(not world.authority.exists(), "failed freeze began installing a new authority")


def check_unresolved_inputs(world, frozen, checkout):
    draft = world.old / "unfinished.md"
    draft.write_text("unfinished draft\n")
    check_freeze_refuses(world, frozen, "unresolved drafts")
    draft.rename(world.root / "preimages/unresolved-draft.md")

    conflict = world.replica / "task (conflicted copy).md"
    conflict.write_text("unreconciled bytes\n")
    world.commit(world.replica, "test: accidentally committed conflict copy")
    check_freeze_refuses(world, frozen, "unresolved conflicts")
    conflict.rename(world.root / "preimages/conflict.md")
    world.git(world.replica, "reset", "--hard", frozen["old_tips"]["client"])

    base = world.git(checkout, "rev-parse", "HEAD")
    (checkout / "README.md").write_text("# invalidated planned input\n")
    world.commit(checkout, "test: advance a watched pin")
    check_freeze_refuses(world, frozen, "unresolved parks")
    world.git(checkout, "reset", "--hard", base)

    env = world.roles["client"]
    env |= {"TASKS_SESSION": "fixture-live-claim", "TASKS_SESSION_PID": str(os.getpid())}
    first = world.code / frozen["projects"][0]
    world.tasks("client", first, "start", world.task_id)
    check_freeze_refuses(world, frozen, "unresolved claims")
    world.tasks("client", first, "park", world.task_id, "Freeze fixture writers", "--reason", "session")
    del env["TASKS_SESSION"], env["TASKS_SESSION_PID"]
    world.git(world.old, "reset", "--hard", frozen["main"])
    restore_state(world, "client", world.root / "preimages/client-state")

    journals = Path(env["XDG_STATE_HOME"]) / "ops/git-index-retention/journals"
    journals.mkdir(parents=True)
    lost = journals / "unknown.json"
    lost.write_text("{")
    check_freeze_refuses(world, frozen, "unresolved retention journals")
    lost.rename(world.root / "preimages/unknown-retention-journal.json")


def verify_rollback(tasks_binary, expected_count, *, writes):
    with TemporaryDirectory(prefix="records-cutover-") as scratch:
        world = World(Path(scratch), tasks_binary)
        prefixes = [f"p{number:02}" for number in range(expected_count)]
        frozen = world.prepare(prefixes)
        check_unresolved_inputs(world, frozen, world.code / prefixes[1])
        actual = world.restore_candidate(frozen)
        world.verify_routes(frozen)
        for key, reason in (("projects", "project pairing"), ("durable_refs", "durable ref"),
                            ("legacy_indexes", "legacy index")):
            damaged = deepcopy(actual)
            damaged[key].clear()
            check_rejects(frozen, damaged, reason)
        for kind in actual["unresolved"]:
            damaged = deepcopy(actual)
            damaged["unresolved"][kind].append("simulated pending input")
            check_rejects(frozen, damaged, f"unresolved {kind}")
        first = world.code / prefixes[0]
        if writes:
            world.tasks("authority", first, "note", world.task_id, "committed after cutover")
            (world.authority / "draft.txt").write_text("draft after cutover\n")
            (world.authority / "staged.txt").write_text("staged after cutover\n")
            world.git(world.authority, "add", "staged.txt")
            new_tip = world.git(world.authority, "rev-parse", "HEAD")
            draft_digest = digest(world.authority / "draft.txt")
            after_write = world.rollback_input(world.authority)
            commit_only = world.root / "commit-only"
            world.git(world.root, "clone", "-q", "--no-local", str(world.authority), str(commit_only))
            world.assert_repo(commit_only)
            for source, key in ((world.archive, "head"), (commit_only, "index_patch")):
                try:
                    validate_rollback(after_write, world.rollback_input(source))
                except ValueError as error:
                    require(key in str(error), f"wrong rollback input refusal: {error}")
                else:
                    raise ValueError(f"rollback accepted missing {key}")
        world.restore_old(rollback=after_write if writes else None)
        if writes:
            require(world.git(world.old, "rev-parse", "HEAD") == new_tip, "rollback lost new head")
            require(digest(world.old / "draft.txt") == draft_digest, "rollback lost new draft")
            require(world.rollback_input(world.old) == after_write, "rollback did not restore the snapshot")
        else:
            require(world.git(world.old, "rev-parse", "HEAD") == frozen["main"], "rollback changed old head")
        for role in world.roles:
            task = world.tasks(role, first, "show", world.task_id)
            require(frozen["registries"][role] == digest(world.registry(role)), f"{role} registry changed")
            require(("committed after cutover" in json.dumps(task)) == writes, f"{role} read is stale")
        return {"projects": len(prefixes), "post_write": writes,
                "source": frozen["main"], "private_pin": world.pin, "verdict": "verified"}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("tasks", type=Path)
    parser.add_argument("count", type=int)
    args = parser.parse_args()
    print(json.dumps([verify_rollback(args.tasks, args.count, writes=writes)
                      for writes in (False, True)]))
