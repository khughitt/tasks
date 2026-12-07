"""Disposable Git and Tasks state for the records cutover rehearsal."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def validate_inventory(expected, actual):
    require(actual["projects"] == expected["projects"], "project pairing inventory changed")
    require(actual["durable_refs"] == expected["durable_refs"], "durable ref inventory changed")
    require(actual["legacy_indexes"] == expected["legacy_indexes"], "legacy index evidence changed")
    for name, entries in actual["unresolved"].items():
        require(not entries, f"unresolved {name}")


class World:
    def __init__(self, root, tasks_binary):
        self.root = root.resolve()
        self.tasks_binary = tasks_binary.resolve()
        self.old = self.root / "synced" / "records"
        self.authority = self.root / "authority" / "records"
        self.archive = self.root / "archive" / "records"
        self.code = self.root / "code"
        self.host = Path("/proc/sys/kernel/hostname").read_text().strip()
        self.roles = {role: self.environment(role) for role in ("authority", "client")}

    def environment(self, role):
        home = self.root / role
        home.mkdir(parents=True, exist_ok=True)
        bin_dir = home / "bin"
        bin_dir.mkdir()
        (bin_dir / "tasks").symlink_to(self.tasks_binary)
        return {
            "PATH": f"{bin_dir}:/usr/bin:/bin",
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / "config"),
            "XDG_STATE_HOME": str(home / "state"),
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CEILING_DIRECTORIES": str(self.root),
            "GIT_AUTHOR_NAME": "Records fixture",
            "GIT_AUTHOR_EMAIL": "records@example.invalid",
            "GIT_COMMITTER_NAME": "Records fixture",
            "GIT_COMMITTER_EMAIL": "records@example.invalid",
        }

    def run(self, role, cwd, *args, allowed=True, input=None):
        result = subprocess.run(
            args, cwd=cwd, env=self.roles[role], text=True, input=input,
            capture_output=True, timeout=25,
        )
        if allowed and result.returncode:
            raise ValueError(f"{args!r}: {result.stderr or result.stdout}")
        return result

    def git(self, cwd, *args, input=None):
        return self.run("authority", cwd, "/usr/bin/git", *args, input=input).stdout.rstrip("\n")

    def tasks(self, role, cwd, *args):
        reply = self.run(role, cwd, self.tasks_binary, *args, "--json").stdout
        return json.loads(reply) if reply else None

    def init_repo(self, directory):
        directory.mkdir(parents=True)
        self.git(directory, "init", "-q", "-b", "main")
        self.assert_repo(directory)

    def assert_repo(self, directory):
        top = Path(self.git(directory, "rev-parse", "--show-toplevel"))
        git_dir = Path(self.git(directory, "rev-parse", "--absolute-git-dir"))
        require(top == directory and git_dir.is_relative_to(directory), "Git fixture escaped")

    def commit(self, directory, message):
        self.git(directory, "add", "--all")
        self.git(directory, "commit", "-qm", message)
        return self.git(directory, "rev-parse", "HEAD")

    def registry(self, role):
        return Path(self.roles[role]["XDG_CONFIG_HOME"]) / "tasks/projects.toml"

    def enrollment(self, role, prefixes):
        config = self.registry(role).parent
        authority = self.host if role == "authority" else "fixture-authority"
        rows = [
            "version = 1", f"host = {json.dumps(self.host)}",
            f"authority_host = {json.dumps(authority)}",
            f"retired_roots = [{json.dumps(str(self.old))}, {json.dumps(str(self.archive))}]",
        ]
        for prefix in prefixes:
            checkout = self.code / prefix
            rows += [
                f"[projects.{prefix}]", f"checkout = {json.dumps(str(checkout))}",
                f"common_git_dir = {json.dumps(str(checkout / '.git'))}",
            ]
        (config / "records-route.toml").write_text("\n".join(rows) + "\n")
        (config / "records-route.enrolled").write_text("1\n")

    def pairing_inventory(self, role, records_root):
        catalogue = self.tasks(role, self.root, "resolve", "--all")["results"]
        return sorted(
            row["prefix"] for row in catalogue
            if row.get("entry") and Path(row["entry"]["records"]).is_relative_to(records_root)
        )

    def prepare(self, prefixes):
        self.init_repo(self.old)
        for prefix in [*prefixes, "local", "linked"]:
            checkout = self.code / prefix
            self.init_repo(checkout)
            (checkout / "README.md").write_text("# Fixture\n")
            self.commit(checkout, "chore: seed code")
            if prefix == "linked":
                overlay = self.root / "overlay"
                self.init_repo(overlay)
                self.tasks("authority", overlay, "init", "--prefix", prefix, "--checkout", checkout)
                config = overlay / "tasks/.config.toml"
                config.write_text('profile = "work"\n' + config.read_text())
                self.commit(overlay, "chore: seed independent overlay")
            else:
                options = () if prefix == "local" else ("--records", self.old)
                self.tasks("authority", checkout, "init", "--prefix", prefix, *options)
        if len(prefixes) == 43:
            for prefix in prefixes[-2:]:
                config = self.old / prefix / "tasks/.config.toml"
                with config.open("a") as out:
                    out.write('\n[retired]\ndate = "2026-01-01"\nreason = "fixture history"\n')
        first = self.code / prefixes[0]
        self.task_id = self.tasks("authority", first, "add", "Fixture workload")["id"]
        self.commit(self.old, "chore: freeze source")
        # Pushing main cannot make this separate commit or its document reachable.
        blob = self.git(self.old, "hash-object", "-w", "--stdin", input="Pinned private evidence\n")
        tree = self.git(self.old, "mktree", input=f"100644 blob {blob}\tpin.txt\n")
        self.pin = self.git(self.old, "commit-tree", tree, input="Private fixture pin\n")
        self.git(self.old, "update-ref", "refs/heads/private-pin", self.pin)
        self.registry("client").parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(self.registry("authority"), self.registry("client"))
        saved = self.root / "preimages"
        saved.mkdir()
        for role in self.roles:
            shutil.copyfile(self.registry(role), saved / f"{role}-projects.toml")
            shutil.copyfile(self.old / ".git/index", saved / f"{role}-index")
        return {
            "version": 1,
            "source": str(self.old), "candidate": str(self.authority),
            "main": self.git(self.old, "rev-parse", "HEAD"),
            "projects": self.pairing_inventory("authority", self.old),
            "durable_refs": {"refs/heads/private-pin": self.pin},
            "legacy_indexes": self.legacy_indexes(),
            "registries": {role: digest(saved / f"{role}-projects.toml") for role in self.roles},
            "checkouts": {prefix: self.git(self.code / prefix, "rev-parse", "HEAD")
                          for prefix in [*prefixes, "local", "linked"]},
            "routes": {prefix: "authority" for prefix in prefixes}
                      | {"local": "independent", "linked": "independent"},
        }

    def legacy_indexes(self):
        return {
            path.name: digest(path)
            for path in sorted((self.root / "preimages").glob("*-index"))
        }

    def restore_candidate(self, frozen):
        self.git(self.root, "clone", "-q", "--no-local", str(self.old), str(self.authority))
        self.assert_repo(self.authority)
        self.git(self.authority, "update-ref", "refs/heads/private-pin", self.pin)
        self.git(self.authority, "fsck", "--full")
        require(self.git(self.authority, "rev-parse", "HEAD") == frozen["main"], "changed source tip")
        for prefix in frozen["projects"]:
            self.tasks("authority", self.code / prefix, "init", "--prefix", prefix,
                       "--records", self.authority, "--force")
            self.tasks("client", self.root, "unregister", prefix)
        actual = {
            "projects": self.pairing_inventory("authority", self.authority),
            "durable_refs": {"refs/heads/private-pin": self.git(
                self.authority, "rev-parse", "refs/heads/private-pin")},
            "legacy_indexes": self.legacy_indexes(),
            "unresolved": {"drafts": [], "conflicts": [], "parks": [], "claims": [], "retention journals": []},
        }
        validate_inventory(frozen, actual)
        if self.git(self.authority, "status", "--porcelain"):
            self.commit(self.authority, "chore: pair the authority")
        self.archive.parent.mkdir()
        self.old.rename(self.archive)
        for role in self.roles:
            self.enrollment(role, frozen["projects"])
        return actual

    def verify_routes(self, frozen):
        require(not self.old.exists(), "old records root was rediscovered")
        catalogue = self.tasks("client", self.root, "resolve", "--all")["results"]
        require([row["prefix"] for row in catalogue] == ["linked", "local"], "client catalogue changed scope")
        for prefix in frozen["projects"]:
            checkout = self.code / prefix
            refused = self.run("client", checkout, self.tasks_binary, "where", allowed=False)
            require(refused.returncode != 0 and "records_on_titan" in refused.stderr, prefix)
            allowed = self.tasks("authority", checkout, "where")
            require(allowed["project"]["prefix"] == prefix, f"{prefix} is not paired on authority")
        self.tasks("client", self.code / "local", "check")
        self.tasks("client", self.code / "linked", "check")

    def restore_old(self, *, keep_new_writes):
        self.archive.rename(self.old)
        if keep_new_writes:
            self.git(self.old, "fetch", "-q", str(self.authority), "main")
            self.git(self.old, "merge", "--ff-only", "FETCH_HEAD")
            shutil.copyfile(self.authority / "draft.txt", self.old / "draft.txt")
        for role in self.roles:
            path = self.registry(role)
            for item in ("records-route.enrolled", "records-route.toml"):
                path.with_name(item).unlink()
            shutil.copyfile(self.root / "preimages" / f"{role}-projects.toml", path)
