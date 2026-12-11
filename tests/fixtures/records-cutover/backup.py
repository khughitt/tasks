"""Verify publication, local encrypted capture, and a cold private-ref restore."""

import json
from pathlib import Path

from world import digest, require


def setup_backup(world, seed_main):
    backup = world.root / "backup"
    backup.mkdir(mode=0o700)
    state = backup / "capture-state"
    state.mkdir(mode=0o700)
    publisher_state = backup / "publisher-state"
    publisher_state.mkdir(mode=0o700)
    ciphertext = backup / "ciphertext"
    ciphertext.mkdir()
    origin = backup / "main.git"
    origin.mkdir()
    world.git(origin, "init", "-q", "--bare", "-b", "main")
    require(Path(world.git(origin, "rev-parse", "--absolute-git-dir")) == origin, "unsafe fixture origin")
    require(world.git(origin, "rev-parse", "--is-bare-repository") == "true", "origin is not bare")
    world.git(world.authority, "remote", "set-url", "origin", origin.as_uri())
    world.git(world.authority, "push", "-q", "--no-verify", "origin", f"{seed_main}:refs/heads/main")
    publisher = backup / "publisher.toml"
    publisher.write_text(f"source = {json.dumps(str(world.authority))}\n"
                         f"state_dir = {json.dumps(str(publisher_state))}\n"
                         f"origin = {json.dumps(origin.as_uri())}\n"
                         f"host = {json.dumps(world.host)}\n")

    password = world.run(
        "authority", backup, "/usr/bin/rclone", "obscure", "offline fixture secret"
    ).stdout.strip()
    crypt = backup / "rclone.conf"
    crypt.write_text(f"[crypt]\ntype = crypt\nremote = {ciphertext}\npassword = {password}\n")
    world.run("authority", backup, "/usr/bin/rclone", "--config", crypt,
              "mkdir", "crypt:records-backup")
    wrapper = world.root / "authority/bin/rclone"
    wrapper.write_text("""#!/usr/bin/python3
import json, os, sys
if sys.argv[1:] == ["config", "dump"]:
    print(json.dumps({"crypt": {"type": "crypt", "remote": "fixture-drive:vault"},
                      "fixture-drive": {"type": "drive"}}))
elif sys.argv[1:] == ["about", "fixture-drive:", "--json"]:
    print(json.dumps({"free": 100_000_000}))
elif sys.argv[1] in {"lsjson", "copyto", "cat"}:
    os.execv("/usr/bin/rclone", ["/usr/bin/rclone", *sys.argv[1:]])
else:
    raise SystemExit("unexpected offline fixture rclone operation")
""")
    wrapper.chmod(0o700)
    config = backup / "backup.toml"
    config.write_text(f"host = {json.dumps(world.host)}\n"
                      f"source = {json.dumps(str(world.authority))}\n"
                      f"state_dir = {json.dumps(str(state))}\n"
                      f"rclone_config = {json.dumps(str(crypt))}\n"
                      "remote = 'crypt:records-backup'\nquota_remote = 'fixture-drive'\n"
                      "reserve_bytes = 20000000\ncapacity_bytes = 20000000\n"
                      f"[refs]\n'refs/heads/private-pin' = {json.dumps(world.pin)}\n")
    return config, publisher, origin, ciphertext


def require_frozen_receipts(expected, published, captured):
    require(published.get("revision") == expected, "publisher has no receipt for frozen main")
    require(captured.get("refs", {}).get("refs/heads/main") == expected,
            "encrypted capture has no receipt for frozen main")


def verify_backup(world, paths, draft, *, frozen_main=None):
    config, publisher, origin, ciphertext = paths
    before = digest(draft)
    published = world.tasks("authority", world.authority, "records", "push", "--config", publisher)
    captured = world.tasks("authority", world.authority, "records", "backup", "--config", config)
    if frozen_main is not None:
        require_frozen_receipts(frozen_main, published, captured)
        require(world.git(origin, "rev-parse", "refs/heads/main") == frozen_main, "origin differs from frozen main")
        require(world.git(world.authority, "rev-parse", "HEAD") == frozen_main, "writers reopened during backup")
    require(digest(draft) == before, "backups changed direct draft bytes")
    ref = "refs/heads/private-pin"
    require(captured["refs"][ref] == world.pin, "capture omitted private ref")
    require(world.git(origin, "for-each-ref", "--format=%(refname)") == "refs/heads/main",
            "publisher included a private ref")
    missing = world.run("authority", origin, "/usr/bin/git", "cat-file", "-e", world.pin, allowed=False)
    require(missing.returncode != 0, "private object arrived at the main-only origin")
    encrypted = [path for path in ciphertext.rglob("*") if path.is_file()]
    require(encrypted and all(path.read_bytes()[:8] == b"RCLONE\0\0" for path in encrypted),
            "capture did not leave encrypted object headers")

    target = world.root / "backup" / f"cold-{captured['capture']}"
    world.tasks("authority", world.root, "records", "restore", "--config", config,
                "--capture", captured["capture"], "--destination", target)
    require(world.git(target, "rev-parse", "refs/heads/main") == captured["refs"]["refs/heads/main"],
            "restore main differs from captured main")
    require(world.git(target, "rev-parse", ref) == world.pin, "cold restore lost the private pin")
    require(world.git(target, "show", f"{ref}:pin.txt") == "Pinned private evidence",
            "cold restore lost the pinned bytes")
    return {"publisher": published, "capture": captured, "cold_pin": world.pin, "draft_sha256": before,
            "frozen_main": frozen_main}
