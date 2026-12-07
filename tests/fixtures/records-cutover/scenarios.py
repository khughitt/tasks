"""Run the cutover path and reject missing parts of the pinned inventory."""

import argparse
from copy import deepcopy
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from world import World, digest, require, validate_inventory


def check_rejects(frozen, observed, reason):
    try:
        validate_inventory(frozen, observed)
    except ValueError as error:
        require(reason in str(error), f"wrong refusal: {error}")
    else:
        raise ValueError(f"failed to reject {reason}")


def verify_rollback(tasks_binary, expected_count, *, writes):
    with TemporaryDirectory(prefix="records-cutover-") as scratch:
        world = World(Path(scratch), tasks_binary)
        prefixes = [f"p{number:02}" for number in range(expected_count)]
        frozen = world.prepare(prefixes)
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
            new_tip = world.git(world.authority, "rev-parse", "HEAD")
            draft_digest = digest(world.authority / "draft.txt")
        world.restore_old(keep_new_writes=writes)
        if writes:
            require(world.git(world.old, "rev-parse", "HEAD") == new_tip, "rollback lost new head")
            require(digest(world.old / "draft.txt") == draft_digest, "rollback lost new draft")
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
