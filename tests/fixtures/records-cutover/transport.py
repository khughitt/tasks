"""Local socket transport for the disposable harness and its two clients."""

import json
import os
from pathlib import Path
import signal
import socket
import subprocess
import time

from world import require


def serve():
    path = Path(os.environ["FIXTURE_SOCKET"])
    root = Path(os.environ["FIXTURE_ROOT"])
    role = os.environ["FIXTURE_ROLE"]
    session_id = os.environ["FIXTURE_SESSION_ID"]
    env = {key: os.environ[key] for key in (
        "PATH", "HOME", "USER", "TASKS_OWNER", "XDG_CONFIG_HOME", "XDG_STATE_HOME", "GIT_CONFIG_GLOBAL",
        "GIT_CONFIG_NOSYSTEM", "GIT_CEILING_DIRECTORIES", "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL", "GIT_COMMITTER_NAME", "GIT_COMMITTER_EMAIL",
    )}
    env |= {"TASKS_SESSION": session_id, "TASKS_SESSION_PID": str(os.getpid())}
    with socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(path))
        listener.listen()
        while True:
            conn, _ = listener.accept()
            with conn, conn.makefile("rb") as source:
                packet = source.readline()
                if not packet.endswith(b"\n"):
                    continue   # A dropped partial request must not start a command.
                request = json.loads(packet)
                require(request["role"] == role, "request arrived on the wrong client endpoint")
                if request.get("stop"):
                    return
                cwd = Path(request["cwd"]).resolve()
                require(cwd.is_relative_to(root), "fixture request escaped its workspace")
                args = request["args"]
                require(args[0] in {"tasks", "git", "just", "lore"}, "unexpected fixture command")
                result = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, timeout=25)
                response = {"role": role, "pid": os.getpid(), "code": result.returncode,
                            "stdout": result.stdout, "stderr": result.stderr}
                try:
                    conn.sendall((json.dumps(response) + "\n").encode())
                except ConnectionError:
                    pass  # The command finished even though the client dropped its acknowledgment.


class Session:
    def __init__(self, world, dots, slot, per_role=2):
        self.role = ("authority", "client")[slot // per_role]
        self.path = world.root / f"slot-{slot}.sock"
        self.connected = True
        self.harness_pid = None
        config = world.roles["authority"] | {
            "FIXTURE_SOCKET": str(self.path), "FIXTURE_ROOT": str(world.root),
            "FIXTURE_ROLE": self.role, "FIXTURE_SESSION_ID": f"cutover-slot-{slot}",
        }
        shell = dots / "shell/functions.d/agents.zsh"
        self.process = subprocess.Popen(
            ["/usr/bin/zsh", "-fc", 'source "$1"; codex', "zsh", str(shell)],
            cwd=world.code / "p00", env=config, stdin=subprocess.DEVNULL,
            start_new_session=True,
        )

    def __enter__(self):
        deadline = time.monotonic() + 15
        while not self.path.is_socket():
            if self.process.poll() is not None:
                raise ValueError(f"{self.role} fixture harness exited before binding")
            if time.monotonic() >= deadline:
                self.kill()
                raise ValueError(f"{self.role} fixture harness did not start")
            time.sleep(0.01)
        return self

    def kill(self):
        os.killpg(self.process.pid, signal.SIGKILL)
        self.process.wait()

    def __exit__(self, *_):
        try:
            if self.process.poll() is None:
                self.exchange({"stop": True}, drop=True)
        finally:
            try:
                self.process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                self.kill()

    def exchange(self, request, *, drop=False, partial=False):
        require(self.connected or request.get("stop"), f"{self.role} is disconnected")
        with socket.socket(socket.AF_UNIX) as conn:
            conn.settimeout(26)
            conn.connect(str(self.path))
            packet = json.dumps(request | {"role": self.role}).encode()
            conn.sendall(packet if partial else packet + b"\n")
            if drop:
                return None
            with conn.makefile("rb") as reply:
                response = json.loads(reply.readline())
            pid = response["pid"]
            if self.harness_pid is None:
                require(os.getsid(pid) == self.process.pid, "fixture replied from outside its launcher session")
                self.harness_pid = pid
            require(response["role"] == self.role and pid == self.harness_pid,
                    "client round trip reached a different harness")
            return response

    def run(self, cwd, *args, allowed=True, drop=False, partial=False):
        response = self.exchange({"cwd": str(cwd), "args": [str(arg) for arg in args]},
                                 drop=drop, partial=partial)
        if allowed and response is not None:
            require(response["code"] == 0, f"{args!r}: {response['stderr'] or response['stdout']}")
        return response

    def tasks(self, cwd, *args):
        reply = self.run(cwd, "tasks", *args, "--json")
        return json.loads(reply["stdout"])


if __name__ == "__main__":
    serve()
