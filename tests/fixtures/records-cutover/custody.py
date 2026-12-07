"""Prove scoped legacy maintenance refusal and exact handoff bytes."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from entrypoints import install_candidates
from world import World, digest, require


def verify_handoff(source, expected):
    require(source.is_file() and digest(source) == expected, "handoff bytes differ from the pin")


def check_custody(tasks, ops, dots, lore, tt):
    with TemporaryDirectory(prefix="records-custody-") as scratch:
        world = World(Path(scratch), tasks)
        frozen = world.prepare(["p00", "p01"])
        source = world.root / "ordinary.txt"
        source.write_text("ordinary attachment fixture\n")
        checksum = digest(source)
        attached = world.tasks("authority", world.code / "p00", "attach", world.task_id,
                               source, "--caption", "fixture attachment custody")
        require(attached["files"][0]["name"] == source.name, "attachment registration failed")
        history = world.code / "history"
        world.init_repo(history)
        (history / "README.md").write_text("# Historic fixture\n")
        world.commit(history, "test: historical checkout")
        world.tasks("authority", history, "init", "--prefix", "history", "--records", world.old)
        world.tasks("authority", world.root, "unregister", "history")
        frozen["main"] = world.commit(world.old, "test: preserve catalogue-only entry")
        frozen["old_tips"]["authority"] = frozen["main"]
        world.restore_candidate(frozen)
        install_candidates(world, ops, dots, lore, tt)
        catalogue = world.tasks("authority", world.root, "resolve", "--all")["results"]
        historic = next(row for row in catalogue if row["prefix"] == "history")
        require(historic["status"] == "unregistered" and historic.get("entry"),
                "catalogue-only records were lost or registered")
        received = world.authority / "p00" / "tasks" / "files" / world.task_id / source.name
        verify_handoff(received, checksum)
        source.write_text("unverified replacement\n")
        try:
            verify_handoff(source, checksum)
        except ValueError as error:
            require("differ" in str(error), str(error))
        else:
            raise ValueError("unverified replacement was admitted")

        child = world.tasks("authority", world.code / "p01", "add", "Dependent fixture")["id"]
        world.tasks("authority", world.code / "p01", "dep", child, "--on", world.task_id)
        blockers = world.tasks("authority", world.code / "p01", "blockers", "--all-projects")
        require(world.task_id in json.dumps(blockers), "dependent task lost its blocker")
        for verb in ("ready", "next"):
            result = world.tasks("authority", world.code / "p00", verb)
            require(world.task_id in json.dumps(result), f"missing task in {verb}")

        checkout = world.code / "local"
        alias = world.root / "alias"
        alias.symlink_to(world.archive, target_is_directory=True)
        code_index = checkout / ".git/index"
        archive_index = world.archive / ".git/index"
        fetch_head = world.archive / ".git/FETCH_HEAD"
        fetch_head.write_bytes(b"previous fetch evidence\n")
        before = [digest(item) for item in (code_index, archive_index, fetch_head)]
        heads = [world.git(path, "rev-parse", "HEAD") for path in (checkout, world.archive)]
        for target in (world.old, world.archive, alias):
            refusal = world.run("client", checkout, ops / "bin/records-migrate", "local",
                                "--records", target, "--synced", allowed=False)
            require(refusal.returncode != 0 and "records_on_titan" in refusal.stderr,
                    f"maintenance route admitted {target}: {refusal.stderr}")
        require(before == [digest(item) for item in (code_index, archive_index, fetch_head)],
                "refused maintenance changed index or fetch evidence")
        require(heads == [world.git(path, "rev-parse", "HEAD") for path in (checkout, world.archive)],
                "refused maintenance moved a branch")

        bindir = world.root / "client/bin"
        (bindir / "relay").write_text(
            '#!/bin/sh\nprintf \'%s\\n\' \'{"schema":1,"status":"resolved","nativeSession":true}\'\n'
        )
        world.run("client", world.code / "linked", "git", "-c", "hook.index-health.enabled=false",
                  "commit", "--allow-empty", "-qm", "test: tracked independent commit")
        return {"ordinary_attachment_sha256": checksum, "handoff_refused": True, "legacy_refusals": 3,
                "managed_linked_commit": True, "queue_and_blocker_reads": True,
                "catalogue_history_preserved": True}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ("tasks", "ops", "dots", "lore", "tt"):
        parser.add_argument(f"--{name}", required=True, type=lambda value: Path(value).resolve())
    args = parser.parse_args()
    print(json.dumps(check_custody(args.tasks, args.ops, args.dots, args.lore, args.tt)))
