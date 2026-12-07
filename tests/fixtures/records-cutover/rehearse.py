"""Run the short pilot or the frozen 900-second cutover workload."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import time

from backup import setup_backup
from entrypoints import install_candidates, verify_entrypoints
from scenarios import verify_rollback
from workload import event_schedule, schedule
from world import World, digest, require


def save(path, data):
    with path.open("x") as output:
        json.dump(data, output, indent=2, sort_keys=True)
        output.write("\n")


def run(args):
    args.output.mkdir()
    started = time.monotonic()
    prefix_count = 2 if args.pilot else 43
    with TemporaryDirectory(prefix="world-", dir=args.output) as directory:
        world = World(Path(directory), args.tasks)
        tools = {
            "tasks": digest(args.tasks),
            "ops": world.git(args.ops, "rev-parse", "HEAD"),
            "dotfiles": world.git(args.dots, "rev-parse", "HEAD"),
            "lore": world.git(args.lore, "rev-parse", "HEAD"),
            "tt": digest(args.tt),
        }
        for name in ("world", "workload", "backup", "entrypoints", "scenarios", "rehearse"):
            tools[name] = digest(Path(__file__).with_name(f"{name}.py"))
        if not args.pilot:
            card = json.loads(args.card.read_text())
            require(card["tools"] == tools, "candidate tools or fixture changed after the pilot")
            save(args.output / "approved-card.json", card)
        prefixes = [f"p{number:02}" for number in range(prefix_count)]
        frozen = world.prepare(prefixes)
        save(args.output / "manifest.json", frozen)
        world.restore_candidate(frozen)
        world.verify_routes(frozen)
        install_candidates(world, args.ops, args.dots, args.lore, args.tt)
        entrypoints = verify_entrypoints(world, frozen, args.ops, args.dots, args.lore)
        save(args.output / "entrypoints.json", entrypoints)
        paths = setup_backup(world)
        jobs = event_schedule(world, args.pilot)
        save(args.output / "schedule.json", jobs)
        prepared = time.monotonic()
        workload = schedule(world, jobs, paths, args.output / "workload.jsonl",
                            duration=22 if args.pilot else 900,
                            deadlines=None if args.pilot else card["deadlines"])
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
            "projects": 43, "mutations": {"note": 135, "add": 45, "edit": 45}, "slots": 4,
        })
    print(json.dumps(report))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--tasks", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--ops", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--dots", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--lore", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--tt", required=True, type=lambda value: Path(value).resolve())
    parser.add_argument("--output", required=True, type=Path)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--pilot", action="store_true")
    mode.add_argument("--card", type=Path)
    run(parser.parse_args())
