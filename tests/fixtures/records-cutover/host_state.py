"""Capture and validate disposable host-local claims, parks and retention state."""

import json
import os
from pathlib import Path
import shutil


def snapshot(world, role):
    state = Path(world.roles[role]["XDG_STATE_HOME"])
    journals = {}
    for path in (state / "ops/git-index-retention/journals").glob("*.json"):
        try:
            journals[path.name] = json.loads(path.read_text()).get("state")
        except (OSError, ValueError, AttributeError):
            journals[path.name] = "unreadable"
    return {
        "claims": world.tasks(role, world.root, "claims")["claims"],
        "parks": world.tasks(role, world.root, "list", "--parked", "--all-projects")["tasks"],
        "journals": journals,
    }


def save_state(world, role, target):
    state = Path(world.roles[role]["XDG_STATE_HOME"])
    if state.exists():
        shutil.copytree(state, target)
    else:
        target.mkdir()


def restore_state(world, role, source):
    state = Path(world.roles[role]["XDG_STATE_HOME"])
    if state.exists():
        shutil.rmtree(state)
    shutil.copytree(source, state)


def create_parks(world, prefix):
    checkout = world.code / prefix
    old_checkout = world.root / "client-worktree"
    revision = world.git(checkout, "rev-parse", "HEAD")
    world.git(checkout, "worktree", "add", "-q", "--detach", str(old_checkout), revision)
    quiet = world.tasks("authority", checkout, "add", "Fixture quiet park")["id"]
    approval = world.tasks("authority", checkout, "add", "Fixture decision park")["id"]
    decision = "f8956800-2476-4e1f-b423-99e30dceb25f"
    world.roles["client"] |= {"TASKS_SESSION": "fixture-old-park", "TASKS_SESSION_PID": str(os.getpid())}
    world.tasks("client", old_checkout, "decision", "open", approval, "--id", decision,
                "--kind", "approval", "--origin", "workflow", "--text", "Approve fixture follow-up?",
                "--artifact-repo", prefix, "--artifact-path", "README.md", "--artifact-commit", revision)
    pin = f"main@{revision}:README.md"
    world.tasks("client", old_checkout, "park", quiet, "Run the quiet fixture check",
                "--reason", "quiet", "--minutes", "2", "--require", "idle",
                "--require", "host=fixture-client", "--pin", pin)
    world.tasks("client", old_checkout, "park", approval, "Review the open fixture decision",
                "--waiting-on", "user", "--reason", "approval", "--decision", decision, "--pin", pin)
    return {task: world.tasks("client", old_checkout, "show", task)["park"] for task in (quiet, approval)}


def transfer_parks(world, parks, require):
    world.roles["authority"] |= {"TASKS_SESSION": "fixture-park-transfer", "TASKS_SESSION_PID": str(os.getpid())}
    for task, prior in parks.items():
        checkout = world.code / task.split("-", 1)[0]
        [pin] = prior["pins"]
        ref_pin = f"{pin['ref']}@{pin['commit']}:{','.join(pin['paths'])}"
        args = ["--reason", prior["reason"], "--waiting-on", prior["waiting_on"], "--pin", ref_pin]
        if prior["reason"] == "quiet":
            args += ["--minutes", str(prior["minutes"]), "--require", "idle", "--require", "host=current"]
        if "decision_id" in prior:
            args += ["--decision", prior["decision_id"]]
        world.tasks("authority", checkout, "park", task, prior["next_step"], *args)
        parked = world.tasks("authority", checkout, "show", task)["park"]
        require(parked["worktree"] == str(checkout) and parked["host"] == world.host,
                "park was not tied to the authority checkout")
        require(parked["pins"] == prior["pins"] and parked["validity"]["status"] == "valid",
                "park revision pin did not survive the transfer")
        require(parked.get("decision_id") == prior.get("decision_id"), "park lost the linked decision")
        if prior["reason"] == "quiet":
            expected = prior["conditions"] | {"host_scope": parked["conditions"]["host_scope"]}
            require(parked["conditions"] == expected and parked["minutes"] == prior["minutes"],
                    "quiet conditions did not survive the transfer")
