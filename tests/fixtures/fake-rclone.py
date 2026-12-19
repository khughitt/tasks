#!/usr/bin/env python3
"""Isolated recording fake rclone for blob_remote_ and blob_attach_ tests.

Configured via FAKE_RCLONE_DIR (a temporary directory containing):
- state.json: {
    "config": { ... },                  # returned by `config dump`
    "about_queue": [ { ... }, ... ],    # popped per `about` call (last repeats if 1 left? no, explicit)
    "about_error": null | {"code": 1, "stderr": "..."},
    "list_override": null | {"entries": [...], "code": 0, "stderr": "", "raw": null},
    "read_fail_once": { "<name>": "corrupt" | "error" | "auth" },
    "cat_fail": null | {"code": 1, "stderr": "..."},
    "rcat_fail": null | {"code": 1, "stderr": "..."},
    "rcat_corrupt": false
  }
- objects/<name>: raw bytes stored for each remote object
- calls.jsonl: appended one JSON object per invocation (argv, stdin_sha256, stdin_bytes)
"""
import hashlib
import json
import os
import pathlib
import sys


def load_state(root: pathlib.Path) -> dict:
    p = root / "state.json"
    if not p.exists():
        return {}
    return json.loads(p.read_text())


def save_state(root: pathlib.Path, state: dict) -> None:
    tmp = root / "state.json.tmp"
    tmp.write_text(json.dumps(state))
    tmp.replace(root / "state.json")


def record_call(root: pathlib.Path, argv: list[str], stdin_bytes: int | None = None, stdin_sha256: str | None = None) -> None:
    entry = {"argv": argv}
    entry["test_env_isolated"] = (
        os.environ.get("HOME") == str(root)
        and set(os.environ).issubset({"PATH", "HOME", "LC_CTYPE", "FAKE_RCLONE_DIR"})
    )
    if stdin_bytes is not None:
        entry["stdin_bytes"] = stdin_bytes
    if stdin_sha256 is not None:
        entry["stdin_sha256"] = stdin_sha256
    with (root / "calls.jsonl").open("a", encoding="utf-8") as f:
        f.write(json.dumps(entry) + "\n")


def main() -> int:
    root = pathlib.Path(os.environ["FAKE_RCLONE_DIR"])
    objects_dir = root / "objects"
    objects_dir.mkdir(parents=True, exist_ok=True)
    argv = sys.argv[1:]
    if not argv:
        sys.stderr.write("missing subcommand\n")
        return 2

    state = load_state(root)
    cmd = argv[0]

    if cmd == "config" and len(argv) >= 2 and argv[1] == "dump":
        record_call(root, argv)
        if state.get("config_error"):
            sys.stderr.write(state["config_error"] + "\n")
            return 1
        sys.stdout.write(json.dumps(state.get("config", {})))
        return 0

    if cmd == "about":
        record_call(root, argv)
        if state.get("about_error"):
            err = state["about_error"]
            sys.stderr.write(err.get("stderr", "about failed") + "\n")
            return int(err.get("code", 1))
        queue = state.get("about_queue", [])
        if not queue:
            sys.stderr.write("no about response configured\n")
            return 1
        resp = queue.pop(0) if len(queue) > 1 else queue[0]
        save_state(root, state)
        if isinstance(resp, dict) and resp.get("__error__"):
            sys.stderr.write(resp.get("stderr", "about error") + "\n")
            return int(resp.get("code", 1))
        if isinstance(resp, str):
            sys.stdout.write(resp)
        else:
            sys.stdout.write(json.dumps(resp))
        return 0

    if cmd == "lsjson":
        record_call(root, argv)
        override = state.get("list_override")
        if override is not None:
            if override.get("stderr"):
                sys.stderr.write(override["stderr"] + "\n")
            if override.get("raw") is not None:
                sys.stdout.write(override["raw"])
            else:
                sys.stdout.write(json.dumps(override.get("entries", [])))
            return int(override.get("code", 0))
        entries = []
        for child in sorted(objects_dir.iterdir()):
            if child.is_file():
                entries.append({
                    "Path": child.name,
                    "Name": child.name,
                    "Size": child.stat().st_size,
                    "IsDir": False,
                })
        # Optional extra ambiguous or synthetic entries
        for extra in state.get("extra_list_entries", []):
            entries.append(extra)
        sys.stdout.write(json.dumps(entries))
        return 0

    if cmd == "rcat":
        data = sys.stdin.buffer.read()
        digest = hashlib.sha256(data).hexdigest()
        record_call(root, argv, stdin_bytes=len(data), stdin_sha256=digest)
        rcat_fail = state.get("rcat_fail")
        if rcat_fail:
            sys.stderr.write(rcat_fail.get("stderr", "rcat failed") + "\n")
            return int(rcat_fail.get("code", 1))
        dest = argv[1]
        name = dest.rsplit("/", 1)[-1].rsplit(":", 1)[-1]
        if state.get("rcat_corrupt"):
            corrupted = bytes([b ^ 0xFF for b in data]) if data else b"x"
            (objects_dir / name).write_bytes(corrupted)
        else:
            (objects_dir / name).write_bytes(data)
        return 0

    if cmd == "cat":
        record_call(root, argv)
        cat_fail = state.get("cat_fail")
        if cat_fail:
            sys.stderr.write(cat_fail.get("stderr", "cat failed") + "\n")
            sys.stderr.flush()
            return int(cat_fail.get("code", 1))
        target = argv[1]
        name = target.rsplit("/", 1)[-1].rsplit(":", 1)[-1]
        read_fail = state.get("read_fail", {})
        if name in read_fail:
            mode = read_fail[name]
            if mode == "corrupt":
                sys.stdout.buffer.write(b"corrupted-bytes-from-remote")
                return 0
            if mode == "auth":
                sys.stderr.write("401 Unauthorized: invalid_grant token expired\n")
                return 1
            sys.stderr.write(f"read failed for {name}\n")
            return 1
        obj = objects_dir / name
        if not obj.is_file():
            sys.stderr.write(f"object not found: {name}\n")
            return 3
        sys.stdout.buffer.write(obj.read_bytes())
        return 0

    record_call(root, argv)
    sys.stderr.write(f"unsupported fake rclone subcommand: {cmd}\n")
    return 2


if __name__ == "__main__":
    sys.exit(main())
