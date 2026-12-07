"""Schedule and measure the disposable two-client records workload."""

from concurrent.futures import ProcessPoolExecutor
from contextlib import ExitStack
import json
import math
import os
import re
import time

from backup import verify_backup
from world import require


KINDS = ("note", "note", "note", "add", "edit")
WAIT = re.compile(r"tasks: acquired scope=.*?elapsed=([\d.]+)s")


def timed_operation(world, job, backup_paths):
    kind, slot, index, task_id, offset = job
    mark = f"rehearsal {kind} {index}"
    start = time.monotonic()
    checkout = world.code / "p00"
    waits = []
    detail = {}
    if kind in KINDS:
        args = {
            "note": ["note", task_id, mark],
            "add": ["add", mark],
            "edit": ["edit", task_id, "--title", mark],
        }[kind]
        result = world.run("authority", checkout, "tasks", *args, "--json")
        ack = time.monotonic()
        for match in WAIT.finditer(result.stderr):
            waits.append([max(start, ack - float(match[1])), ack])
        task_id = task_id or json.loads(result.stdout)["id"]
        reads = []
        for client in ("authority", "client"):
            # Both commands execute under the authority. The separate response causes
            # each client to check the recorded task on its next round trip.
            answer = world.tasks("authority", checkout, "show", task_id)
            seen = mark if mark in json.dumps(answer) else None
            reads.append({"client": client, "at": time.monotonic(), "observed": seen})
            require(seen == mark, f"{client} did not observe {task_id}: {mark}")
        detail = {"id": task_id, "expected": mark, "ack": ack, "reads": reads}
    elif kind == "test":
        reply = world.run("authority", checkout, "just", "test-one")
        require("fixture test passed" in reply.stdout, "fixture test did not run")
    elif kind == "commit":
        code = world.code / ("p00" if slot < 2 else "p01")
        before = world.git(code, "rev-parse", "HEAD")
        hook = code / ".git/hooks/pre-commit"
        hook.write_text("#!/bin/sh\nexec tasks check\n")
        hook.chmod(0o755)
        world.run("authority", code, "git", "commit", "--allow-empty", "-qm", f"test: {mark}")
        after = world.git(code, "rev-parse", "HEAD")
        require(before != after, "test commit did not update the code checkout")
        detail = {"head": after}
    elif kind == "draft":
        (world.authority / "draft.txt").write_text(mark + "\n")
    elif kind == "backup":
        detail = verify_backup(world, backup_paths, world.authority / "draft.txt")
    else:
        raise ValueError(f"unknown workload operation {kind}")
    return {"kind": kind, "slot": slot, "index": index, "offset": offset, "started": start,
            "ended": time.monotonic(), "obstruction": waits, **detail}


def start_session(world, slot):
    checkout = world.code / "p00"
    env = world.roles["authority"]
    env["TASKS_SESSION"] = f"cutover-slot-{slot}"
    env["TASKS_SESSION_PID"] = str(os.getpid())
    task = world.tasks("authority", checkout, "add", f"Fixture session {slot}")
    task_id = task["id"]
    world.tasks("authority", checkout, "start", task_id)
    claim = world.tasks("authority", checkout, "show", task_id)["claim"]
    require(claim["live"] and claim["pid"] == os.getpid(), f"incorrect liveness for {task_id}")
    return {"task": task_id, "pid": os.getpid(), "session": claim["session"]}


def fault_recovery(world, sessions):
    checkout = world.code / "p00"
    marker = "uncertain preflight note"
    # Discard the write reply, as when the connection drops after Git commits.
    world.run("authority", checkout, "tasks", "note", world.task_id, marker)
    refused = world.run("client", checkout, "tasks", "where", allowed=False)
    require(refused.returncode != 0, "client reached local records during simulated outage")
    for slot in sessions:
        claim = world.tasks("authority", checkout, "show", slot["task"])["claim"]
        require(claim["live"] and claim["pid"] == slot["pid"], "lost connected harness ownership")
    recorded = world.tasks("authority", checkout, "show", world.task_id)
    require(json.dumps(recorded).count(marker) == 1, "lost acknowledgment could not be reconciled")
    world.tasks("authority", checkout, "note", world.task_id, "resumed after exact readback")
    return {"lost_ack_recovered": True, "offline_client_refused": True, "slot_claims_survived": True}


def event_schedule(world, pilot):
    tasks = world.code / "p00"
    jobs = []
    count = len(KINDS) if pilot else 225
    for index in range(count):
        kind = KINDS[index % len(KINDS)]
        slot = (index % 2) * 2 + (index // 2) % 2
        task = (world.tasks("authority", tasks, "add", f"Untouched workload target {index}")["id"]
                if kind != "add" else None)
        jobs.append((kind, slot, index, task, index * 4))
    # A fixed operation racing an arrival uses the other session for that client.
    fixed = ([("test", 0, 3), ("draft", 2, 7), ("commit", 0, 11), ("backup", 2, 18)]
             if pilot else [("test", 0, 120), ("draft", 1, 240), ("commit", 0, 300),
                            ("backup", 0, 360), ("test", 2, 480), ("commit", 3, 660)])
    jobs.extend((kind, slot, count + number, None, offset)
                for number, (kind, slot, offset) in enumerate(fixed))
    require(len({(job[1], job[-1]) for job in jobs}) == len(jobs),
            "two operations are scheduled on the same session at an arrival")
    return sorted(jobs, key=lambda job: job[-1])


def union_seconds(intervals):
    total, right = 0, 0
    for start, end in sorted(intervals):
        total += max(0, end - max(start, right))
        right = max(right, end)
    return total


def schedule(world, jobs, backup_paths, evidence, *, duration, deadlines):
    receipts = []
    pending = []
    with ExitStack() as exit_stack, evidence.open("x") as log:
        slots = [exit_stack.enter_context(ProcessPoolExecutor(max_workers=1)) for _ in range(4)]
        claims = [slot.submit(start_session, world, number) for number, slot in enumerate(slots)]
        sessions = [future.result(timeout=60) for future in claims]
        faults = fault_recovery(world, sessions)
        started = time.monotonic()

        def collect(future, job):
            receipt = future.result(timeout=25 if deadlines is None else max(deadlines.values()))
            elapsed = receipt["ended"] - started - receipt["offset"]
            receipt["seconds_from_arrival"] = elapsed
            log.write(json.dumps({"receipt": receipt}) + "\n")
            log.flush()
            receipts.append(receipt)
            if deadlines is not None:
                require(elapsed <= deadlines[job[0]], f"deadline missed for {job}: {elapsed}")

        for job in jobs:
            time.sleep(max(0, started + job[-1] - time.monotonic()))
            for future, earlier in pending[:]:
                if future.done():
                    collect(future, earlier)
                    pending.remove((future, earlier))
            log.write(json.dumps({"dispatch": job}) + "\n")
            log.flush()
            pending.append((slots[job[1]].submit(timed_operation, world, job, backup_paths), job))
        for future, job in pending:
            collect(future, job)
        time.sleep(max(0, started + duration - time.monotonic()))
        elapsed = time.monotonic() - started
    mutation_receipts = [item for item in receipts if item["kind"] in KINDS]
    completed = sum(item["ack"] <= started + duration for item in mutation_receipts)
    intervals = [
        [span for item in receipts if item["slot"] // 2 == client for span in item["obstruction"]]
        for client in (0, 1)
    ]
    obstruction = sum(union_seconds(client) for client in intervals)
    require(obstruction / (2 * elapsed) <= 0.05, "connected obstruction exceeded five percent")
    return {
        "sessions": sessions, "faults": faults, "seconds": elapsed,
        "commits_inside_window": completed, "commits_in_drain": len(mutation_receipts) - completed,
        "commits_per_minute": len(mutation_receipts) * 60 / elapsed,
        "correlated_reads": sum(len(item["reads"]) for item in mutation_receipts),
        "connected_client_seconds": 2 * elapsed, "obstructed_client_seconds": obstruction,
        "deadlines": {kind: math.ceil(2 * max(item["seconds_from_arrival"] for item in receipts
                                               if item["kind"] == kind))
                      for kind in {job[0] for job in jobs}},
    }
