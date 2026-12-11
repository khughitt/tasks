"""Schedule and measure the disposable two-client records workload."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
import math
import re
import time

from backup import verify_backup
from transport import Session
from world import require


KINDS = ("note", "note", "note", "add", "edit")
WAIT = re.compile(r"tasks: acquired scope=.*?elapsed=([\d.]+)s")


def role_size(slots):
    """Return the sessions per client role, refusing an uneven or too-small layout."""
    if slots < 4 or slots % 2:
        raise ValueError(f"session slots must be an even number of at least 4: {slots}")
    return slots // 2


def timed_operation(world, job, backup_paths, sessions):
    kind, slot, index, task_id, offset = job
    mark = f"rehearsal {kind} {index}"
    start = time.monotonic()
    checkout = world.code / "p00"
    session = sessions[slot]
    waits = []
    detail = {}
    if kind in KINDS:
        args = {
            "note": ["note", task_id, mark],
            "add": ["add", mark],
            "edit": ["edit", task_id, "--title", mark],
        }[kind]
        result = session.run(checkout, "tasks", *args, "--json")
        ack = time.monotonic()
        for match in WAIT.finditer(result["stderr"]):
            waits.append([max(start, ack - float(match[1])), ack])
        task_id = task_id or json.loads(result["stdout"])["id"]
        reads = []
        for reader in (sessions[0], sessions[len(sessions) // 2]):
            answer = reader.tasks(checkout, "show", task_id)
            seen = mark if mark in json.dumps(answer) else None
            reads.append({"client": reader.role, "endpoint": reader.path.name,
                          "pid": reader.harness_pid, "at": time.monotonic(), "observed": seen})
            require(seen == mark, f"{reader.role} did not observe {task_id}: {mark}")
        detail = {"id": task_id, "expected": mark, "ack": ack, "reads": reads}
    elif kind == "test":
        reply = session.run(checkout, "just", "test-one")
        require("fixture test passed" in reply["stdout"], "fixture test did not run")
    elif kind == "commit":
        code = world.code / ("p00" if slot < len(sessions) // 2 else "p01")
        before = world.git(code, "rev-parse", "HEAD")
        hook = code / ".git/hooks/pre-commit"
        hook.write_text("#!/bin/sh\nexec tasks check\n")
        hook.chmod(0o755)
        session.run(code, "git", "commit", "--allow-empty", "-qm", f"test: {mark}")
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


def start_session(world, session):
    checkout = world.code / "p00"
    profile = session.run(checkout, "lore", "profile", "resolve", "--json", checkout)
    assignment = json.loads(profile["stdout"])
    require(any(item["name"] == "work" for item in assignment["profiles"]), "fixture session has the wrong profile")
    task = session.tasks(checkout, "add", f"Fixture session {session.path.stem}")
    task_id = task["id"]
    session.tasks(checkout, "start", task_id)
    claim = session.tasks(checkout, "show", task_id)["claim"]
    require(claim["live"] and claim["pid"] == session.harness_pid, f"incorrect liveness for {task_id}")
    return {"task": task_id, "pid": claim["pid"], "session": claim["session"],
            "role": session.role, "endpoint": session.path.name, "profile": "work"}


def fault_recovery(world, sessions, claims, log):
    checkout = world.code / "p00"
    remote = sessions[len(sessions) // 2]
    aborted = "interrupted before admitting a mutation"
    remote.run(checkout, "tasks", "note", world.task_id, aborted, drop=True, partial=True)
    require(aborted not in json.dumps(remote.tasks(checkout, "show", world.task_id)),
            "a partial transport request committed")
    marker = "uncertain preflight note"
    remote.run(checkout, "tasks", "note", world.task_id, marker, drop=True)
    offline_at = time.monotonic()
    remote.connected = False
    log.write(json.dumps({"checkpoint": "client disconnected after dispatch", "task": world.task_id}) + "\n")
    log.flush()
    refused = world.run("client", checkout, "tasks", "where", allowed=False)
    require(refused.returncode != 0, "client reached local records during simulated outage")
    for slot in claims:
        claim = sessions[0].tasks(checkout, "show", slot["task"])["claim"]
        require(claim["live"] and claim["pid"] == slot["pid"], "lost connected harness ownership")
    remote.connected = True
    offline = time.monotonic() - offline_at
    recorded = remote.tasks(checkout, "show", world.task_id)
    require(json.dumps(recorded).count(marker) == 1, "lost acknowledgment could not be reconciled")
    remote.tasks(checkout, "note", world.task_id, "resumed after exact readback")
    return {"partial_request_refused": True, "lost_ack_recovered": True,
            "offline_client_refused": True, "slot_claims_survived": True,
            "offline_seconds": offline, "resumed_from_checkpoint": True}


def event_schedule(world, pilot, slots=4):
    half = role_size(slots)
    tasks = world.code / "p00"
    jobs = []
    count = len(KINDS) if pilot else 225
    for index in range(count):
        kind = KINDS[index % len(KINDS)]
        slot = (index % 2) * half + (index // 2) % half
        task = (world.tasks("authority", tasks, "add", f"Untouched workload target {index}")["id"]
                if kind != "add" else None)
        jobs.append((kind, slot, index, task, index * 4))
    # A fixed operation racing an arrival uses another session of the same client.
    # Slots are written for two sessions per role; each keeps its role and moves to
    # the next session of that role only when its position is busy at that arrival.
    fixed = ([("test", 0, 3), ("draft", 2, 7), ("commit", 0, 11), ("backup", 2, 18)]
             if pilot else [("test", 0, 120), ("draft", 1, 240), ("commit", 0, 300),
                            ("backup", 0, 360), ("test", 2, 480), ("commit", 3, 660)])
    busy = {(job[1], job[-1]) for job in jobs}
    for number, (kind, slot, offset) in enumerate(fixed):
        role, position = divmod(slot, 2)
        while (role * half + position, offset) in busy:
            position = (position + 1) % half
        busy.add((role * half + position, offset))
        jobs.append((kind, role * half + position, count + number, None, offset))
    require(len({(job[1], job[-1]) for job in jobs}) == len(jobs),
            "two operations are scheduled on the same session at an arrival")
    return sorted(jobs, key=lambda job: job[-1])


def union_seconds(intervals):
    total, right = 0, 0
    for start, end in sorted(intervals):
        total += max(0, end - max(start, right))
        right = max(right, end)
    return total


def schedule(world, dots, jobs, backup_paths, evidence, *, duration, deadlines, slots=4):
    half = role_size(slots)
    receipts = []
    pending = []
    with ExitStack() as exit_stack, evidence.open("x") as log:
        sessions = [exit_stack.enter_context(Session(world, dots, number, half)) for number in range(slots)]
        executors = [exit_stack.enter_context(ThreadPoolExecutor(max_workers=1)) for _ in sessions]
        claims = [start_session(world, session) for session in sessions]
        faults = fault_recovery(world, sessions, claims, log)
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
            pending.append((executors[job[1]].submit(timed_operation, world, job, backup_paths, sessions), job))
        for future, job in pending:
            collect(future, job)
        time.sleep(max(0, started + duration - time.monotonic()))
        elapsed = time.monotonic() - started
        require(all(session.connected and session.process.poll() is None for session in sessions),
                "a live fixture session disconnected during the healthy window")
    mutation_receipts = [item for item in receipts if item["kind"] in KINDS]
    completed = sum(item["ack"] <= started + duration for item in mutation_receipts)
    intervals = [
        [span for item in receipts if item["slot"] // half == client for span in item["obstruction"]]
        for client in (0, 1)
    ]
    obstruction = sum(union_seconds(client) for client in intervals)
    require(obstruction / (2 * elapsed) <= 0.05, "connected obstruction exceeded five percent")
    return {
        "sessions": claims, "faults": faults, "seconds": elapsed,
        "commits_inside_window": completed, "commits_in_drain": len(mutation_receipts) - completed,
        "commits_per_minute": len(mutation_receipts) * 60 / elapsed,
        "correlated_reads": sum(len(item["reads"]) for item in mutation_receipts),
        "connected_client_seconds": 2 * elapsed, "obstructed_client_seconds": obstruction,
        "deadlines": {kind: math.ceil(2 * max(item["seconds_from_arrival"] for item in receipts
                                               if item["kind"] == kind))
                      for kind in {job[0] for job in jobs}},
    }
