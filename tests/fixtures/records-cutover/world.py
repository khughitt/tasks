"""Disposable Git and Tasks state for the records cutover rehearsal."""

import hashlib
import json
from pathlib import Path
import shutil
import subprocess

from host_state import create_parks, restore_state, save_state, snapshot, transfer_parks


FROZEN_INPUTS = ("drafts", "conflicts", "parks", "claims", "retention journals")

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def validate_inventory(expected, actual):
    require(actual["projects"] == expected["projects"], "project pairing inventory changed")
    require(actual["durable_refs"] == expected["durable_refs"], "durable ref inventory changed")
    require(actual["legacy_indexes"] == expected["legacy_indexes"], "legacy index evidence changed")
    require(set(actual["unresolved"]) == set(FROZEN_INPUTS), "incomplete writer-freeze observations")
    for name, entries in actual["unresolved"].items():
        require(not entries, f"unresolved {name}")


def validate_rollback(expected, observed):
    for key in ("head", "index_patch", "draft", "staged"):
        require(expected[key] == observed[key], f"rollback lost {key}")


class World:
    def __init__(self, root, tasks_binary):
        self.root = root.resolve()
        self.tasks_binary = tasks_binary.resolve()
        self.old = self.root / "synced" / "records"
        self.authority = self.root / "authority" / "records"
        self.archive = self.root / "archive" / "records"
        self.replica = self.root / "client" / "legacy-image"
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
            "USER": "fixture",
            "TASKS_OWNER": "fixture",
            "XDG_CONFIG_HOME": str(home / "config"),
            "XDG_STATE_HOME": str(home / "state"),
            "GIT_CONFIG_GLOBAL": "/dev/null",
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_CEILING_DIRECTORIES": str(self.root.parent),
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
            f"retired_roots = {json.dumps([str(self.old), str(self.archive), str(self.replica)])}",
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
            if row["status"] == "resolved" and row.get("entry")
            and Path(row["entry"]["records"]).is_relative_to(records_root)
        )

    def prepare(self, prefixes):
        self.moved = set(prefixes)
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
                if prefix == "local" or prefix == prefixes[0]:
                    config = ((checkout if prefix == "local" else self.old / prefix)
                              / "tasks/.config.toml")
                    config.write_text('profile = "work"\n' + config.read_text())
        if "lore" in prefixes:
            (self.old / "lore/profiles.toml").write_text(
                '[profile.work]\ngit_identity = "Records fixture <records@example.invalid>"\n'
                'gh_account = "fixture-work"\n'
            )
        if len(prefixes) == 43:
            for prefix in prefixes[-2:]:
                config = self.old / prefix / "tasks/.config.toml"
                with config.open("a") as out:
                    out.write('\n[retired]\ndate = "2026-01-01"\nreason = "fixture history"\n')
        first = self.code / prefixes[0]
        self.task_id = self.tasks("authority", first, "add", "Fixture workload")["id"]
        for prefix in prefixes:
            self.tasks("client", self.code / prefix, "init", "--prefix", prefix, "--records", self.old)
        self.tasks("client", self.code / "local", "init", "--prefix", "local")
        self.tasks("client", self.root / "overlay", "init", "--prefix", "linked",
                   "--checkout", self.code / "linked")
        self.parks = create_parks(self, prefixes[1])
        self.commit(self.old, "chore: freeze source")
        # Pushing main cannot make this separate commit or its document reachable.
        blob = self.git(self.old, "hash-object", "-w", "--stdin", input="Pinned private evidence\n")
        tree = self.git(self.old, "mktree", input=f"100644 blob {blob}\tpin.txt\n")
        self.pin = self.git(self.old, "commit-tree", tree, input="Private fixture pin\n")
        self.git(self.old, "update-ref", "refs/heads/private-pin", self.pin)
        self.git(self.root, "clone", "-q", "--no-local", str(self.old), str(self.replica))
        self.assert_repo(self.replica)
        saved = self.root / "preimages"
        saved.mkdir()
        state = {role: snapshot(self, role) for role in self.roles}
        for role in self.roles:
            shutil.copyfile(self.registry(role), saved / f"{role}-projects.toml")
            source = self.old if role == "authority" else self.replica
            shutil.copyfile(source / ".git/index", saved / f"{role}-index")
            save_state(self, role, saved / f"{role}-state")
            (saved / f"{role}-state.json").write_text(json.dumps(state[role], sort_keys=True))
        return {
            "version": 1,
            "source": str(self.old), "candidate": str(self.authority),
            "main": self.git(self.old, "rev-parse", "HEAD"),
            "projects": self.pairing_inventory("authority", self.old),
            "durable_refs": {"refs/heads/private-pin": self.pin},
            "legacy_indexes": self.legacy_indexes(),
            "host_state": {role: digest(saved / f"{role}-state.json") for role in self.roles},
            "state_files": self.saved_state_files(),
            "old_tips": {name: self.git(source, "rev-parse", "HEAD") for name, source in
                         (("authority", self.old), ("client", self.replica))},
            "registries": self.preimage_digests("projects.toml"),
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

    def preimage_digests(self, filename):
        saved = self.root / "preimages"
        return {role: digest(saved / f"{role}-{filename}") for role in self.roles}

    def saved_state_files(self):
        return {str(path.relative_to(self.root / "preimages")): digest(path)
                for state in (self.root / "preimages").glob("*-state")
                for path in state.rglob("*") if path.is_file()}

    def observe_frozen(self):
        states = {role: snapshot(self, role) for role in self.roles}
        drafts = []
        conflicts = []
        for source in (self.old, self.replica):
            drafts.extend(self.git(source, "status", "--porcelain", "--untracked-files=all").splitlines())
            conflicts.extend(path for path in self.git(source, "ls-files").splitlines()
                             if "conflicted copy" in path.lower())
            conflicts.extend(str(path.relative_to(source)) for path in source.rglob("*")
                             if path.is_file() and "conflicted copy" in path.name.lower())
        return {
            "drafts": drafts,
            "conflicts": conflicts,
            "parks": [row["id"] for state in states.values() for row in state["parks"]
                      if row["id"].split("-", 1)[0] in self.moved
                      if row.get("park", {}).get("validity", {}).get("status") in {"invalidated", "unknown"}],
            "claims": [row["id"] for state in states.values() for row in state["claims"]
                       if row["prefix"] in self.moved and row["live"]],
            "retention journals": [name for state in states.values() for name, status in state["journals"].items()
                                   if status != "complete"],
        }

    def restore_candidate(self, frozen):
        unresolved = self.observe_frozen()
        validate_inventory(frozen, frozen | {"unresolved": unresolved})
        require(self.preimage_digests("projects.toml") == frozen["registries"], "registry preimage changed")
        require(self.preimage_digests("state.json") == frozen["host_state"], "host state preimage changed")
        require(self.saved_state_files() == frozen["state_files"], "raw host state preimage changed")
        for role, root in (("authority", self.old), ("client", self.replica)):
            require(self.git(root, "rev-parse", "HEAD") == frozen["old_tips"][role], "old records tip changed")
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
            "unresolved": unresolved,
        }
        validate_inventory(frozen, actual)
        if self.git(self.authority, "status", "--porcelain"):
            self.commit(self.authority, "chore: pair the authority")
        self.archive.parent.mkdir()
        self.old.rename(self.archive)
        for role in self.roles:
            self.enrollment(role, frozen["projects"])
        transfer_parks(self, self.parks, require)
        require(not self.tasks("authority", self.root, "claims")["claims"],
                "old claim liveness reached the authority")
        self.authority_before_reopen = self.rollback_input(self.authority)
        self.state_before_cutover = {key: frozen[key] for key in ("registries", "state_files")}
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

    def restore_old(self, rollback=None):
        expected = rollback if rollback is not None else self.authority_before_reopen
        validate_rollback(expected, self.rollback_input(self.authority))
        require(self.preimage_digests("projects.toml") == self.state_before_cutover["registries"],
                "registry rollback preimage changed")
        require(self.saved_state_files() == self.state_before_cutover["state_files"],
                "host rollback preimage changed")
        self.archive.rename(self.old)
        if rollback is not None:
            self.git(self.old, "fetch", "-q", str(self.authority), "main")
            self.git(self.old, "merge", "--ff-only", "FETCH_HEAD")
            if expected["index_patch"]:
                self.git(self.old, "apply", "--cached", "-", input=expected["index_patch"] + "\n")
            for name in ("draft", "staged"):
                if expected[name] is not None:
                    filename = name + ".txt"
                    shutil.copyfile(self.authority / filename, self.old / filename)
            validate_rollback(expected, self.rollback_input(self.old))
        for role in self.roles:
            path = self.registry(role)
            for item in ("records-route.enrolled", "records-route.toml"):
                path.with_name(item).unlink()
            shutil.copyfile(self.root / "preimages" / f"{role}-projects.toml", path)
            restore_state(self, role, self.root / "preimages" / f"{role}-state")

    def rollback_input(self, source):
        def content(name):
            path = source / f"{name}.txt"
            return digest(path) if path.is_file() else None
        return {"head": self.git(source, "rev-parse", "HEAD"),
                "index_patch": self.git(source, "diff", "--cached", "--binary"),
                "draft": content("draft"), "staged": content("staged")}
