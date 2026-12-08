"""Run the short pilot or the frozen 900-second cutover workload."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import time

from backup import require_frozen_receipts, setup_backup, verify_backup
from entrypoints import install_candidates, verify_entrypoints
from index_custody import verify as verify_index_custody
from scenarios import verify_rollback
from workload import event_schedule, role_size, schedule
from world import World, digest, require, validate_inventory


def save(path, data):
    with path.open("x") as output:
        json.dump(data, output, indent=2, sort_keys=True)
        output.write("\n")


def run(args):
    role_size(args.slots)
    args.output.mkdir()
    started = time.monotonic()
    prefix_count = 3 if args.pilot else 43
    with TemporaryDirectory(prefix="world-", dir=args.output) as directory:
        world = World(Path(directory), args.tasks)
        tools = {
            "tasks": digest(args.tasks),
            "ops": world.git(args.ops, "rev-parse", "HEAD"),
            "dotfiles": world.git(args.dots, "rev-parse", "HEAD"),
            "lore": world.git(args.lore, "rev-parse", "HEAD"),
            "hostkit": world.git(args.hostkit, "rev-parse", "HEAD"),
            "tt": digest(args.tt),
        }
        for name in ("world", "workload", "backup", "entrypoints", "host_state",
                     "index_custody", "transport", "scenarios", "rehearse"):
            tools[name] = digest(Path(__file__).with_name(f"{name}.py"))
        if not args.pilot:
            card = json.loads(args.card.read_text())
            require(card["tools"] == tools, "candidate tools or fixture changed after the pilot")
            require(card["slots"] == args.slots, "session slots differ from the run card")
            save(args.output / "approved-card.json", card)
        prefixes = [f"p{number:02}" for number in range(prefix_count - 1)]
        prefixes.insert(2, "lore")
        frozen = world.prepare(prefixes)
        retention = verify_index_custody(args.hostkit)
        journals = []
        for env in world.roles.values():
            journal = Path(env["XDG_STATE_HOME"]) / "ops/git-index-retention/journals/fixture-mixed.json"
            journal.parent.mkdir(parents=True, exist_ok=True)
            save(journal, retention["interrupted"])
            journals.append(journal)
        try:
            validate_inventory(frozen, frozen | {"unresolved": world.observe_frozen()})
        except ValueError as error:
            require("unresolved retention journals" in str(error), str(error))
        else:
            raise ValueError("the interrupted mixed batch allowed the authority to move")
        for journal in journals:
            journal.write_text(json.dumps(retention["settled"], sort_keys=True) + "\n")
        save(args.output / "retention.json", retention)
        frozen["retention_disposition"] = digest(args.output / "retention.json")
        save(args.output / "manifest.json", frozen)
        world.restore_candidate(frozen)
        world.verify_routes(frozen)
        install_candidates(world, args.ops, args.dots, args.lore, args.tt)
        entrypoints = verify_entrypoints(world, frozen, args.ops, args.dots, args.lore)
        save(args.output / "entrypoints.json", entrypoints)
        paths = setup_backup(world, frozen["main"])
        draft = world.authority / "draft.txt"
        draft.write_text("pre-reopen draft fixture\n")
        final_main = world.git(world.authority, "rev-parse", "HEAD")
        frozen_proof = verify_backup(world, paths, draft, frozen_main=final_main)
        for missing in ("publisher", "capture"):
            invalid = frozen_proof | {missing: {}}
            try:
                require_frozen_receipts(final_main, invalid["publisher"], invalid["capture"])
            except ValueError as error:
                require("frozen main" in str(error), str(error))
            else:
                raise ValueError(f"a missing {missing} receipt allowed writers to reopen")
        save(args.output / "frozen-backup.json", frozen_proof)
        jobs = event_schedule(world, args.pilot, args.slots)
        save(args.output / "schedule.json", jobs)
        prepared = time.monotonic()
        workload = schedule(world, args.dots, jobs, paths, args.output / "workload.jsonl",
                            duration=22 if args.pilot else 900,
                            deadlines=None if args.pilot else card["deadlines"], slots=args.slots)
        workload_finished = time.monotonic()
        draft = world.authority / "draft.txt"
        require(draft.read_text().startswith("rehearsal draft "), "direct draft was lost")
        save(args.output / "workload.json", workload)
    rollback = [verify_rollback(args.tasks, prefix_count, writes=writes) for writes in (False, True)]
    save(args.output / "rollback.json", rollback)
    report = {
        "tools": tools, "project_count": prefix_count,
        "preparation_seconds": prepared - started,
        "workload_seconds": workload_finished - prepared,
        "rollback_and_cleanup_seconds": time.monotonic() - workload_finished,
        "entrypoints": entrypoints, "workload": workload, "rollback": rollback,
    }
    save(args.output / "summary.json", report)
    if args.pilot:
        save(args.output / "run-card.json", {
            "tools": tools, "deadlines": workload["deadlines"], "window_seconds": 900,
            "projects": 43, "mutations": {"note": 135, "add": 45, "edit": 45}, "slots": args.slots,
        })
    print(json.dumps(report))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--tasks", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--ops", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--dots", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--lore", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--hostkit", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--tt", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--slots", type=int, default=4)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--pilot", action="store_true")
    mode.add_argument("--card", type=Path)
    run(parser.parse_args())
