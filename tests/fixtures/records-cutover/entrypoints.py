"""Exercise installed-shape Git, test, session, and identity routes in a fixture."""

import json
from pathlib import Path

from world import require


def install_candidates(world, ops, dots, lore, wrapper):
    for role, env in world.roles.items():
        home = Path(env["HOME"])
        bindir = home / "bin"
        for target, source in {
            "ops-policy": ops / "bin/ops-policy",
            "git-identity-check": lore / "bin/git-identity-check",
            "lore": lore / "bin/lore",
        }.items():
            (bindir / target).symlink_to(source.resolve())
        relay = bindir / "relay"
        relay.write_text('#!/bin/sh\nprintf \'%s\\n\' \'{"schema":1,"status":"outside","nativeSession":false}\'\n')
        relay.chmod(0o700)
        harness = bindir / "codex"
        harness.write_text('#!/bin/sh\nprintf "fixture-harness-started\\n"\n')
        harness.chmod(0o700)
        private = Path(env["XDG_CONFIG_HOME"]) / "lore/profiles.toml"
        private.parent.mkdir()
        private.write_text("""[profile.work]
git_identity = "Records fixture <records@example.invalid>"
gh_account = "fixture-work"
""")
        if role == "client":
            # The installed Ops and identity hook commands are the candidate files.
            (bindir / "git").symlink_to((dots / "bin/git").resolve())
            git_config = home / "gitconfig"
            git_config.write_text((dots / "git/config").read_text())
            env["GIT_CONFIG_GLOBAL"] = str(git_config)

    for prefix in ("p00", "local", "linked"):
        checkout = world.code / prefix
        (checkout / ".tt.toml").write_text("automatic_broad = false\nbroad_targets = ['test']\n")
        (checkout / "justfile").write_text(
            f"test-one:\n    python3 {json.dumps(str(wrapper))} test-one -- python3 fixture_check.py\n"
        )
        (checkout / "fixture_check.py").write_text(
            "from pathlib import Path\n"
            "assert Path('README.md').read_text() == '# Fixture\\n'\n"
            "print('fixture test passed')\n"
        )


def verify_entrypoints(world, frozen, ops, dots, lore):
    moved = world.code / "p00"
    linked = world.code / "linked"
    local = world.code / "local"
    client = world.roles["client"]
    require(not (Path(world.roles["authority"]["HOME"]) / "bin/git").exists(),
            "the authority must use its native Git executable")
    hook = lore / "hooks/claude-profile"
    payload = json.dumps({
        "cwd": str(linked),
        "hook_event_name": "SessionStart",
        "source": "startup",
        "session_id": "fixture-work-session",
        "transcript_path": str(Path(client["HOME"]) / ".codex-work/sessions/fixture.jsonl"),
    })
    profile = world.run("client", linked, hook, input=payload)
    require("work" in profile.stdout and "linked" in profile.stdout,
            f"missing private work profile or project listing: {profile.stdout} {profile.stderr}")

    for checkout in (local, linked):
        admitted = world.run("client", checkout, "just", "test-one")
        require("fixture test passed" in admitted.stdout, "independent test did not run")
    local_commit = ("git", "-c", "hook.index-health.enabled=false",
                    "commit", "--allow-empty", "-qm", "test: independent commit")
    world.run("client", linked, *local_commit)
    client["GIT_AUTHOR_EMAIL"] = "wrong@example.invalid"
    rejected = world.run("client", linked, *local_commit, allowed=False)
    client["GIT_AUTHOR_EMAIL"] = "records@example.invalid"
    require(rejected.returncode != 0 and "wrong@example.invalid" in rejected.stderr,
            f"independent identity check failed open: {rejected.stderr}")

    before = world.git(moved, "rev-parse", "HEAD")
    for args in [
        ["just", "test-one"],
        ["git", "commit", "--no-verify", "--allow-empty", "-qm", "test: forbidden"],
        ["/usr/bin/zsh", "-fc", 'source "$1"; codex -C "$2"', "zsh",
         str(dots / "shell/functions.d/agents.zsh"), str(moved)],
        [ops / "bin/records-migrate", "local", "--records", world.old, "--synced"],
    ]:
        result = world.run("client", moved, *args, allowed=False)
        require(result.returncode != 0 and ("records_on_titan" in result.stderr
                or "Records are on Titan" in result.stderr), f"route did not refuse {args}: {result}")
    require(world.git(moved, "rev-parse", "HEAD") == before, "refused Git command changed HEAD")
    require(world.pairing_inventory("authority", world.authority) == frozen["projects"],
            "the authority catalogue changed during the ingress checks")
    return {"private_profile": "work", "independent": ["linked", "in-tree"], "refusals": 4}
